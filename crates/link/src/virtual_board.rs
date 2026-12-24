//! A board that exists only in this program, with a simulated machine on its pins. It follows the same
//! protocol as the sketch in `firmware/`, so the whole app can be tried without any hardware.

use crate::Port;
use crate::protocol::{self, Bits, HUGE, Line, VERSION, num, seal, seal_data};
use polecat_core::Tf;
use polecat_core::controller::{Digital, Recipe, Section};
use polecat_core::plants::Machine;
use polecat_core::sim::{Reality, Rig};
use std::f64::consts::TAU;

const SECTIONS: usize = 8;
/// Seconds without a sign of life until the machine is switched off.
const SILENCE: f64 = 1.0;
/// All pieces of a controller except its sections, one bit each.
const PIECES: u32 = 0b1_1111;

pub struct VirtualBoard {
    plant: Tf,
    machine: Option<(&'static Machine, Vec<f64>)>,
    reality: Reality,
    /// Seconds of the machine in one second of the app.
    speed: f64,
    name: String,
    rig: Rig,
    /// The machine would run away without control, so it is held at rest between the tests.
    held: bool,
    /// Sample time in µs, now and at the start.
    sample: u32,
    own_sample: u32,
    limits: (f64, f64),
    safe: (f64, f64),
    recipe: Recipe,
    /// Pieces of the controller that have arrived.
    have: u32,
    run: Option<Run>,
    /// The end line of the last run, for a host that missed it.
    end: String,
    greeted: bool,
    last_order: u32,
    line: Vec<u8>,
    out: String,
    /// Time of the machine that is not used up yet, and time of the app since the last sign of life.
    carry: f64,
    silent: f64,
    /// Newest measurement.
    seen: f64,
}

struct Run {
    id: u32,
    kind: Kind,
    every: u32,
    last: u32,
    /// Number of the sample within its slot, and of the slot. Data goes out at the start of a slot.
    phase: u32,
    slot: u32,
    time: u32,
    /// Actuator or reference in this slot.
    wish: f64,
    sent: u32,
}

enum Kind {
    Step { from: f64, to: f64, at: u32 },
    Prbs { bias: f64, size: f64, hold: u32, bits: Bits },
    Chirp { bias: f64, size: f64, turns: f64, rate: f64, growth: f64 },
    Relay { bias: f64, size: f64, band: f64, centre: f64, up: bool },
    Loop { from: f64, to: f64, at: u32, control: Box<Digital>, begun: bool },
}

impl Run {
    fn new(id: u32, kind: Kind, every: u32, last: u32) -> Run {
        let mut run = Run { id, kind, every, last, phase: 0, slot: 0, time: 0, wish: 0.0, sent: 0 };
        run.enter();
        run
    }

    /// The input for a new slot.
    fn enter(&mut self) {
        let slot = self.slot;
        match &mut self.kind {
            Kind::Step { from, to, at } | Kind::Loop { from, to, at, .. } => self.wish = if slot >= *at { *to } else { *from },
            Kind::Prbs { bias, size, hold, bits } => {
                if slot > 0 && (slot - 1).is_multiple_of(*hold) {
                    self.wish = if bits.next() { *bias + *size } else { *bias - *size };
                }
            }
            Kind::Chirp { bias, size, turns, rate, growth } => {
                if slot > 0 {
                    self.wish = *bias + *size * (TAU * *turns).sin();
                    *turns = (*turns + *rate).fract();
                    *rate += *rate * *growth;
                }
            }
            Kind::Relay { .. } => {}
        }
    }

