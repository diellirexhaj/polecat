//! The step Board: connect, measure, load the controller, run it, compare with the prediction.

use crate::charts::{self, Value, empty, readout, stacked};
use crate::kit::{self, Mark, Row, choice, dot, explain, fact, main_button, note, problem, section, show_number, switch};
use crate::plot::{View, bounds, pad, sample_at};
use crate::state::{Chart, Origin, State, Step, Tab};
use crate::theme::{Role, pal, text};
use egui::{Id, Rect, RichText, Stroke, Ui};
use polecat_core::advice::duration;
use polecat_core::controller::Recipe;
use polecat_core::ident as record;
use polecat_core::project;
use polecat_core::sim::{Rng, Scenario, Shape, Trace, round_nicely, simulate};
use polecat_core::tf::tidy_digits;
use polecat_link::{Experiment, Phase, PortInfo, Session, VirtualBoard, open, ports};

pub const SKETCH: &str = include_str!("../../../firmware/polecat_board/polecat_board.ino");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Test {
    Step,
    Switching,
    Sweep,
    Relay,
}

pub struct Board {
    pub session: Option<Session>,
    pub simulated: bool,
    ports: Vec<PortInfo>,
    looked: f64,
    port: Option<String>,
    last_poll: f64,
    /// How much the simulated machine differs from the model, in percent.
    difference: f64,
    speed: f64,
    pub test: Test,
    from: f64,
    to: f64,
    size: f64,
    bias: f64,
    total: f64,
    /// Which machine the values above were chosen for.
    chosen_for: Option<String>,
    /// Which machine was on the screen when the board was connected.
    made_for: Option<String>,
    guard: bool,
    guard_low: f64,
    guard_high: f64,
    pub reference: f64,
    /// Controller that is on the board now.
    pub sent: Option<Recipe>,
    /// What the simulation expects of the closed loop test that runs.
    pub prediction: Option<Trace>,
    closed: bool,
    trouble: Option<String>,
    seen_log: usize,
}

impl Default for Board {
    fn default() -> Self {
        Board {
            session: None,
            simulated: true,
            ports: vec![],
            looked: f64::NEG_INFINITY,
            port: None,
            last_poll: 0.0,
            difference: 10.0,
            speed: 1.0,
            test: Test::Step,
            from: 0.0,
            to: 0.0,
            size: 0.0,
            bias: 0.0,
            total: 1.0,
            chosen_for: None,
            made_for: None,
            guard: false,
            guard_low: -1.0,
            guard_high: 1.0,
            reference: 0.0,
            sent: None,
            prediction: None,
            closed: false,
            trouble: None,
            seen_log: 0,
        }
    }
}

impl Board {
    pub fn moving(&self) -> bool {
        self.session.as_ref().is_some_and(|s| matches!(s.phase(), Phase::Running { .. } | Phase::Following))
    }

    pub fn ready(&self) -> bool {
        self.session.as_ref().is_some_and(|s| matches!(s.phase(), Phase::Ready))
    }

    /// Whether something could be moving: also while a lost connection is being picked up again.
    pub fn stoppable(&self) -> bool {
        self.moving() || self.session.as_ref().is_some_and(|s| !self.simulated && matches!(s.phase(), Phase::Connecting))
    }

    pub fn stop(&mut self) {
        if let Some(s) = &mut self.session {
            s.stop();
        }
    }

    /// Time a test takes, compared with the length on the slider.
    fn times(&self) -> f64 {
        match self.test {
            Test::Step => 1.0,
            Test::Switching | Test::Relay => 2.0,
            Test::Sweep => 3.0,
        }
    }

    fn try_it(&mut self, r: Result<(), String>) -> bool {
        self.trouble = r.err();
        self.trouble.is_none()
    }
}

/// Name for the kind of machine on the screen. Changing its numbers does not change the kind.
/// A formula counts as one kind, or `exact`ly as the one that is written.
fn kind_of(s: &project::Source, exact: bool) -> String {
    match s {
        _ if s.kind().is_some() => s.kind().map_or("", |m| m.id).into(),
        project::Source::Measured { record, .. } => format!("file {record}"),
        project::Source::Formula { text } if exact => format!("formula {text}"),
        project::Source::Formula { .. } => "formula".into(),
        project::Source::Library { id, .. } => id.clone(),
    }
}

