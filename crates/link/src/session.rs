//! The conversation with one board, from the first hello to the finished record.
//!
//! Orders to the board wait in a queue and go out one at a time, because a small board has room for only
//! 64 characters that it has not read yet. Each one is repeated until the board has confirmed it. When
//! the board refuses one, everything behind it is dropped: an experiment must never start with settings
//! that are not the ones on the screen.

use crate::Port;
use crate::protocol::{self, HUGE, Line, num, seal};
use polecat_core::controller::{Recipe, Section};
use polecat_core::ident::Record;
use polecat_core::sim::Trace;
use polecat_core::tf::tidy;
use std::collections::VecDeque;

/// Seconds without a word after the first hello, between two later ones, and until the board counts as
/// missing. Many boards start again when the port opens. The boot loader of a Mega listens then, and
/// every character makes it wait for seconds, so the app has to be silent until the sketch says `boot`.
const QUIET: f64 = 2.5;
const ASK: f64 = 0.5;
const GIVE_UP: f64 = 9.0;
/// Seconds without an answer after which an order is sent again, and how often.
const REPEAT: f64 = 0.3;
const TRIES: u32 = 10;
/// Seconds between two signs of life. The board switches off after one second without.
const ALIVE: f64 = 0.25;
const STOP_AGAIN: f64 = 0.1;
/// Seconds between two looks at the measurement while nothing runs.
const LOOK: f64 = 0.1;
/// Slots a data line may be ahead of the last one without a second line that confirms it.
const JUMP: u32 = 100;
/// Seconds of silence after which the connection counts as lost.
const SILENCE: f64 = 1.5;
const MOST_SAMPLES: f64 = 400_000.0;
const FOLLOW_SAMPLES: usize = 20_000;
const LOG_LINES: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct BoardInfo {
    pub name: String,
    /// Present sample time in seconds.
    pub sample: f64,
    /// The widest limits the sketch allows. [`Session::set_limits`] can only make them narrower.
    pub u_min: f64,
    pub u_max: f64,
    /// How many second order filters the controller may have.
    pub sections: usize,
}

/// Tests on the machine. All times are in seconds.
///
/// Tests in open loop begin with the actuator at zero for one sample, so that the record shows from
/// where the machine started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Experiment {
    /// Open loop, actuator values.
    Step { from: f64, to: f64, wait: f64, total: f64 },
    /// Pseudo random switching between `bias - size` and `bias + size`, every `hold` or a multiple of it.
    Prbs { bias: f64, size: f64, hold: f64, total: f64 },
    /// Sine whose frequency rises from `slow` to `fast` in Hz, evenly on a logarithmic scale.
    Chirp { bias: f64, size: f64, slow: f64, fast: f64, total: f64 },
    /// Switches the actuator against the measurement, around its value at the start, with hysteresis `band`.
    Relay { bias: f64, size: f64, band: f64, total: f64 },
    /// Closed loop, reference values.
    Loop { from: f64, to: f64, wait: f64, total: f64 },
}