    fn advance(&mut self, sample: u32) {
        self.time = self.time.wrapping_add(sample);
        self.phase += 1;
        if self.phase == self.every {
            self.phase = 0;
            self.slot = self.slot.wrapping_add(1);
            self.enter();
        }
    }
}

impl VirtualBoard {
    /// `reality` gives the sample time, the limits and all flaws of the machine. With `speed` 10, a
    /// minute of the machine passes in six seconds.
    pub fn new(plant: &Tf, machine: Option<(&'static Machine, Vec<f64>)>, reality: Reality, speed: f64) -> Result<Self, String> {
        if !(speed > 0.0 && speed.is_finite()) {
            return Err("The speed of the virtual board has to be larger than zero.".into());
        }
        let sample = (reality.sample * 1e6).round();
        if !(1.0..=1e7).contains(&sample) {
            return Err("The sample time has to be between a microsecond and 10 seconds.".into());
        }
        let reality = Reality { sample: sample * 1e-6, ..reality };
        let rig = rig(plant, &machine, &reality)?;
        // A machine that falls over or rolls away alone is held by hand until a test starts.
        let held = plant.integrators() > 1 || plant.poles().iter().any(|p| p.re > 1e-9 * p.norm());
        let name = match &machine {
            Some((m, _)) => format!("Virtual board: {}", m.name),
            None => "Virtual board".into(),
        };
        let mut board = VirtualBoard {
            plant: plant.clone(),
            machine,
            reality,
            speed,
            name,
            rig,
            held,
            sample: sample as u32,
            own_sample: sample as u32,
            limits: (0.0, 0.0),
            safe: (0.0, 0.0),
            recipe: empty(),
            have: 0,
            run: None,
            end: "end 0 none 0 0 0".into(),
            greeted: false,
            last_order: 0,
            line: vec![],
            out: seal("boot"),
            carry: 0.0,
            silent: 0.0,
            seen: f64::NAN,
        };
        board.defaults();
        Ok(board)
    }

    fn own_limits(&self) -> (f64, f64) {
        if self.reality.limits_on { (self.reality.u_min, self.reality.u_max) } else { (-HUGE, HUGE) }
    }

    fn defaults(&mut self) {
        self.set_sample(self.own_sample);
        self.limits = self.own_limits();
        self.safe = (-HUGE, HUGE);
        self.have = 0;
    }

    fn set_sample(&mut self, us: u32) {
        if us != self.sample {
            self.sample = us;
            self.reality.sample = us as f64 * 1e-6;
            // The numbers of a controller belong to its sample time.
            self.have = 0;
            self.fresh_rig();
        }
    }

    /// The machine as it was before anything happened.
    fn fresh_rig(&mut self) {
        if let Ok(r) = rig(&self.plant, &self.machine, &self.reality) {
            self.rig = r;
        }
    }

    fn say(&mut self, body: &str) {
        self.out.push_str(&seal(body));
    }

    // ---- Orders ----

    fn receive(&mut self, line: &str) {
        match line {
            "" => return,
            "." => {
                self.silent = 0.0;
                let answer = self.run.as_ref().map(|r| format!("run {} 0", r.id));
                let answer = answer.unwrap_or_else(|| self.end.clone());
                return self.say(&answer);
            }
            "?" => return self.hello(),
            "y" => {
                let y = if self.seen.abs() <= HUGE { num(self.seen) } else { "none".into() };
                return self.say(&format!("y {y}"));
            }
            _ => {}
        }
        let Some(Line::Words(body)) = protocol::unseal(line) else { return self.say("bad") };
        self.silent = 0.0;
        let mut w = body.split(' ');
        let id: u32 = w.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let word = w.next().unwrap_or("");
        let numbers: Option<Vec<f64>> = w.map(|s| s.parse().ok().filter(|x: &f64| x.abs() <= HUGE)).collect();
        if word == "hello" {
            self.finish("stopped", 0.0);
            self.defaults();
            self.greeted = true;
            self.last_order = 0;
            return self.hello();
        }
        if self.greeted && id == self.last_order {
            // Only the confirmation got lost. Doing it twice would start a test twice.
            return self.say(&format!("ok {id}"));
        }
        let done = match numbers {
            _ if !self.greeted => Err("hello"),
            Some(n) => self.carry_out(id, word, &n),
            None => Err("what"),
        };
        match done {
            Ok(()) => {
                self.last_order = id;
                self.say(&format!("ok {id}"));
            }
            Err(why) => self.say(&format!("no {id} {why}")),
        }
    }

    fn hello(&mut self) {
        let (lo, hi) = self.own_limits();
        let text = format!("hello {VERSION} {} {} {} {SECTIONS} 1 0 {}", self.sample, num(lo), num(hi), self.name);
        self.say(&text);
    }

    fn carry_out(&mut self, id: u32, word: &str, n: &[f64]) -> Result<(), &'static str> {
        if word == "ref" {
            let ([r], Some(Run { kind: Kind::Loop { from, to, .. }, wish, .. })) = (n, &mut self.run) else { return Err("what") };
            (*from, *to, *wish) = (*r, *r, *r);
            return Ok(());
        }
        if self.run.is_some() {
            return Err("busy");
        }
        let k = &mut self.recipe;
        match (word, n) {
            ("rate", [us]) => {
                if !(1.0..=1e7).contains(us) {
                    return Err("fast");
                }
                self.set_sample(*us as u32);
            }
            ("limits", [lo, hi]) => {
                // The other side writes its numbers as float, so compare them like that.
                let (a, b) = self.own_limits();
                if !(lo < hi && *lo as f32 >= a as f32 && *hi as f32 <= b as f32) {
                    return Err("range");
                }
                self.limits = (*lo, *hi);
            }
            ("safe", []) => self.safe = (-HUGE, HUGE),
            ("safe", [lo, hi]) if lo < hi => self.safe = (*lo, *hi),
            ("new", [count, us]) => {
                if *count > SECTIONS as f64 {
                    return Err("sections");
                }
                if *us != self.sample as f64 {
                    return Err("fast");
                }
                self.have = 0;
                k.ts = us * 1e-6;
                k.sections = vec![Section { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }; *count as usize];
            }
            ("pi", [kp, ki_half, b]) => {
                (k.kp, k.ki_half, k.b) = (*kp, *ki_half, *b);
                self.have |= 1;
            }
            ("d", [keep, gain, c]) => {
                (k.d_keep, k.d_gain, k.c) = (*keep, *gain, *c);
                self.have |= 2;
            }
            ("pre", [keep, r, v, a]) => {
                (k.reference_keep, k.ff_reference, k.ff_velocity, k.ff_acceleration) = (*keep, *r, *v, *a);
                self.have |= 4;
            }
            ("out", [gain, lo, hi]) => {
                (k.gain, k.u_min, k.u_max) = (*gain, *lo, *hi);
                self.have |= 8;
            }
            ("wind", [hold, back, sign]) => {
                (k.hold, k.back, k.integral_sign) = (*hold != 0.0, *back, *sign);
                self.have |= 16;
            }
            ("sec", [i, b0, b1, b2, a1, a2]) if (*i as usize) < k.sections.len() => {
                k.sections[*i as usize] = Section { b0: *b0, b1: *b1, b2: *b2, a1: *a1, a2: *a2 };
                self.have |= 32 << *i as usize;
            }
            ("step", [every, last, from, to, at]) => {
                self.start(id, Kind::Step { from: *from, to: *to, at: *at as u32 }, *every, *last)?
            }
            ("prbs", [every, last, bias, size, hold]) => {
                let hold = (*hold as u32).max(1);
                self.start(id, Kind::Prbs { bias: *bias, size: *size, hold, bits: Bits::new() }, *every, *last)?
            }
            ("chirp", [every, last, bias, size, rate, growth]) => {
                let kind = Kind::Chirp { bias: *bias, size: *size, turns: 0.0, rate: *rate, growth: *growth };
                self.start(id, kind, *every, *last)?
            }
            ("relay", [every, last, bias, size, band]) => {
                let kind = Kind::Relay { bias: *bias, size: *size, band: *band, centre: 0.0, up: true };
                self.start(id, kind, *every, *last)?
            }
            ("loop", [every, last, from, to, at]) => {
                let kind = Kind::Loop { from: *from, to: *to, at: *at as u32, control: self.control()?, begun: false };
                self.start(id, kind, *every, *last)?
            }
            ("follow", [every, r]) => {
                let kind = Kind::Loop { from: *r, to: *r, at: 0, control: self.control()?, begun: false };
                self.start(id, kind, *every, u32::MAX as f64)?
            }
            _ => return Err("what"),
        }
        Ok(())
    }