/// Another machine is on the screen than the one the board belongs to.
fn follow_the_screen(s: &mut State) {
    let kind = kind_of(&s.project.source, s.board.simulated);
    if s.board.session.is_none() || s.board.made_for.as_ref() == Some(&kind) {
        return;
    }
    s.board.stop();
    s.board.sent = None;
    s.board.prediction = None;
    if s.board.simulated {
        connect_simulated(s);
    } else {
        let t = "Another machine is on the screen now, so the board was stopped. Check that the right one is connected.";
        s.board.trouble = Some(t.into());
        s.say(false, t);
    }
    s.board.made_for = Some(kind);
}

/// Moves the conversation with the board on. Called all the time, whatever is on the screen, and also while
/// the window is hidden. `now` is in seconds and has to go on in both cases.
pub fn poll(ctx: &egui::Context, s: &mut State, now: f64) {
    if !ctx.text_edit_focused() {
        follow_the_screen(s);
    }
    let dt = (now - s.board.last_poll).max(0.0);
    s.board.last_poll = now;
    let Some(session) = &mut s.board.session else { return };
    // After a long pause a simulated machine must not try to catch up with minutes at once.
    session.poll(if s.board.simulated { dt.min(0.25) } else { dt });
    let record = session.finished();
    let failed = matches!(session.phase(), Phase::Failed(_));
    let new = session.logged().saturating_sub(s.board.seen_log);
    s.board.seen_log = session.logged();
    let news: Vec<String> = session.log().iter().rev().take(new).rev().cloned().collect();
    for l in news {
        s.say(true, l);
    }
    if failed {
        s.board.sent = None;
    }
    if let Some(mut r) = record {
        let closed = s.board.closed;
        r.origin = s.project.source.kind().map_or(record::Origin::Unknown, |m| record::Origin::Machine(m.id.into()));
        let name = s.add_record(r);
        s.tell(ctx, format!("Recorded “{name}”"));
        if closed {
            s.set.tab = Tab::Records;
        } else {
            s.show_chart(Chart::Measurement);
            s.fit(ctx);
        }
    }
    let busy = s.board.session.as_ref().is_some_and(|x| !matches!(x.phase(), Phase::Failed(_)));
    if busy {
        if s.board.moving() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }
}

/// Sensible sizes for the tests of this machine. Only another machine brings new ones, so that nothing
/// that somebody has set disappears again.
fn choose(s: &mut State) {
    let key = kind_of(&s.project.source, false);
    if s.board.chosen_for.as_ref() == Some(&key) || s.board.moving() {
        return;
    }
    let r = s.project.reality;
    let most = if r.limits_on { r.u_max } else { 1.0 };
    let g = &s.a.plant;
    let runs_away = g.integrators() > 0 || g.poles().iter().any(|p| p.re > 0.0);
    let b = &mut s.board;
    b.from = 0.0;
    b.to = round_nicely(most * if runs_away { 0.2 } else { 0.4 });
    b.bias = if r.u_min >= 0.0 { round_nicely(most * 0.4) } else { 0.0 };
    b.size = round_nicely(most * 0.3);
    let end = s.a.alone.as_ref().and_then(|t| t.t.last().copied()).unwrap_or(s.project.scenario.duration);
    b.total = round_nicely(if runs_away { s.project.scenario.duration * 1.5 } else { end * 1.2 }).max(r.sample * 60.0);
    b.reference = s.project.scenario.size;
    let far = s.project.scenario.size.abs().max(1e-9) * 4.0;
    if !b.guard {
        b.guard_low = -far;
        b.guard_high = far;
    }
    b.chosen_for = Some(key);
}

pub fn connect_simulated(s: &mut State) {
    let mut rng = Rng(s.project.reality.seed.wrapping_mul(31) + 7);
    let (g, m) = project::vary(&s.project.source, &s.a.plant, &mut rng, s.board.difference);
    // A sensor without any noise would make measuring look easier than it is.
    let mut reality = s.project.reality;
    reality.noise = reality.noise.max(2.0 * reality.resolution);
    match VirtualBoard::new(&g, m, reality, s.board.speed) {
        Ok(b) => {
            begin(s, Session::new(Box::new(b)));
            s.say(true, "Simulated board connected");
        }
        Err(e) => {
            s.board.session = None;
            s.board.trouble = Some(e);
        }
    }
}

fn begin(s: &mut State, x: Session) {
    s.board.session = Some(x);
    s.board.trouble = None;
    s.board.seen_log = 0;
    s.board.sent = None;
    s.board.prediction = None;
    s.board.made_for = Some(kind_of(&s.project.source, s.board.simulated));
}