impl Experiment {
    fn name(&self) -> &'static str {
        match self {
            Experiment::Step { .. } => "Step test",
            Experiment::Prbs { .. } => "Switching test",
            Experiment::Chirp { .. } => "Sine sweep",
            Experiment::Relay { .. } => "Relay test",
            Experiment::Loop { .. } => "Closed loop",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Connecting,
    Ready,
    /// `progress` goes from 0 to 1.
    Running { progress: f64 },
    Following,
    /// The end of this session, with a sentence that says what to do.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Job {
    /// Sample time in µs.
    Sample(u32),
    Limits,
    Safety,
    Controller,
    Run,
    Reference,
}

struct Order {
    id: u32,
    line: String,
    job: Job,
    /// When it was sent last. `None` sends it now.
    sent: Option<f64>,
    tries: u32,
}

impl Order {
    /// The board may already have it, so it stays until there is an answer.
    fn is_out(&self) -> bool {
        self.tries > 0
    }
}

/// What the app asked for. A board that starts again by itself gets all of it once more.
#[derive(Default)]
struct Wanted {
    sample: Option<u32>,
    limits: Option<(f64, f64)>,
    safety: Option<(f64, f64)>,
    recipe: Option<Recipe>,
}

struct Run {
    /// Number of the order that started it. The board repeats it at the end.
    id: u32,
    /// `None` while following a reference without end.
    experiment: Option<Experiment>,
    /// Time between two recorded samples in µs, and the number of the last one.
    slot: u32,
    last: u32,
    begun: bool,
    /// Time of the newest sample. The clock of the board starts over after 71 minutes, this one does not.
    time: u64,
    count: u32,
    /// Time of a line that was far ahead. It may be damaged.
    doubtful: Option<u32>,
    /// Samples that came too late so far.
    late: u32,
}

struct Stopping {
    since: f64,
    again: f64,
}

/// One board on one port. Call [`Session::poll`] in every frame; without it the board switches off.
pub struct Session {
    port: Box<dyn Port>,
    phase: Phase,
    info: Option<BoardInfo>,
    fastest: u32,
    baud: f64,
    clock: f64,
    heard: f64,
    ask: f64,
    deadline: f64,
    alive: f64,
    inbox: Vec<u8>,
    /// Bytes that came while connecting, and how many of them were readable text.
    bytes: usize,
    readable: usize,
    queue: VecDeque<Order>,
    id: u32,
    wanted: Wanted,
    run: Option<Run>,
    stopping: Option<Stopping>,
    /// Newest measurement while nothing runs, when to look again, and since when an answer is missing.
    measurement: Option<f64>,
    look: f64,
    asked: Option<f64>,
    trace: Trace,
    record: Option<Record>,
    message: Option<String>,
    log: VecDeque<String>,
    logged: usize,
}

/// In place of a port that is no longer used.
struct Closed;

impl Port for Closed {
    fn read(&mut self, _: &mut Vec<u8>) -> Result<(), String> {
        Ok(())
    }
    fn write(&mut self, _: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

impl Session {
    /// Says hello at once: a board that starts again now does not hear it, any other one answers.
    pub fn new(port: Box<dyn Port>) -> Session {
        let mut s = Session {
            port,
            phase: Phase::Connecting,
            info: None,
            fastest: 1,
            baud: 0.0,
            clock: 0.0,
            heard: 0.0,
            ask: QUIET,
            deadline: GIVE_UP,
            alive: 0.0,
            inbox: vec![],
            bytes: 0,
            readable: 0,
            queue: VecDeque::new(),
            id: 0,
            wanted: Wanted::default(),
            run: None,
            stopping: None,
            measurement: None,
            look: 0.0,
            asked: None,
            trace: Trace::default(),
            record: None,
            message: None,
            log: VecDeque::new(),
            logged: 0,
        };
        // If this fails, the first look at the port says why.
        let _ = s.send(seal("0 hello").trim_end());
        s
    }

    /// Moves everything on. `seconds` is the time since the last call.
    pub fn poll(&mut self, seconds: f64) {
        if matches!(self.phase, Phase::Failed(_)) {
            return;
        }
        let seconds = if seconds.is_finite() { seconds.max(0.0) } else { 0.0 };
        self.clock += seconds;
        self.port.elapse(seconds);
        // A virtual board answers at once, so going round again saves many frames.
        for _ in 0..100 {
            let before = self.inbox.len();
            if let Err(e) = self.port.read(&mut self.inbox) {
                return self.fail(e);
            }
            let heard = self.inbox.len() > before;
            self.listen(before);
            match self.talk() {
                Ok(true) => {}
                Ok(false) if heard => {}
                Ok(false) => return,
                Err(e) => return self.fail(e),
            }
        }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn info(&self) -> Option<&BoardInfo> {
        self.info.as_ref()
    }

    /// Samples of the running or last experiment. While following, only the newest ones are kept.
    pub fn live(&self) -> &Trace {
        &self.trace
    }

    /// The record of an experiment that ran to its end, once.
    pub fn finished(&mut self) -> Option<Record> {
        self.record.take()
    }

    /// The last thing that went wrong or is worth knowing. A new start clears it.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// The newest lines sent (`> …`) and received (`< …`), without data and signs of life.
    pub fn log(&self) -> &VecDeque<String> {
        &self.log
    }

    /// How many lines the log has had since the start, also those it does not hold any more.
    pub fn logged(&self) -> usize {
        self.logged
    }

    /// What the sensor says right now, while nothing runs.
    pub fn measurement(&self) -> Option<f64> {
        self.measurement.filter(|_| self.phase == Phase::Ready)
    }

    // ---- Settings ----

    /// A controller that is on the board is lost, because its numbers belong to its sample time.
    pub fn set_sample(&mut self, seconds: f64) -> Result<(), String> {
        self.free()?;
        let us = (seconds * 1e6).round();
        if !(1.0..=1e7).contains(&us) {
            return Err("The sample time has to be between a microsecond and 10 seconds.".into());
        }
        if us < self.fastest as f64 {
            return Err(format!("This board needs at least {} per sample.", time(self.fastest as f64 * 1e-6)));
        }
        let us = us as u32;
        if us != self.sample() {
            self.wanted.recipe = None;
            self.wanted.sample = Some(us);
            self.order_sample(us);
        }
        Ok(())
    }

    /// Limits of the actuator, at most as wide as the sketch on the board allows.
    pub fn set_limits(&mut self, u_min: f64, u_max: f64) -> Result<(), String> {
        self.free()?;
        if !(u_min < u_max) {
            return Err("The lower limit of the actuator has to be below the upper one.".into());
        }
        if let Some(i) = &self.info
            && (over(i.u_min, u_min) || over(u_max, i.u_max))
        {
            return Err(format!(
                "The sketch on the board allows {} to {} at most. Change U_MIN and U_MAX at its top if your machine can take more.",
                tidy(i.u_min),
                tidy(i.u_max)
            ));
        }
        self.wanted.limits = Some((u_min, u_max));
        self.order_limits(u_min, u_max);
        Ok(())
    }

    /// The board switches the actuator off when the measurement leaves this range.
    pub fn set_safety(&mut self, y: Option<(f64, f64)>) -> Result<(), String> {
        self.free()?;
        if y.is_some_and(|(a, b)| !(a < b)) {
            return Err("The safe range has to begin below its end.".into());
        }
        self.wanted.safety = y;
        self.order_safety(y);
        Ok(())
    }

    /// Loads a controller and sets the sample time it was made for.
    pub fn send_controller(&mut self, recipe: &Recipe) -> Result<(), String> {
        self.free()?;
        let room = self.info.as_ref().map_or(0, |i| i.sections);
        let k = recipe;
        if k.sections.len() > room {
            return Err(format!(
                "This controller needs {} filter sections and the board has room for {room}. Use fewer blocks or a bigger board.",
                k.sections.len()
            ));
        }
        let own = [k.gain, k.kp, k.ki_half, k.d_keep, k.d_gain, k.b, k.c, k.back, k.reference_keep, k.ff_reference, k.ff_velocity, k.ff_acceleration];
        let filters = k.sections.iter().flat_map(|q| [q.b0, q.b1, q.b2, q.a1, q.a2]);
        if own.into_iter().chain(filters).any(|x| !(x.abs() < HUGE)) || !(k.u_min < k.u_max) {
            return Err("The controller has numbers that do not work on a board.".into());
        }
        let us = (k.ts * 1e6).round();
        if !(us >= 1.0 && (us * 1e-6 / k.ts - 1.0).abs() < 0.01) {
            return Err("The board counts the sample time in whole microseconds. Choose a longer one.".into());
        }
        self.set_sample(k.ts)?;
        self.queue.retain(|o| o.job != Job::Controller || o.is_out());
        self.order_recipe(recipe);
        self.wanted.recipe = Some(recipe.clone());
        Ok(())
    }

    // ---- Experiments ----

    pub fn start(&mut self, e: &Experiment) -> Result<(), String> {
        self.free()?;
        let (total, inputs) = match *e {
            Experiment::Step { from, to, total, .. } => (total, [from, to]),
            Experiment::Prbs { bias, size, total, .. }
            | Experiment::Chirp { bias, size, total, .. }
            | Experiment::Relay { bias, size, total, .. } => (total, [bias - size, bias + size]),
            Experiment::Loop { from, to, total, .. } => (total, [from, to]),
        };
        let closed = matches!(e, Experiment::Loop { .. });
        if !inputs.iter().all(|x| x.abs() < HUGE) {
            return Err("The test needs ordinary numbers.".into());
        }
        if closed {
            self.controller_fits()?;
        } else {
            if inputs[0] == inputs[1] {
                return Err("The actuator does not change in this test, so nothing can be learned from it.".into());
            }
            let (lo, hi) = self.limits();
            if let Some(u) = inputs.into_iter().find(|u| over(*u, hi) || over(lo, *u)) {
                return Err(format!("The actuator would get {}, but its limits are {} to {}.", tidy(u), tidy(lo), tidy(hi)));
            }
        }
        if !(total > 0.0 && total < 1e6) {
            return Err("The test needs a length in seconds.".into());
        }
        let sample = self.sample() as f64 * 1e-6;
        let long = (total / sample / MOST_SAMPLES).ceil().max(1.0) as u32;
        let digits = (total * 1e6).log10() as usize + 1;
        let reference = if closed { inputs.iter().map(|r| num(*r).len()).max().unwrap_or(1) } else { 1 };
        let every = self.thinned(digits + reference).max(long);
        // One slot is the time between two recorded samples. The input of an open loop test changes only
        // there, so that the record shows everything the machine got.
        let slot = every as f64 * sample;
        let last = (total / slot).round();
        if last < 20.0 {
            return Err(format!(
                "In {} the board records only {last} samples, one every {}. Make the test longer or the sample time shorter.",
                time(total),
                time(slot)
            ));
        }
        let slots = |t: f64| (t / slot).round();
        let mut note = String::new();
        if every > 1 {
            let why = if every > long { "The serial link is too slow for all samples" } else { "The test is very long" };
            note = format!("{why}, so 1 of {every} is recorded, one every {}.", time(slot));
        }
        let start = |word: &str, rest: &[f64]| {
            let rest: String = rest.iter().map(|x| format!(" {}", num(*x))).collect();
            format!("{word} {every} {last}{rest}")
        };
        let body = match *e {
            Experiment::Step { from, to, wait, .. } | Experiment::Loop { from, to, wait, .. } => {
                if !(wait >= 0.0 && slots(wait) < last) {
                    return Err("The step has to come before the end of the test.".into());
                }
                if closed {
                    start("loop", &[from, to, slots(wait)])
                } else {
                    start("step", &[from, to, slots(wait).max(1.0)])
                }
            }
            Experiment::Prbs { bias, size, hold, .. } => {
                if !(hold > 0.0 && slots(hold) < last) {
                    return Err("The time between two switches has to be shorter than the test.".into());
                }
                let n = slots(hold).max(1.0);
                if (n * slot / hold - 1.0).abs() > 0.05 {
                    note = format!("{note} The input switches at most every {}.", time(n * slot)).trim_start().into();
                }
                start("prbs", &[bias, size, n])
            }
            Experiment::Chirp { bias, size, slow, fast, .. } => {
                let most = 0.25 / slot;
                if !(slow > 0.0 && fast > 0.0) || over(slow.max(fast), most) {
                    return Err(format!("With a value every {} the sine can go up to {} Hz.", time(slot), tidy(most)));
                }
                // Both numbers are per slot: turns of the sine, and the part by which they grow.
                start("chirp", &[bias, size, slow * slot, ((fast / slow).ln() / last).exp_m1()])
            }
            Experiment::Relay { bias, size, band, .. } => {
                if !(0.0..HUGE).contains(&band) {
                    return Err("The hysteresis of the relay cannot be negative.".into());
                }
                start("relay", &[bias, size, band])
            }
        };
        self.begin(Some(*e), every, last as u32, body);
        self.message = (!note.is_empty()).then_some(note);
        if closed && let Some(c) = self.coarse() {
            self.add(c);
        }
        Ok(())
    }

    /// Closed loop until [`Session::stop`]. Calling it again only changes the reference.
    pub fn follow(&mut self, reference: f64) -> Result<(), String> {
        if !(reference.abs() < HUGE) {
            return Err("The reference has to be an ordinary number.".into());
        }
        if self.phase == Phase::Following && self.stopping.is_none() {
            self.queue.retain(|o| o.job != Job::Reference || o.is_out());
            self.order(Job::Reference, format!("ref {}", num(reference)));
            return Ok(());
        }
        self.free()?;
        self.controller_fits()?;
        // The number can become anything later, so count with a long one.
        let every = self.thinned(10 + 12);
        self.begin(None, every, u32::MAX, format!("follow {every} {}", num(reference)));
        self.message = (every > 1).then(|| format!("The serial link is too slow for all samples, so 1 of {every} is shown."));
        if let Some(c) = self.coarse() {
            self.add(c);
        }
        Ok(())
    }

    /// Actuator to zero, at any time. Repeated until the board confirms it.
    pub fn stop(&mut self) {
        if matches!(self.phase, Phase::Failed(_)) {
            return;
        }
        if self.run.take().is_some_and(|r| r.experiment.is_some()) {
            self.message = Some("The test was stopped before its end, so there is no record of it.".into());
        }
        self.queue.retain(|o| !matches!(o.job, Job::Run | Job::Reference));
        if let Err(e) = self.send("!") {
            return self.fail(e);
        }
        if self.phase != Phase::Connecting {
            self.stopping = Some(Stopping { since: self.clock, again: self.clock + STOP_AGAIN });
        }
    }

    fn begin(&mut self, experiment: Option<Experiment>, every: u32, last: u32, body: String) {
        self.phase = if experiment.is_some() { Phase::Running { progress: 0.0 } } else { Phase::Following };
        self.trace = Trace::default();
        self.record = None;
        let id = self.order(Job::Run, body);
        self.run = Some(Run { id, experiment, slot: every * self.sample(), last, begun: false, time: 0, count: 0, doubtful: None, late: 0 });
    }

    /// Whether settings and new experiments are possible now.
    fn free(&self) -> Result<(), String> {
        match &self.phase {
            Phase::Connecting => Err("The board is not connected yet.".into()),
            Phase::Failed(e) => Err(format!("There is no connection to the board. {e}")),
            Phase::Running { .. } | Phase::Following if self.stopping.is_none() || self.run.is_some() => {
                Err("The machine is running. Stop it first.".into())
            }
            _ => Ok(()),
        }
    }

    /// A board calculates with seven digits. That is too little for a filter that is very slow compared
    /// with the sample time.
    fn coarse(&self) -> Option<String> {
        let slow = |q: &Section| (1e-12..1e-5).contains(&(1.0 + q.a1 + q.a2).abs());
        self.wanted.recipe.as_ref()?.sections.iter().any(slow).then(|| {
            "One filter is very slow compared with the sample time. The board calculates with seven digits, so it may be a little off there. A longer sample time helps.".into()
        })
    }

    fn controller_fits(&self) -> Result<(), String> {
        match self.wanted.recipe {
            Some(_) => Ok(()),
            None => Err("The board has no controller for this sample time. Load one first.".into()),
        }
    }

    /// Sample time in µs once all orders are carried out.
    fn sample(&self) -> u32 {
        let now = || self.info.as_ref().map_or(1000, |i| (i.sample * 1e6).round() as u32);
        self.wanted.sample.unwrap_or_else(now)
    }

    fn limits(&self) -> (f64, f64) {
        let own = self.info.as_ref().map_or((-HUGE, HUGE), |i| (i.u_min, i.u_max));
        self.wanted.limits.unwrap_or(own)
    }

    /// Only every n-th sample is sent when the serial link cannot carry all of them. `extra` is the
    /// length of time and reference in a data line.
    fn thinned(&self, extra: usize) -> u32 {
        if self.baud <= 0.0 {
            return 1;
        }
        // Two numbers of up to 12 characters, three spaces, checksum and line end; ten bits per
        // character, and a little air for the answers in between.
        let seconds = (extra + 24 + 3 + 3 + 1) as f64 * 10.0 / (0.95 * self.baud);
        (seconds / (self.sample() as f64 * 1e-6) - 1e-9).ceil().max(1.0) as u32
    }

    // ---- Orders ----

    fn order(&mut self, job: Job, body: String) -> u32 {
        self.id = self.id % 60_000 + 1;
        let line = format!("{} {body}", self.id);
        self.queue.push_back(Order { id: self.id, line, job, sent: None, tries: 0 });
        self.id
    }

    /// The same setting twice in the queue: only the newest counts.
    fn setting(&mut self, job: Job, body: String) {
        let same = |a: Job| std::mem::discriminant(&a) == std::mem::discriminant(&job);
        self.queue.retain(|o| !same(o.job) || o.is_out());
        self.order(job, body);
    }

    fn order_sample(&mut self, us: u32) {
        // Pieces of a controller for another sample time would only be refused.
        self.queue.retain(|o| o.job != Job::Controller || o.is_out());
        self.setting(Job::Sample(us), format!("rate {us}"));
    }

    fn order_limits(&mut self, lo: f64, hi: f64) {
        self.setting(Job::Limits, format!("limits {} {}", num(lo), num(hi)));
    }

    fn order_safety(&mut self, y: Option<(f64, f64)>) {
        let body = y.map_or("safe".into(), |(a, b)| format!("safe {} {}", num(a), num(b)));
        self.setting(Job::Safety, body);
    }

    fn order_recipe(&mut self, k: &Recipe) {
        let us = (k.ts * 1e6).round();
        for (word, numbers) in [
            ("new", vec![k.sections.len() as f64, us]),
            ("pi", vec![k.kp, k.ki_half, k.b]),
            ("d", vec![k.d_keep, k.d_gain, k.c]),
            ("pre", vec![k.reference_keep, k.ff_reference, k.ff_velocity, k.ff_acceleration]),
            ("out", vec![k.gain, k.u_min, k.u_max]),
            ("wind", vec![f64::from(k.hold), k.back, k.integral_sign]),
        ] {
            self.order(Job::Controller, words(word, &numbers));
        }
        for (i, q) in k.sections.iter().enumerate() {
            self.order(Job::Controller, words("sec", &[i as f64, q.b0, q.b1, q.b2, q.a1, q.a2]));
        }
    }

    // ---- Sending ----

    fn send(&mut self, line: &str) -> Result<(), String> {
        self.note('>', line);
        self.port.write(format!("{line}\n").as_bytes())
    }

    /// Sends what is due now. `true` when an answer may follow.
    fn talk(&mut self) -> Result<bool, String> {
        let now = self.clock;
        if self.phase == Phase::Connecting {
            if now >= self.deadline {
                return Err(self.why_silent());
            }
            if now >= self.ask {
                self.ask = now + ASK;
                self.send(seal("0 hello").trim_end())?;
                return Ok(true);
            }
            return Ok(false);
        }
        if let Some(s) = &mut self.stopping {
            if now - s.since > SILENCE {
                self.reconnect("The board did not confirm the stop. If the machine still moves, switch its power off.", true);
                return Ok(true);
            }
            if now >= s.again {
                s.again = now + STOP_AGAIN;
                self.send("!")?;
                return Ok(true);
            }
            return Ok(false);
        }
        let mut sent = false;
        if let Some(o) = self.queue.front_mut()
            && o.sent.is_none_or(|t| now - t >= REPEAT)
        {
            if o.tries == TRIES {
                self.reconnect("The board stopped answering.", true);
                return Ok(true);
            }
            o.tries += 1;
            o.sent = Some(now);
            let line = seal(&o.line);
            self.send(line.trim_end())?;
            sent = true;
        }
        if self.run.as_ref().is_some_and(|r| r.begun) {
            if now - self.heard > SILENCE {
                self.reconnect("The connection to the board broke off. It switches the actuator off by itself after one second.", true);
                return Ok(true);
            }
            if now >= self.alive {
                self.alive = now + ALIVE;
                self.port.write(b".\n")?;
                sent = true;
            }
        }
        if self.phase == Phase::Ready && self.queue.is_empty() {
            if self.asked.is_some_and(|t| now - t > SILENCE) {
                self.reconnect("The board stopped answering.", true);
                return Ok(true);
            }
            if now >= self.look {
                self.look = now + LOOK;
                self.asked = self.asked.or(Some(now));
                self.port.write(b"y\n")?;
                sent = true;
            }
        }
        Ok(sent)
    }

    fn fail(&mut self, why: String) {
        self.phase = Phase::Failed(why);
        self.queue.clear();
        self.run = None;
        self.stopping = None;
        self.measurement = None;
        let _ = self.port.write(b"!\n");
        // Otherwise nobody could open the port again as long as this session exists.
        self.port = Box::new(Closed);
    }

    /// Starts over with hello. The settings follow as soon as the board is back. A board that is `lost`
    /// is started again, which also takes it out of a boot loader that waits for a program.
    fn reconnect(&mut self, why: &str, lost: bool) {
        self.message = Some(why.into());
        self.queue.clear();
        self.run = None;
        self.stopping = None;
        self.phase = Phase::Connecting;
        self.measurement = None;
        self.asked = None;
        if lost {
            self.port.restart();
        }
        // If this fails, the next look at the port says why.
        let _ = self.send(seal("0 hello").trim_end());
        self.ask = self.clock + QUIET;
        self.deadline = self.clock + GIVE_UP;
        (self.bytes, self.readable) = (0, 0);
    }

    fn why_silent(&self) -> String {
        if self.bytes == 0 {
            "The board does not answer. Check that the Polecat sketch is loaded onto it, that this is the right port, \
             and that no other program uses the port, for example the serial monitor of the Arduino IDE."
        } else if (self.readable as f64) < 0.9 * self.bytes as f64 {
            "The board sends something, but it cannot be read. The baud rate is probably not the one at the top of the sketch."
        } else {
            "The board sends something, but it is not the Polecat sketch. Load firmware/polecat_board onto it first."
        }
        .into()
    }

    // ---- Receiving ----

    /// Works through the inbox. Everything after `new` has just arrived.
    fn listen(&mut self, new: usize) {
        let fresh = &self.inbox[new..];
        self.bytes += fresh.len();
        self.readable += fresh.iter().filter(|b| matches!(b, b' '..=b'~' | b'\r' | b'\n')).count();
        let Some(end) = self.inbox.iter().rposition(|b| *b == b'\n') else {
            if self.inbox.len() > 4096 {
                // Without line ends it is noise.
                self.inbox.clear();
            }
            return;
        };
        let rest = self.inbox.split_off(end + 1);
        let lines = std::mem::replace(&mut self.inbox, rest);
        for line in lines.split(|b| *b == b'\n') {
            if !line.is_empty() {
                self.line(String::from_utf8_lossy(line).trim_end_matches('\r'));
            }
        }
    }

    fn line(&mut self, line: &str) {
        let words = match protocol::unseal(line) {
            Some(Line::Data(body)) => {
                self.heard = self.clock;
                self.data(body);
                return;
            }
            Some(Line::Words(body)) => body,
            None => {
                // A damaged data line shows up as a gap later. Anything else may help to find a problem.
                if !line.starts_with(|c: char| c.is_ascii_digit()) {
                    let short: String = line.chars().take(120).collect();
                    self.note('<', &short);
                }
                return;
            }
        };
        self.heard = self.clock;
        self.asked = None;
        let w: Vec<&str> = words.split(' ').collect();
        if !matches!(w[0], "run" | "y") {
            self.note('<', line);
        }
        let number = |i: usize| w.get(i).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        match w[0] {
            "hello" => self.hello(&w),
            "boot" if self.phase == Phase::Connecting => self.ask = self.clock,
            "boot" => self.restarted(),
            "y" => self.measurement = w.get(1).and_then(|s| s.parse().ok()).filter(|y: &f64| y.is_finite()),
            "run" => self.running(number(2)),
            "ok" => self.confirmed(number(1)),
            "no" => self.refused(number(1), w.get(2).copied().unwrap_or("")),
            "bad" => {
                if let Some(o) = self.queue.front_mut() {
                    o.sent = None;
                }
            }
            "end" => {
                let value = w.get(5).and_then(|s| s.parse().ok()).unwrap_or(f64::NAN);
                self.ended(number(1), w.get(2).copied().unwrap_or(""), number(3), number(4), value);
            }
            _ => {}
        }
    }

    fn hello(&mut self, w: &[&str]) {
        // An answer to an earlier question may still come when we are already talking.
        if self.phase != Phase::Connecting {
            return;
        }
        let version = w.get(1).copied().unwrap_or("?");
        if version != protocol::VERSION.to_string() {
            return self.fail(format!(
                "The sketch on the board speaks version {version} of the protocol and this app version {}. Load the sketch that came with the app.",
                protocol::VERSION
            ));
        }
        let n: Vec<f64> = w.iter().skip(2).take(6).filter_map(|s| s.parse().ok()).collect();
        let [sample, u_min, u_max, sections, fastest, baud] = n[..] else { return };
        if !((1.0..=1e7).contains(&sample) && (1.0..=1e7).contains(&fastest) && u_min < u_max && (0.0..=64.0).contains(&sections) && baud >= 0.0) {
            return self.fail("The sketch on the board gives settings that make no sense. Check U_MIN and U_MAX at its top.".into());
        }
        self.info = Some(BoardInfo {
            name: w[8.min(w.len())..].join(" "),
            sample: sample * 1e-6,
            u_min: protocol::limit(u_min),
            u_max: protocol::limit(u_max),
            sections: sections as usize,
        });
        self.fastest = fastest as u32;
        self.baud = baud;
        self.phase = Phase::Ready;
        let Wanted { sample, limits, safety, recipe } = std::mem::take(&mut self.wanted);
        if let Some(us) = sample {
            self.order_sample(us);
        }
        if let Some((lo, hi)) = limits {
            self.order_limits(lo, hi);
        }
        if safety.is_some() {
            self.order_safety(safety);
        }
        if let Some(k) = &recipe {
            self.order_recipe(k);
        }
        self.wanted = Wanted { sample, limits, safety, recipe };
    }

    fn restarted(&mut self) {
        let test = if self.run.is_some() { ", so the machine was switched off" } else { "" };
        self.reconnect(&format!(
            "The board started again by itself{test}. Often a motor pulls the supply down when it starts: give the motor its own supply and connect the grounds."
        ), false);
    }

    fn confirmed(&mut self, id: u32) {
        let Some(o) = self.queue.pop_front_if(|o| o.id == id && o.is_out()) else { return };
        match o.job {
            Job::Sample(us) => {
                if let Some(i) = &mut self.info {
                    i.sample = us as f64 * 1e-6;
                }
            }
            Job::Run => self.begun(),
            _ => {}
        }
    }

    /// The board says that it is still at work, and how many samples it was too slow for.
    fn running(&mut self, late: u32) {
        let Some(r) = &mut self.run else { return };
        let first = r.late == 0;
        r.late = late;
        if late > 0 && first && r.experiment.is_none() {
            self.add("The board is too slow for this sample time, so the controller does not run as designed. Choose a longer one.".into());
        }
    }

    fn begun(&mut self) {
        if let Some(r) = &mut self.run {
            r.begun = true;
            self.alive = self.clock + ALIVE;
        }
    }

    fn refused(&mut self, id: u32, why: &str) {
        let Some(o) = self.queue.pop_front_if(|o| o.id == id && o.is_out()) else { return };
        if why == "hello" {
            // It does not know us any more.
            return self.restarted();
        }
        // What waits behind it is dropped as well and therefore not on the board either.
        for job in std::iter::once(o.job).chain(self.queue.drain(..).map(|o| o.job)) {
            match job {
                Job::Sample(_) => self.wanted.sample = None,
                Job::Limits => self.wanted.limits = None,
                Job::Safety => self.wanted.safety = None,
                Job::Controller => self.wanted.recipe = None,
                Job::Run | Job::Reference => {}
            }
        }
        let why = match why {
            "range" => "a number is outside of what the sketch allows",
            "fast" => "the sample time is too short for it",
            "sections" => "the controller has too many filter sections",
            "controller" => "it has no complete controller",
            "busy" => "the machine is running",
            _ => "it does not understand it",
        };
        let what = o.line.split_once(' ').map_or("", |(_, rest)| rest);
        self.message = Some(format!("The board refused \"{what}\", because {why}."));
        // A reference that is refused leaves the loop running with the old one.
        if o.job != Job::Reference && self.run.take().is_some() {
            self.phase = Phase::Ready;
        }
    }

    fn data(&mut self, body: &str) {
        let Some(run) = &mut self.run else { return };
        let mut w = body.split(' ');
        let Some(t) = w.next().and_then(|s| s.parse::<u32>().ok()) else { return };
        let mut value = || w.next().and_then(|s| s.parse::<f64>().ok()).filter(|x| x.is_finite());
        let (Some(r), Some(y), Some(u)) = (value(), value(), value()) else { return };
        if !run.begun {
            // Either the rest of an older experiment, or the confirmation got lost.
            if t != 0 {
                return;
            }
            run.begun = true;
            self.alive = self.clock + ALIVE;
        }
        // The difference is right even when the clock of the board has started over in between.
        let step = t.wrapping_sub(run.time as u32);
        if step % run.slot != 0 || step > u32::MAX / 2 || (step == 0 && run.count > 0) {
            return;
        }
        // The checksum of a data line is short, so one in 256 damaged lines gets through. A wrong time
        // would spoil everything after it. After a real gap the next line confirms it.
        if step / run.slot > JUMP {
            let sure = run.doubtful.is_some_and(|d| (1..=JUMP).contains(&(t.wrapping_sub(d) / run.slot)));
            run.doubtful = Some(t);
            if !sure {
                return;
            }
        }
        run.doubtful = None;
        run.time += step as u64;
        run.count += 1;
        self.trace.push(run.time as f64 * 1e-6, r, y, u);
        match self.phase {
            Phase::Running { .. } => {
                let progress = (run.time / run.slot as u64) as f64 / run.last as f64;
                self.phase = Phase::Running { progress: progress.min(1.0) };
            }
            _ if self.trace.len() > FOLLOW_SAMPLES + FOLLOW_SAMPLES / 10 => {
                let old = self.trace.len() - FOLLOW_SAMPLES;
                for v in [&mut self.trace.t, &mut self.trace.r, &mut self.trace.y, &mut self.trace.u] {
                    v.drain(..old);
                }
            }
            _ => {}
        }
    }

    fn ended(&mut self, id: u32, reason: &str, samples: u32, late: u32, value: f64) {
        if self.stopping.take().is_some() {
            // Another experiment may already be waiting for this moment.
            if self.run.is_none() {
                self.phase = Phase::Ready;
            }
            return;
        }
        if self.run.as_ref().is_some_and(|r| r.begun && r.id != id) {
            // The board does not know the experiment it was busy with: it has started again, and the line
            // that says so got lost.
            return self.restarted();
        }
        let Some(run) = self.run.take_if(|r| r.id == id) else { return };
        self.queue.clear();
        self.phase = Phase::Ready;
        let off = "so the board switched the actuator off.";
        match reason {
            "done" => {}
            "range" => self.add(format!("The measurement left the safe range at {}, {off}", tidy(value))),
            "sensor" => self.add(format!("The sensor gave no usable number, {off}")),
            "math" => self.add(format!("The controller calculated no usable number, {off}")),
            "hung" => self.add(format!("The sketch on the board hung for half a second, {off} Look for something that waits in readSensor().")),
            "silent" => self.add(format!("The board heard nothing from this app for a second, {off}")),
            _ => self.add("The board stopped the machine.".into()),
        }
        if late > 0 {
            self.add(format!("The board was too slow for {late} samples. Choose a longer sample time."));
        }
        if reason != "done" {
            return;
        }
        let lost = samples.saturating_sub(run.count);
        if lost > 0 {
            self.add(format!("{lost} of {samples} samples got lost on the way and were filled in."));
        }
        if let Some(e) = &run.experiment {
            self.record = record(e, run.slot, &self.trace);
            if self.record.is_none() {
                self.add("Hardly any samples arrived, so there is no record of this test.".into());
            }
        }
    }

    fn add(&mut self, text: String) {
        self.message = Some(match self.message.take() {
            Some(m) => format!("{m} {text}"),
            None => text,
        });
    }

    fn note(&mut self, sign: char, line: &str) {
        if self.log.len() == LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(format!("{sign} {line}"));
        self.logged += 1;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The board would notice the silence, but only after a second.
        let _ = self.port.write(b"!\n");
    }
}

/// Evenly spaced samples from those that arrived. Gaps get the actuator value from before and a
/// measurement in between.
fn record(e: &Experiment, slot: u32, t: &Trace) -> Option<Record> {
    if t.len() < 10 {
        return None;
    }
    let closed = matches!(e, Experiment::Loop { .. });
    let dt = slot as f64 * 1e-6;
    let place = |i: usize| (t.t[i] / dt).round() as usize;
    let mut out = Record { name: e.name().into(), dt, ..Default::default() };
    // At time zero the machine rests. If this sample is missing, it can be told from the next one.
    let (mut u, mut y, mut r, mut at) = (if closed { t.u[0] } else { 0.0 }, t.y[0], t.r[0], 0);
    for i in 0..t.len() {
        let gap = place(i) - at;
        for k in 0..gap {
            out.u.push(u);
            out.y.push(y + (t.y[i] - y) * k as f64 / gap as f64);
            out.r.push(r);
        }
        (u, y, r, at) = (t.u[i], t.y[i], t.r[i], place(i));
    }
    out.u.push(u);
    out.y.push(y);
    out.r.push(r);
    if !closed {
        out.r.clear();
    }
    Some(out)
}

/// `a` is larger than `b` by more than the rounding of a `float`.
fn over(a: f64, b: f64) -> bool {
    a > b + 1e-6 * b.abs()
}

fn words(word: &str, numbers: &[f64]) -> String {
    numbers.iter().fold(word.to_string(), |s, x| format!("{s} {}", num(*x)))
}

fn time(seconds: f64) -> String {
    if seconds >= 0.9995 {
        format!("{} s", tidy(seconds))
    } else if seconds >= 0.9995e-3 {
        format!("{} ms", tidy(seconds * 1e3))
    } else {
        format!("{} µs", tidy(seconds * 1e6))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::seal_data;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A board that says only what the test tells it to.
    #[derive(Clone, Default)]
    struct Puppet {
        says: Rc<RefCell<Vec<u8>>>,
        heard: Rc<RefCell<String>>,
        restarts: Rc<RefCell<usize>>,
        gone: Rc<RefCell<bool>>,
    }

    impl Drop for Puppet {
        fn drop(&mut self) {
            *self.gone.borrow_mut() = true;
        }
    }

    impl Puppet {
        fn say(&self, line: &str) {
            self.says.borrow_mut().extend_from_slice(line.as_bytes());
        }

        /// Everything the session has sent since the last look, without its looks at the measurement.
        fn heard(&self) -> String {
            std::mem::take(&mut *self.heard.borrow_mut()).split_inclusive('\n').filter(|l| *l != "y\n").collect()
        }
    }

    impl Port for Puppet {
        fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
            into.append(&mut self.says.borrow_mut());
            Ok(())
        }

        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.heard.borrow_mut().push_str(std::str::from_utf8(bytes).unwrap());
            Ok(())
        }

        fn restart(&mut self) {
            *self.restarts.borrow_mut() += 1;
        }
    }

    fn ready(sample: u32, baud: u32) -> (Session, Puppet) {
        let p = Puppet::default();
        let mut s = Session::new(Box::new(p.clone()));
        p.say(&seal(&format!("hello 1 {sample} -12 12 4 100 {baud} Puppet 2")));
        s.poll(0.0);
        assert_eq!(*s.phase(), Phase::Ready);
        p.heard();
        (s, p)
    }

    const STEP: Experiment = Experiment::Step { from: 0.0, to: 5.0, wait: 0.5, total: 2.0 };

    #[test]
    fn thinning_fits_every_line_through_the_link() {
        // The longest numbers the sketch writes.
        let line = seal_data("99999999 0 -1.23456e-10 -1.23456e-10");
        for baud in [9600, 57_600, 115_200, 921_600, 4_000_000] {
            for sample in [100, 1000, 2000, 5000, 20_000, 1_000_000] {
                let (s, _) = ready(sample, baud);
                let every = s.thinned(8 + 1);
                let time = |n: u32| (n * sample) as f64 * 1e-6 * baud as f64 / 10.0;
                assert!(time(every) >= line.len() as f64, "{baud} {sample} {every}");
                assert!(every == 1 || time(every - 1) < 1.1 * line.len() as f64, "{baud} {sample} {every}: more than needed");
            }
        }
        assert_eq!(ready(5000, 115_200).0.thinned(8), 1, "an Uno sends everything at 5 ms");
        assert_eq!(ready(100, 0).0.thinned(22), 1);
    }

    #[test]
    fn very_long_tests_are_thinned_as_well() {
        let (mut s, p) = ready(1000, 0);
        s.start(&Experiment::Step { from: 0.0, to: 5.0, wait: 10.0, total: 1000.0 }).unwrap();
        s.poll(0.0);
        assert!(p.heard().starts_with("1 step 3 333333 0 5 3333*"));
        assert!(s.message().unwrap().contains("very long"));
    }

    #[test]
    fn an_order_is_repeated_until_there_is_an_answer() {
        let (mut s, p) = ready(5000, 115_200);
        s.set_limits(-6.0, 6.0).unwrap();
        s.set_safety(Some((0.0, 9.5))).unwrap();
        s.poll(0.0);
        let first = seal("1 limits -6 6");
        assert_eq!(p.heard(), first, "only one at a time");
        s.poll(0.2);
        assert_eq!(p.heard(), "");
        s.poll(0.11);
        assert_eq!(p.heard(), first);
        p.say(&seal("bad"));
        s.poll(0.01);
        assert_eq!(p.heard(), first, "at once after a damaged line");
        // An answer to something else does not count, and neither does a damaged one.
        p.say(&seal("ok 7"));
        p.say("ok 1*0000\n");
        s.poll(0.01);
        assert_eq!(p.heard(), "");
        p.say(&seal("ok 1"));
        s.poll(0.01);
        assert_eq!(p.heard(), seal("2 safe 0 9.5"));
        // The newest value replaces one that has not left yet, and a silent board is given up.
        for _ in 0..40 {
            s.poll(0.1);
        }
        assert_eq!(*s.phase(), Phase::Connecting);
        assert!(s.message().unwrap().contains("stopped answering"));
    }

    #[test]
    fn a_refused_setting_starts_nothing() {
        let (mut s, p) = ready(5000, 115_200);
        s.set_safety(Some((0.0, 9.5))).unwrap();
        s.start(&STEP).unwrap();
        s.poll(0.0);
        p.say(&seal("no 1 range"));
        s.poll(0.01);
        assert_eq!(*s.phase(), Phase::Ready);
        assert!(s.message().unwrap().contains("refused \"safe 0 9.5\""), "{:?}", s.message());
        s.poll(1.0);
        assert!(!p.heard().contains("step"));
    }

    #[test]
    fn gaps_are_filled_and_the_start_is_known() {
        let (mut s, p) = ready(5000, 115_200);
        s.start(&STEP).unwrap();
        s.poll(0.0);
        // The confirmation and the first line got lost, later two more lines and a damaged one.
        p.say(&seal("ok 1"));
        for i in (1..=400).filter(|i| ![200, 201, 300].contains(i)) {
            let line = seal_data(&format!("{} 0 {} {}", i * 5000, i as f64 * 0.5, if i < 100 { 0 } else { 5 }));
            p.say(&if i == 250 { line.replacen("125.", "725.", 1).replacen(" 125 ", " 725 ", 1) } else { line });
        }
        s.poll(0.01);
        assert!(matches!(s.phase(), Phase::Running { progress } if *progress == 1.0));
        p.say(&seal("end 1 done 401 0 200"));
        s.poll(0.01);
        assert!(s.message().unwrap().contains("5 of 401 samples got lost"), "{:?}", s.message());
        let r = s.finished().unwrap();
        assert_eq!((r.len(), r.dt), (401, 0.005));
        for i in 1..=400 {
            assert!((r.y[i] - i as f64 * 0.5).abs() < 1e-9 && r.u[i] == if i < 100 { 0.0 } else { 5.0 }, "{i}: {} {}", r.y[i], r.u[i]);
        }
        assert_eq!((r.u[0], r.y[0]), (0.0, 0.5));
    }

    #[test]
    fn time_goes_on_when_the_clock_of_the_board_starts_over() {
        let (mut s, p) = ready(1_000_000, 115_200);
        s.wanted.recipe = Some(crate::virtual_board::empty());
        s.follow(1.0).unwrap();
        s.poll(0.0);
        p.say(&seal("ok 1"));
        let mut t = 0u32;
        for _ in 0..5000 {
            p.say(&seal_data(&format!("{t} 1 1 1")));
            t = t.wrapping_add(1_000_000);
        }
        s.poll(0.01);
        assert_eq!(s.live().len(), 5000);
        assert!((s.live().t[4999] - 4999.0).abs() < 1e-6);
        // Twice the same line, and a time between two samples, are mistakes.
        p.say(&seal_data(&format!("{} 1 1 1", t.wrapping_sub(1_000_000))));
        p.say(&seal_data(&format!("{} 1 1 1", t.wrapping_add(7))));
        s.poll(0.01);
        assert_eq!(s.live().len(), 5000);
    }

    #[test]
    fn stop_is_repeated_and_the_sign_of_life_goes_on() {
        let (mut s, p) = ready(5000, 115_200);
        s.start(&STEP).unwrap();
        s.poll(0.0);
        p.say(&seal("ok 1"));
        s.poll(0.01);
        p.heard();
        for _ in 0..100 {
            p.say(&seal("run 1"));
            s.poll(0.01);
        }
        assert_eq!(p.heard().matches(".\n").count(), 4, "every quarter of a second");
        s.stop();
        for _ in 0..25 {
            s.poll(0.01);
        }
        assert_eq!(p.heard(), "!\n!\n!\n");
        p.say(&seal("end 1 stopped 20 0 0"));
        s.poll(0.01);
        assert_eq!((s.phase(), p.heard().as_str()), (&Phase::Ready, ""));
        drop(s);
        assert_eq!(p.heard(), "!\n");
    }

    /// The boot loader of an Arduino Mega: while it waits, every character makes it wait longer.
    #[test]
    fn a_mega_gets_the_silence_it_needs() {
        let p = Puppet::default();
        let mut s = Session::new(Box::new(p.clone()));
        assert_eq!(p.heard(), seal("0 hello"), "at once, while the chip still starts");
        for _ in 0..120 {
            s.poll(0.02);
        }
        assert_eq!(p.heard(), "", "silent for 2.4 s");
        p.say("\n");
        p.say(&seal("boot"));
        s.poll(0.02);
        assert_eq!(p.heard(), seal("0 hello"), "at once after boot");
        // Another board that is only slow gets more of them, and in the end there is a sentence.
        for _ in 0..500 {
            s.poll(0.02);
        }
        assert!(p.heard().matches("hello").count() > 5);
        assert!(matches!(s.phase(), Phase::Failed(_)));
    }

    #[test]
    fn a_failed_session_lets_go_of_the_port() {
        let (mut s, p) = ready(5000, 115_200);
        *p.gone.borrow_mut() = false;
        s.fail("test".into());
        assert!(*p.gone.borrow());
        assert_eq!(p.heard(), "!\n");
        s.stop();
        s.poll(1.0);
    }

    #[test]
    fn a_board_that_starts_again_in_the_middle_is_noticed() {
        for lost in [false, true] {
            let (mut s, p) = ready(5000, 115_200);
            s.start(&STEP).unwrap();
            s.poll(0.0);
            p.say(&seal("ok 1"));
            p.say(&seal_data("0 0 0 0"));
            s.poll(0.01);
            // The supply breaks down in the middle of a line.
            p.say("5000 0 0.0");
            if lost {
                p.say(&seal("boot"));
                p.say(&seal("end 0 none 0 0 0"));
            } else {
                p.say("\n");
                p.say(&seal("boot"));
            }
            s.poll(0.01);
            assert_eq!(*s.phase(), Phase::Connecting);
            assert!(s.message().unwrap().contains("started again by itself"), "{:?}", s.message());
            assert_eq!(*p.restarts.borrow(), 0);
        }
    }

    #[test]
    fn a_board_that_is_lost_is_started_again() {
        let (mut s, p) = ready(5000, 115_200);
        for _ in 0..100 {
            s.poll(0.02);
        }
        assert_eq!(*s.phase(), Phase::Connecting);
        assert_eq!(*p.restarts.borrow(), 1);
        assert!(s.message().unwrap().contains("stopped answering"));
    }

    #[test]
    fn one_wrong_time_does_not_spoil_the_rest() {
        let (mut s, p) = ready(5000, 115_200);
        s.wanted.recipe = Some(crate::virtual_board::empty());
        s.follow(1.0).unwrap();
        s.poll(0.0);
        p.say(&seal("ok 1"));
        for i in 0..50 {
            p.say(&seal_data(&format!("{} 1 1 1", i * 5000)));
            if i == 20 {
                p.say(&seal_data("50000000 1 1 1"));
            }
        }
        s.poll(0.01);
        assert_eq!(s.live().len(), 50);
        // A real gap: the second line after it counts again.
        for i in 1000..1010 {
            p.say(&seal_data(&format!("{} 1 1 1", i * 5000)));
        }
        s.poll(0.01);
        assert_eq!(s.live().len(), 59);
    }

    #[test]
    fn the_sensor_can_be_watched_at_rest() {
        let (mut s, p) = ready(5000, 115_200);
        assert_eq!(s.measurement(), None);
        p.say(&seal("y 2.49"));
        s.poll(0.01);
        assert_eq!(s.measurement(), Some(2.49));
        p.say(&seal("y none"));
        s.poll(0.01);
        assert_eq!(s.measurement(), None);
    }

    #[test]
    fn a_board_that_cannot_keep_up_says_so_while_it_runs() {
        let (mut s, p) = ready(5000, 115_200);
        s.wanted.recipe = Some(crate::virtual_board::empty());
        s.follow(1.0).unwrap();
        s.poll(0.0);
        p.say(&seal("ok 1"));
        p.say(&seal("run 1 0"));
        s.poll(0.01);
        assert_eq!(s.message(), None);
        p.say(&seal("run 1 12"));
        p.say(&seal("run 1 40"));
        s.poll(0.01);
        assert_eq!(s.message().unwrap().matches("too slow").count(), 1);
    }

    #[test]
    fn settings_without_sense_are_refused() {
        for h in ["0 -12 12 4 100 115200", "nan -12 12 4 100 115200", "5000 12 -12 4 100 115200", "5000 -12 12 1e9 100 115200", "5000 -12 12 4 0 115200"] {
            let p = Puppet::default();
            let mut s = Session::new(Box::new(p.clone()));
            p.say(&seal(&format!("hello 1 {h} Puppet")));
            s.poll(0.0);
            assert!(matches!(s.phase(), Phase::Failed(e) if e.contains("make no sense")), "{h}");
        }
    }

    #[test]
    fn a_wrong_version_is_named() {
        let p = Puppet::default();
        let mut s = Session::new(Box::new(p.clone()));
        p.say(&seal("hello 2 something new"));
        s.poll(0.0);
        assert!(matches!(s.phase(), Phase::Failed(e) if e.contains("speaks version 2")));
    }
}