    fn control(&self) -> Result<Box<Digital>, &'static str> {
        if self.have != PIECES | (((1 << self.recipe.sections.len()) - 1) << 5) {
            return Err("controller");
        }
        let mut k = self.recipe.clone();
        k.u_min = k.u_min.max(self.limits.0);
        k.u_max = k.u_max.min(self.limits.1);
        Ok(Box::new(Digital::new(k)))
    }

    fn start(&mut self, id: u32, kind: Kind, every: f64, last: f64) -> Result<(), &'static str> {
        if !(every >= 1.0 && last >= 1.0) {
            return Err("what");
        }
        self.run = Some(Run::new(id, kind, every as u32, last as u32));
        Ok(())
    }

    // ---- Time ----

    /// One sample, in the same order as `tick()` in the sketch.
    fn tick(&mut self) {
        let y = self.rig.measure();
        self.seen = y;
        let Some(run) = &mut self.run else {
            if !self.held {
                self.rig.run(0.0, 0.0);
            }
            return;
        };
        if !(y.abs() <= HUGE) {
            return self.finish("sensor", 0.0);
        }
        if y < self.safe.0 || y > self.safe.1 {
            return self.finish("range", y);
        }
        if run.slot > run.last {
            return self.finish("done", y);
        }
        let (lo, hi) = self.limits;
        let clamp = |u: f64| u.max(lo).min(hi);
        let mut r = 0.0;
        let u = match &mut run.kind {
            Kind::Loop { control, begun, .. } => {
                if !*begun {
                    *begun = true;
                    control.reset(y);
                }
                r = run.wish;
                let u = control.step(r, y);
                // The sketch ends the run here too, instead of going on with zero.
                let u = if control.overflow { f64::NAN } else { u };
                // Clamping hides a result that is not a number, but the integral keeps it.
                if u.is_finite() && control.integral.is_finite() { clamp(u) } else { f64::NAN }
            }
            Kind::Relay { bias, size, band, centre, up } => {
                if run.slot == 0 {
                    *centre += (y - *centre) / (run.phase + 1) as f64;
                    0.0
                } else {
                    if y > *centre + *band {
                        *up = false;
                    } else if y < *centre - *band {
                        *up = true;
                    }
                    clamp(if *up { *bias + *size } else { *bias - *size })
                }
            }
            _ if run.slot == 0 => 0.0,
            _ => clamp(run.wish),
        };
        if u.is_nan() {
            return self.finish("math", y);
        }
        if run.phase == 0 {
            run.sent = run.sent.wrapping_add(1);
            let line = seal_data(&format!("{} {} {} {}", run.time, num(r), num(y), num(u)));
            self.out.push_str(&line);
        }
        run.advance(self.sample);
        self.rig.run(u, 0.0);
    }

    fn finish(&mut self, reason: &str, y: f64) {
        let Some(run) = self.run.take() else { return };
        self.end = format!("end {} {reason} {} 0 {}", run.id, run.sent, num(y));
        self.say(&self.end.clone());
        if self.held || !(self.rig.position().abs() < 1e12) {
            self.fresh_rig();
        }
    }
}