fn connect(s: &mut State) {
    if s.board.simulated {
        return connect_simulated(s);
    }
    let Some(name) = s.board.port.clone() else {
        s.board.trouble = Some("Choose the port of the board first.".into());
        return;
    };
    // The old connection has to let go of the port first.
    s.board.session = None;
    match open(&name, s.set.baud) {
        Ok(p) => {
            begin(s, Session::new(p));
            s.say(true, format!("Opened {name}"));
        }
        Err(e) => s.board.trouble = Some(e),
    }
}

pub fn send(s: &mut State) -> bool {
    let recipe = match &s.a.recipe {
        Ok(r) => r.clone(),
        Err(e) => {
            s.board.trouble = Some(e.clone());
            return false;
        }
    };
    let result = match &mut s.board.session {
        Some(x) => x.send_controller(&recipe),
        None => return false,
    };
    let ok = s.board.try_it(result) && limits(s);
    if ok {
        s.board.sent = Some(recipe);
    }
    ok
}

/// Tells the board how far the actuator may go. Without limits in the project, those of the sketch count.
fn limits(s: &mut State) -> bool {
    let r = s.project.reality;
    // A model from a file counts from its working point, the actuator does not.
    let rest = s.project.source.rest().map_or(0.0, |x| x.0);
    let Some(x) = &mut s.board.session else { return false };
    let own = x.info().map(|i| (i.u_min, i.u_max));
    let result = match (r.limits_on, own) {
        (true, _) => x.set_limits(r.u_min + rest, r.u_max + rest),
        (false, Some((a, b))) => x.set_limits(a, b),
        (false, None) => Ok(()),
    };
    s.board.try_it(result)
}

/// The closed loop test, and what the simulation says about it beforehand.
pub fn run_loop(s: &mut State) {
    if s.a.recipe.as_ref().ok() != s.board.sent.as_ref() && !send(s) {
        return;
    }
    let total = s.project.scenario.duration;
    let wait = total * 0.05;
    // From where the machine is now. A joint that stands at 3 rad must not first fly back to zero.
    let from = s.board.session.as_ref().and_then(|x| x.measurement()).unwrap_or(0.0);
    let to = s.board.reference;
    let little = (0.02 * s.project.scenario.size.abs()).max(3.0 * s.project.reality.resolution);
    if (to - from).abs() < little {
        s.board.trouble = Some(format!("The machine is already at {}, so nothing would move. Choose another reference.", tidy_digits(from, 4)));
        return;
    }
    if !guard(s) {
        return;
    }
    let Some(x) = &mut s.board.session else { return };
    let r = x.start(&Experiment::Loop { from, to, wait, total: total + wait });
    if s.board.try_it(r) {
        s.board.closed = true;
        let scenario = Scenario { shape: Shape::Step, size: to - from, duration: total, load: 0.0, ..s.project.scenario };
        let machine = s.project.source.library();
        s.board.prediction = simulate(&s.a.plant, machine, &s.project.controller, &s.project.reality, &scenario).ok().map(|mut t| {
            t.t.iter_mut().for_each(|x| *x += wait);
            t.y.iter_mut().chain(&mut t.r).for_each(|x| *x += from);
            t
        });
        s.show_chart(Chart::Live);
    }
}

/// Sends the safe range. `false` when it makes no sense, and then nothing may start.
fn guard(s: &mut State) -> bool {
    let g = s.board.guard.then_some((s.board.guard_low, s.board.guard_high));
    if let Some(x) = &mut s.board.session {
        let r = x.set_safety(g);
        return s.board.try_it(r);
    }
    false
}

pub fn start_test(s: &mut State) {
    choose(s);
    let r = s.project.reality;
    let b = &s.board;
    let long = b.total * b.times();
    let e = match b.test {
        Test::Step => Experiment::Step { from: b.from, to: b.to, wait: b.total * 0.08, total: b.total },
        Test::Switching => Experiment::Prbs { bias: b.bias, size: b.size, hold: (b.total / 40.0).max(r.sample * 4.0), total: long },
        Test::Sweep => {
            let fast = (0.12 / r.sample).min(400.0 / b.total);
            Experiment::Chirp { bias: b.bias, size: b.size, slow: (1.0 / b.total).min(fast / 10.0), fast, total: long }
        }
        Test::Relay => {
            let band = (r.noise * 3.0).max(r.resolution * 2.0);
            Experiment::Relay { bias: b.bias, size: b.size, band, total: long }
        }
    };
    let result = match &mut s.board.session {
        Some(x) => x.set_sample(r.sample),
        None => return,
    };
    if !s.board.try_it(result) {
        return;
    }
    // A controller belongs to its sample time, so the board has just forgotten one with another.
    if s.board.sent.as_ref().is_some_and(|k| (k.ts - r.sample).abs() > 1e-7) {
        s.board.sent = None;
    }
    if !limits(s) || !guard(s) {
        return;
    }
    let result = match &mut s.board.session {
        Some(x) => x.start(&e),
        None => return,
    };
    if s.board.try_it(result) {
        s.board.closed = false;
        s.board.prediction = None;
        s.show_chart(Chart::Live);
    }
}

pub fn panel(ui: &mut Ui, s: &mut State) {
    choose(s);
    let connected = s.board.session.as_ref().is_some_and(|x| !matches!(x.phase(), Phase::Failed(_)));
    let moving = s.board.moving();

    section(ui, "Connection");
    ui.add_enabled_ui(!connected, |ui| {
        choice(
            ui,
            &mut s.board.simulated,
            &[
                (true, "Simulated board", "Runs the same firmware logic against a simulated machine. Good for learning and for trying everything safely."),
                (false, "Real board", "An Arduino, ESP32, Pico or Teensy with the Polecat sketch, connected over USB."),
            ],
        );
        ui.add_space(3.0);
        if s.board.simulated {
            Row::new("Difference", 0.0..=40.0).unit("%").help("A real machine is never exactly like its model. The simulated one differs by up to this much, and you do not get to see how.").show(ui, &mut s.board.difference);
            Row::new("Speed", 0.1..=100.0).log().unit("×").help("Runs the simulated machine faster or slower than real time. Useful for heaters and tanks.").show(ui, &mut s.board.speed);
        } else {
            real(ui, s);
        }
    });
    ui.add_space(4.0);
    if connected {
        let r = ui.add_sized([ui.available_width(), 25.0], egui::Button::new("Disconnect"));
        explain(&r, "Switches the actuator off and closes the port.");
        if r.clicked() {
            s.board.stop();
            s.board.session = None;
            s.board.sent = None;
            s.say(true, "Disconnected");
        }
    } else if main_button(ui, "Connect", s.board.simulated || s.board.port.is_some()).clicked() {
        connect(s);
    }
    state_line(ui, s);
    if let Some(t) = &s.board.trouble {
        problem(ui, t);
    }

    let ready = s.board.ready();
    ui.add_enabled_ui(ready, |ui| {
        section(ui, "Measure the machine");
        choice(
            ui,
            &mut s.board.test,
            &[
                (Test::Step, "Step", "The input jumps once. Simple, and good enough for most machines."),
                (Test::Switching, "Switching", "The input jumps up and down at random. Finds more about the machine and drifts less."),
                (Test::Sweep, "Sweep", "A sine that gets faster and faster. Shows resonances, and gives a measured Bode diagram."),
                (Test::Relay, "Relay", "Switches against the measurement, so the machine swings gently at its critical frequency."),
            ],
        );
        ui.add_space(3.0);
        let unit = s.project.source.signals().input_unit;
        let r = s.project.reality;
        let (lo, hi) = match s.board.session.as_ref().and_then(|x| x.info()) {
            _ if r.limits_on => (r.u_min, r.u_max),
            Some(i) => (i.u_min.max(-1e6), i.u_max.min(1e6)),
            None => (-1.0, 1.0),
        };
        let b = &mut s.board;
        if b.test == Test::Step {
            Row::new("Input before", lo..=hi).wide().unit(&unit).help("Value of the actuator before the jump.").show(ui, &mut b.from);
            Row::new("Input after", lo..=hi).wide().unit(&unit).help("Value of the actuator after the jump. Start small.").show(ui, &mut b.to);
        } else {
            Row::new("Middle", lo..=hi).unit(&unit).help("The actuator moves around this value.").show(ui, &mut b.bias);
            Row::new("Size", 0.0..=hi.abs().max(lo.abs())).unit(&unit).help("How far the actuator moves to both sides.").show(ui, &mut b.size);
        }
        Row::new("Length", 0.001..=3600.0).log().unit("s").help("Time for one jump. The slow part of the machine should have time to settle.").show(ui, &mut b.total);
        if b.test != Test::Step {
            fact(ui, "The test takes", &duration(b.total * b.times()), "This kind of test needs more time than one jump, to see slow and fast parts of the machine.");
        }
        ui.add_space(4.0);
        if main_button(ui, "Start the test", ready).clicked() {
            start_test(s);
        }

        section(ui, "Run the controller");
        let unit = s.project.source.signals().output_unit;
        let far = (s.project.scenario.size.abs() * 5.0).max(1e-6);
        let changed = Row::new("Reference", -far..=far).wide().unit(&unit).help("Where the machine should go.").show(ui, &mut s.board.reference);
        if changed && let Some(x) = s.board.session.as_mut().filter(|x| matches!(x.phase(), Phase::Following)) {
            let r = x.follow(s.board.reference);
            s.board.try_it(r);
        }
        let fresh = s.a.recipe.as_ref().ok() == s.board.sent.as_ref() && s.board.sent.is_some();
        fact(ui, "On the board", if fresh { "this design" } else if s.board.sent.is_some() { "an older design" } else { "nothing yet" }, "Whether the controller on the board is the one on the screen. A test loads it by itself.");
        ui.add_space(3.0);
        if main_button(ui, "Load it and test", ready).on_hover_text("Loads the controller, makes one step and compares it with the prediction.").clicked() {
            run_loop(s);
        }
    });
    let following = s.board.session.as_ref().is_some_and(|x| matches!(x.phase(), Phase::Following));
    if ready || following {
        ui.horizontal(|ui| {
            if ready && kit::quiet(ui, "Keep running", "Runs the controller until you stop it. The reference can be changed all the time.").clicked() {
                let fresh = s.a.recipe.as_ref().ok() == s.board.sent.as_ref();
                if (fresh || send(s)) && guard(s) {
                    s.board.closed = true;
                    s.board.prediction = None;
                    if let Some(x) = &mut s.board.session {
                        let r = x.follow(s.board.reference);
                        s.board.try_it(r);
                    }
                    s.show_chart(Chart::Live);
                }
            }
        });
        if following {
            let unit = s.project.source.signals().output_unit;
            let far = (s.project.scenario.size.abs() * 5.0).max(1e-6);
            if Row::new("Reference now", -far..=far).wide().unit(&unit).help("Moves the running machine.").show(ui, &mut s.board.reference)
                && let Some(x) = &mut s.board.session
            {
                let r = x.follow(s.board.reference);
                s.board.try_it(r);
            }
        }
    }
    if s.board.stoppable() {
        ui.add_space(4.0);
        stop_button(ui, s);
    }

    section(ui, "Safety");
    let unit = s.project.source.signals().output_unit;
    // The board gets the range when something starts, so it cannot change while something runs.
    ui.add_enabled_ui(!moving, |ui| {
        switch(ui, &mut s.board.guard, "Stop when the output leaves a range", "The board itself switches the actuator off, even if the computer is slow or the cable falls out.");
        ui.add_enabled_ui(s.board.guard, |ui| {
            let far = (s.project.scenario.size.abs() * 20.0).max(1e-6);
            Row::new("Lowest", -far..=far).wide().unit(&unit).help("Below this the board switches the actuator off.").show(ui, &mut s.board.guard_low);
            Row::new("Highest", -far..=far).wide().unit(&unit).help("Above this the board switches the actuator off.").show(ui, &mut s.board.guard_high);
        });
    });
    note(ui, "The board also stops by itself when it hears nothing from Polecat for a second. The key Esc stops it while this window is in front.");
}