impl Port for VirtualBoard {
    fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
        into.extend_from_slice(self.out.as_bytes());
        self.out.clear();
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        for b in bytes {
            match b {
                b'!' => {
                    // Works at once, even in the middle of a line.
                    self.line.clear();
                    if self.run.is_some() {
                        self.finish("stopped", 0.0);
                    } else {
                        self.say(&self.end.clone());
                    }
                }
                b'\n' => {
                    let line = std::mem::take(&mut self.line);
                    if line.len() > protocol::LONGEST {
                        self.say("bad");
                    } else {
                        self.receive(&String::from_utf8_lossy(&line));
                    }
                }
                b'\r' => {}
                b => self.line.push(*b),
            }
        }
        Ok(())
    }

    fn elapse(&mut self, seconds: f64) {
        let sample = self.reality.sample;
        self.carry += seconds.max(0.0) * self.speed;
        self.silent += seconds.max(0.0);
        if self.run.is_none() {
            // Nobody looks, so there is no need to catch up after a long pause.
            self.carry = self.carry.min(sample.max(1.0));
        }
        while self.carry >= sample {
            self.carry -= sample;
            // `silent` is already at the end of this stretch of time, the sample may be earlier.
            if self.run.is_some() && self.silent - self.carry / self.speed > SILENCE {
                self.finish("silent", 0.0);
            }
            self.tick();
        }
    }
}

fn rig(plant: &Tf, machine: &Option<(&'static Machine, Vec<f64>)>, reality: &Reality) -> Result<Rig, String> {
    Rig::new(plant, machine.as_ref().map(|(m, v)| (*m, v.as_slice())), reality)
}

/// A controller that does nothing, until its pieces arrive.
pub(crate) fn empty() -> Recipe {
    Recipe {
        ts: 0.0,
        gain: 0.0,
        kp: 0.0,
        ki_half: 0.0,
        d_keep: 0.0,
        d_gain: 0.0,
        b: 0.0,
        c: 0.0,
        sections: vec![],
        u_min: 0.0,
        u_max: 0.0,
        hold: false,
        back: 0.0,
        integral_sign: 1.0,
        reference_keep: 0.0,
        ff_reference: 0.0,
        ff_velocity: 0.0,
        ff_acceleration: 0.0,
    }
}