pub fn stop_button(ui: &mut Ui, s: &mut State) {
    let p = pal();
    let b = egui::Button::new(RichText::new("Stop  (Esc)").font(crate::theme::medium(13.0)).color(if p.dark { p.back } else { egui::Color32::WHITE }))
        .fill(p.bad)
        .stroke(Stroke::NONE)
        .min_size(egui::vec2(ui.available_width().min(270.0), 28.0));
    let r = ui.add(b);
    explain(&r, "Switches the actuator off now.");
    if r.clicked() {
        s.board.stop();
    }
}

fn real(ui: &mut Ui, s: &mut State) {
    let now = ui.input(|i| i.time);
    if now - s.board.looked > 2.0 {
        s.board.looked = now;
        s.board.ports = ports();
        let gone = s.board.port.as_ref().is_some_and(|p| !s.board.ports.iter().any(|q| q.name == *p));
        if s.board.port.is_none() || gone {
            s.board.port = s.board.ports.first().map(|p| p.name.clone());
        }
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
    if cfg!(target_arch = "wasm32") {
        note(ui, "A browser cannot reach a real board. The desktop app can.");
    } else if s.board.ports.is_empty() {
        note(ui, "No board was found. Plug it in; it appears here by itself.");
    }
    for p in &s.board.ports {
        let on = s.board.port.as_ref() == Some(&p.name);
        if ui.selectable_label(on, RichText::new(&p.label).font(text(12.0))).clicked() {
            s.board.port = Some(p.name.clone());
        }
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new("Speed of the port").font(text(12.0)).color(pal().ink2));
        egui::ComboBox::from_id_salt("baud").selected_text(s.set.baud.to_string()).show_ui(ui, |ui| {
            for b in [57_600, 115_200, 230_400, 500_000, 921_600, 1_000_000, 2_000_000] {
                ui.selectable_value(&mut s.set.baud, b, b.to_string());
            }
        });
    });
    ui.horizontal_wrapped(|ui| {
        note(ui, "First time? Load the sketch onto the board with the Arduino IDE.");
        if ui.button("Save the sketch…").clicked() {
            crate::files::save(ui.ctx(), s, "polecat_board.ino", SKETCH.as_bytes(), "Sketch");
        }
    });
}

fn state_line(ui: &mut Ui, s: &State) {
    let Some(x) = &s.board.session else { return };
    let (mark, t) = match x.phase() {
        Phase::Connecting => (Mark::Note, "Waiting for the board to answer…".to_string()),
        Phase::Ready => (Mark::Good, x.info().map_or("Connected".into(), |i| format!("{}, {} per sample", i.name, duration(i.sample)))),
        Phase::Running { progress } => (Mark::Good, format!("Test running, {} %", (progress * 100.0).round())),
        Phase::Following => (Mark::Good, "The controller is running".into()),
        Phase::Failed(e) => (Mark::Bad, e.clone()),
    };
    let sensor = x.measurement();
    ui.add_space(3.0);
    ui.horizontal_top(|ui| {
        dot(ui, mark);
        ui.add(egui::Label::new(RichText::new(t).font(text(12.0)).color(pal().ink)).wrap());
    });
    if let Some(y) = sensor {
        fact(ui, "Sensor now", &format!("{} {}", tidy_digits(y, 4), s.project.source.signals().output_unit), "What the board measures while nothing runs. Move the machine by hand: the sign and the size should be right.");
    }
    if let Some(m) = x.message() {
        ui.horizontal_top(|ui| {
            dot(ui, Mark::Warning);
            ui.add(egui::Label::new(RichText::new(m).font(text(12.0)).color(pal().ink2)).wrap());
        });
    }
}

/// The chart with what the board sends.
pub fn live(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let Some(x) = &s.board.session else {
        return empty(ui, rect, "No board connected", "Connect one on the left. The simulated board works without any hardware.");
    };
    let t = x.live();
    if t.len() < 2 {
        let what = if s.board.ready() { "Start a test on the left." } else { "One moment." };
        return empty(ui, rect, "Nothing measured yet", what);
    }
    let sig = s.project.source.signals();
    let prediction = s.board.prediction.as_ref();
    let start = t.t[0];
    let mut end = t.t[t.len() - 1];
    if let Some(p) = prediction {
        end = end.max(p.t.last().copied().unwrap_or(0.0));
    }
    // While following, show the last ten seconds or what there is.
    let following = matches!(x.phase(), Phase::Following);
    let from = if following { (end - s.project.scenario.duration * 6.0).max(start) } else { start };
    let first = t.t.partition_point(|v| *v < from);
    let refs = t.r[first..].iter().filter(|v| v.is_finite());
    let (lo, hi) = bounds(t.y[first..].iter().chain(refs).chain(prediction.iter().flat_map(|p| p.y.iter())));
    let (ul, uh) = bounds(&t.u[first..]);
    let (a, b) = stacked(ui, rect, id, view, [from, end.max(from + 1e-6)], pad(lo, hi, 0.1), pad(ul, uh, 0.14));
    if s.board.closed {
        a.series(&t.t, &t.r, Stroke::new(1.3, Role::Reference.color()));
    }
    if let Some(p) = prediction {
        a.series(&p.t, &p.y, Stroke::new(1.7, Role::Real.color()));
        b.series(&p.t, &p.u, Stroke::new(1.3, Role::Real.color()));
        a.tag(a.area.left_top() + egui::vec2(3.0, 2.0), "orange: predicted by the simulation", &[egui::Align2::LEFT_TOP]);
    }
    a.series(&t.t, &t.y, Stroke::new(2.0, Role::Measured.color()));
    b.series(&t.t, &t.u, Stroke::new(1.6, Role::Measured.color()));
    b.tag(b.area.left_top() + egui::vec2(2.0, 2.0), "input", &[egui::Align2::LEFT_TOP]);
    let x = a.pointer().or(b.pointer()).map(|p| p.0);
    a.cursor(x);
    b.cursor(x);
    if let Some((x, _)) = a.pointer() {
        let mut rows: Vec<Value> = vec![];
        let val = |v: f64, unit: &str| format!("{} {unit}", tidy_digits(v, 4));
        if let Some(v) = sample_at(&t.t, &t.y, x) {
            rows.push((Some(Role::Measured.color()), "board".into(), val(v, &sig.output_unit)));
        }
        if let Some(v) = prediction.and_then(|p| sample_at(&p.t, &p.y, x)) {
            rows.push((Some(Role::Real.color()), "predicted".into(), val(v, &sig.output_unit)));
        }
        if let Some(v) = sample_at(&t.t, &t.u, x) {
            rows.push((None, "input".into(), val(v, &sig.input_unit)));
        }
        readout(&a, &duration(x), &rows);
    }
    a.finish(ui, view, true);
    let mut below = View { x: view.x, y: None };
    b.finish(ui, &mut below, true);
    view.x = below.x;
}

/// How well the prediction met the measurement of the last closed loop test, in percent.
pub fn agreement(measured: &Trace, prediction: &Trace) -> Option<f64> {
    let pairs: Vec<(f64, f64)> = measured
        .t
        .iter()
        .zip(&measured.y)
        .filter_map(|(t, y)| sample_at(&prediction.t, &prediction.y, *t).map(|p| (*y, p)))
        .collect();
    if pairs.len() < 8 {
        return None;
    }
    let mean = pairs.iter().map(|p| p.0).sum::<f64>() / pairs.len() as f64;
    let off: f64 = pairs.iter().map(|(y, p)| (y - p).powi(2)).sum();
    let all: f64 = pairs.iter().map(|(y, _)| (y - mean).powi(2)).sum();
    (all > 0.0).then(|| 100.0 * (1.0 - (off / all).sqrt()))
}

/// Uses the best model of a measurement as the machine.
pub fn use_fit(ctx: &egui::Context, s: &mut State, i: usize) {
    let Some(name) = s.record.clone() else { return };
    let Some(fit) = s.chosen_fits().and_then(|f| f.get(i)).cloned() else { return };
    let (of, signals) = match s.chosen_record().map(|r| r.origin.clone()).unwrap_or_default() {
        record::Origin::File { input, input_unit, output, output_unit } => (None, Some(project::Signals { input, input_unit, output, output_unit })),
        record::Origin::Machine(id) => (Some(id), None),
        record::Origin::Unknown => (s.project.source.kind().map(|m| m.id.to_string()), None),
    };
    let title = of.as_ref().map_or(format!("Model of {name}"), |_| format!("{}, measured", s.project.name.trim_end_matches(", measured")));
    if !s.use_source(project::Source::Measured { record: name.clone(), fit, of, signals }, &title) {
        let t = s.trouble.clone().unwrap_or_default();
        return s.tell(ctx, t);
    }
    s.origin = Origin::Measured;
    s.tell(ctx, "This model is now the machine");
    s.tune(ctx);
}

pub fn go(s: &mut State) {
    s.set.step = Step::Board;
}

/// Value for a field, or a dash.
pub fn or_dash(x: Option<f64>) -> String {
    x.map_or("–".into(), show_number)
}

pub use charts::neat;

#[cfg(test)]
mod tests {
    use super::*;

    struct Desk {
        ctx: egui::Context,
        s: State,
        now: f64,
    }

    impl Desk {
        fn new(id: &str) -> Desk {
            let ctx = egui::Context::default();
            let mut s = State::new(project::Project::for_machine(id), Default::default());
            s.project.reality.noise = 0.0;
            s.tune(&ctx);
            while s.tuning.busy() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                s.refresh(&ctx);
            }
            s.refresh(&ctx);
            s.board.difference = 0.0;
            choose(&mut s);
            connect_simulated(&mut s);
            let mut d = Desk { ctx, s, now: 0.0 };
            d.run(1.0);
            assert!(d.s.board.ready(), "{:?}", d.s.board.session.as_ref().unwrap().phase());
            d
        }
        fn run(&mut self, seconds: f64) {
            for _ in 0..(seconds / 0.02).ceil() as usize {
                self.now += 0.02;
                poll(&self.ctx, &mut self.s, self.now);
                self.s.refresh(&self.ctx);
            }
        }
    }

    #[test]
    fn a_test_starts_from_where_the_machine_is() {
        let mut d = Desk::new("dc-position");
        d.s.board.reference = 1.0;
        run_loop(&mut d.s);
        assert!(d.s.board.moving(), "{:?}", d.s.board.trouble);
        d.run(d.s.project.scenario.duration * 2.0 + 1.0);
        assert!(d.s.board.ready());
        // The joint stays where it is, so the next test must not send it home first.
        let at = d.s.board.session.as_ref().unwrap().measurement().unwrap();
        assert!((at - 1.0).abs() < 0.05, "{at}");
        run_loop(&mut d.s);
        assert!(!d.s.board.moving() && d.s.board.trouble.take().unwrap().contains("already"));
        d.s.board.reference = 1.5;
        run_loop(&mut d.s);
        d.run(d.s.project.scenario.duration * 2.0 + 1.0);
        let r = d.s.project.records.last().unwrap();
        assert!(r.y.iter().all(|y| (0.9..1.7).contains(y)), "{:?}", bounds(&r.y));
        assert_eq!(r.origin, record::Origin::Machine("dc-position".into()));
        let fits = agreement(d.s.board.session.as_ref().unwrap().live(), d.s.board.prediction.as_ref().unwrap()).unwrap();
        assert!(fits > 90.0, "{fits}");
    }

    #[test]
    fn a_wrong_safe_range_starts_nothing() {
        let mut d = Desk::new("dc-position");
        (d.s.board.guard, d.s.board.guard_low, d.s.board.guard_high) = (true, 2.0, -2.0);
        run_loop(&mut d.s);
        assert!(!d.s.board.moving() && d.s.board.trouble.is_some());
        d.s.board.trouble = None;
        start_test(&mut d.s);
        assert!(!d.s.board.moving() && d.s.board.trouble.is_some());
    }

    #[test]
    fn a_safe_range_stays_until_another_machine_comes() {
        let mut d = Desk::new("dc-position");
        (d.s.board.guard, d.s.board.guard_low, d.s.board.guard_high) = (true, -0.3, 0.4);
        d.s.project.scenario.duration *= 2.0;
        d.s.project.name = "My joint".into();
        choose(&mut d.s);
        assert_eq!((d.s.board.guard_low, d.s.board.guard_high), (-0.3, 0.4));
        // It also works: the joint leaves the range and the board stops.
        d.s.refresh(&d.ctx);
        d.s.board.reference = 1.0;
        run_loop(&mut d.s);
        d.run(3.0);
        assert!(!d.s.board.moving());
        assert!(d.s.log.iter().any(|l| l.text.contains("safe") || l.text.contains("range")), "{:?}", d.s.board.session.as_ref().unwrap().message());
    }

    #[test]
    fn another_machine_stops_the_board() {
        let mut d = Desk::new("dc-position");
        d.s.board.reference = 1.0;
        run_loop(&mut d.s);
        d.run(0.1);
        assert!(d.s.board.moving() && d.s.board.sent.is_some());
        d.s.use_source(project::Source::machine("tank"), "");
        d.run(0.02);
        assert!(!d.s.board.moving() && d.s.board.sent.is_none() && d.s.board.prediction.is_none());
        d.run(1.0);
        assert!(d.s.board.ready());
        // Other numbers of the same machine are no reason to stop.
        let was = d.s.board.session.as_ref().unwrap().logged();
        if let project::Source::Library { values, .. } = &mut d.s.project.source {
            values[0] *= 1.1;
        }
        d.run(0.1);
        assert_eq!(d.s.board.session.as_ref().unwrap().logged(), was);
    }

    #[test]
    fn the_board_forgets_a_controller_of_another_sample_time() {
        let mut d = Desk::new("dc-position");
        assert!(send(&mut d.s));
        d.run(0.5);
        d.s.project.reality.sample *= 2.0;
        d.s.refresh(&d.ctx);
        start_test(&mut d.s);
        assert!(d.s.board.moving() && d.s.board.sent.is_none(), "{:?}", d.s.board.trouble);
    }

    #[test]
    fn agreement_is_hundred_percent_for_the_same_curve() {
        let mut a = Trace::with_capacity(20);
        for i in 0..20 {
            a.push(i as f64, 1.0, (i as f64 * 0.3).sin(), 0.0);
        }
        assert!((agreement(&a, &a).unwrap() - 100.0).abs() < 1e-9);
        let flat = Trace { y: vec![0.0; 20], ..a.clone() };
        assert!(agreement(&a, &flat).unwrap() < 20.0);
    }
}
