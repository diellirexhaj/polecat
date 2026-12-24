//! The whole way from the click to the record, with the virtual board at the other end.

use polecat_core::controller::*;
use polecat_core::ident::{self, Model, Record};
use polecat_core::parse::parse;
use polecat_core::plants;
use polecat_core::sim::{Reality, Rng, Scenario, simulate};
use polecat_link::{Experiment, Phase, Port, Session, VirtualBoard, open};

fn reality() -> Reality {
    Reality { sample: 0.002, u_min: -12.0, u_max: 12.0, ..Default::default() }
}

fn session(plant: &str, reality: Reality) -> Session {
    connect(Box::new(VirtualBoard::new(&parse(plant).unwrap(), None, reality, 1.0).unwrap()))
}

fn connect(port: Box<dyn Port>) -> Session {
    let mut s = Session::new(port);
    assert_eq!(*s.phase(), Phase::Connecting);
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    s
}

/// Polls like an app with 60 frames per second.
fn wait(s: &mut Session, done: impl Fn(&Session) -> bool) {
    for _ in 0..200_000 {
        if done(s) {
            return;
        }
        s.poll(1.0 / 60.0);
    }
    panic!("nothing happened: {:?} {:?} {:?}", s.phase(), s.message(), s.log().iter().rev().take(10).collect::<Vec<_>>());
}

fn record(s: &mut Session, e: Experiment) -> Record {
    s.start(&e).unwrap();
    assert!(matches!(s.phase(), Phase::Running { .. }));
    wait(s, |s| *s.phase() == Phase::Ready);
    let r = s.finished().unwrap_or_else(|| panic!("{e:?}: {:?}", s.message()));
    assert!(s.finished().is_none(), "a record comes only once");
    r
}

fn pi() -> Recipe {
    let limits = Limits { min: -12.0, max: 12.0, anti_windup: AntiWindup::Hold };
    Controller::from_pid(Pid { kp: 1.5, ki: 12.0, kd: 0.01, tf: 0.01, b: 0.8, c: 0.0 }).digital(0.002, limits).unwrap()
}

const MOTOR: &str = "3/(0.15s+1)";

#[test]
fn says_who_it_is() {
    let s = session(MOTOR, reality());
    let i = s.info().unwrap();
    assert_eq!((i.name.as_str(), i.sample, i.u_min, i.u_max, i.sections), ("Virtual board", 0.002, -12.0, 12.0, 8));
    assert_eq!(s.message(), None);
    assert!(s.log().iter().any(|l| l.starts_with("> 0 hello*")) && s.log().iter().any(|l| l.starts_with("< hello 1 2000 ")));

    let m = plants::find("dc-speed").unwrap();
    let b = VirtualBoard::new(&m.tf(&m.defaults()), Some((m, m.defaults())), Reality { limits_on: false, ..reality() }, 1.0);
    let s = connect(Box::new(b.unwrap()));
    assert_eq!(s.info().unwrap().name, "Virtual board: DC motor, speed");
    assert_eq!(s.info().unwrap().u_max, f64::INFINITY);
}

#[test]
fn step_record_shows_the_true_machine() {
    let mut s = session("3 exp(-0.02s)/(0.15s+1)", Reality { noise: 0.01, ..reality() });
    // Starting from 2 V: the record has to show that the machine was at rest before.
    let r = record(&mut s, Experiment::Step { from: 2.0, to: 6.0, wait: 0.5, total: 1.5 });
    assert_eq!((r.dt, r.len(), r.r.len()), (0.002, 751, 0));
    assert_eq!((r.u[0], r.u[1], r.u[249], r.u[250], r.u[750]), (0.0, 2.0, 2.0, 6.0, 6.0));
    let f = ident::fit(&r, Model::First).unwrap();
    assert!((f.tf.num[0] - 3.0).abs() < 0.03 && (f.tf.den[0] - 0.15).abs() < 0.003, "{}", f.tf);
    // The board needs half a sample to calculate, which looks like dead time.
    assert!((f.tf.delay - 0.021).abs() < 0.002, "{}", f.tf);
}

#[test]
fn switching_test_finds_the_parameters() {
    let mut s = session("5/(s^2/400 + 0.03s + 1)", Reality { noise: 0.02, ..reality() });
    let r = record(&mut s, Experiment::Prbs { bias: 1.0, size: 2.0, hold: 0.05, total: 6.0 });
    assert!(r.u[1..].iter().all(|u| *u == 3.0 || *u == -1.0));
    let changes: Vec<usize> = (2..r.len()).filter(|i| r.u[*i] != r.u[*i - 1]).collect();
    assert!(changes.len() > 40 && changes.iter().all(|i| (i - 1) % 25 == 0), "{changes:?}");
    let f = ident::fit(&r, Model::Second).unwrap();
    for (v, want) in f.values.iter().zip([5.0, 20.0, 0.3]) {
        assert!((v.value / want - 1.0).abs() < 0.03, "{:?}", f.values);
    }
}

#[test]
fn sweep_and_relay_measure_the_frequency_response() {
    let mut s = session("2/(0.05s+1)^3", reality());
    let r = record(&mut s, Experiment::Chirp { bias: 1.0, size: 4.0, slow: 0.2, fast: 20.0, total: 20.0 });
    let g = parse("2/(0.05s+1)^3").unwrap();
    let good: Vec<_> = ident::spectrum(&r).into_iter().filter(|m| m.coherence > 0.99 && m.w > 3.0 && m.w < 60.0).collect();
    assert!(good.len() > 10, "{}", good.len());
    for m in good {
        let want = g.at(m.w);
        assert!((m.value - want).norm() < 0.1 * want.norm().max(0.1), "{}: {} {want}", m.w, m.value);
    }
    // 1/(Ts+1)³ is critical at gain 8 and √3/T rad/s. The delay of a slow board would move this point.
    s.set_sample(0.0004).unwrap();
    let r = record(&mut s, Experiment::Relay { bias: 0.0, size: 3.0, band: 0.0, total: 6.0 });
    let (ku, tu) = ident::relay(&r).unwrap();
    let period = std::f64::consts::TAU * 0.05 / 3f64.sqrt();
    assert!((ku / 4.0 - 1.0).abs() < 0.08 && (tu / period - 1.0).abs() < 0.05, "{ku} {tu} {period}");
}

#[test]
fn closed_loop_equals_the_simulation() {
    let plant = parse("5 exp(-0.004s)/(s(0.1s+1))").unwrap();
    let limits = reality().limits();
    let c = Controller {
        pid: Pid { kp: 2.0, ki: 3.0, kd: 0.08, tf: 0.006, b: 0.7, c: 0.1 },
        blocks: vec![
            Block { on: true, kind: Kind::Notch { w: 90.0, depth_db: 20.0, width: 0.4 } },
            Block { on: true, kind: Kind::Lowpass { w: 400.0, order: 1 } },
        ],
        feedforward: Feedforward { reference: 0.05, velocity: 0.01, acceleration: 0.0 },
        reference_filter: 0.01,
        ..Default::default()
    };
    let scenario = Scenario { size: 4.0, duration: 2.0, ..Default::default() };
    let want = simulate(&plant, None, &c, &reality(), &scenario).unwrap();
    let mut s = connect(Box::new(VirtualBoard::new(&plant, None, reality(), 1.0).unwrap()));
    s.send_controller(&c.digital(0.002, limits).unwrap()).unwrap();
    let r = record(&mut s, Experiment::Loop { from: 0.0, to: 4.0, wait: 0.0, total: 2.0 });
    assert_eq!(r.len(), want.len());
    assert_eq!(r.r, want.r);
    for i in 0..r.len() {
        assert!((r.y[i] - want.y[i]).abs() < 1e-3 && (r.u[i] - want.u[i]).abs() < 2e-2, "{i}: {} {}, {} {}", r.y[i], want.y[i], r.u[i], want.u[i]);
    }
}

#[test]
fn follows_and_changes_the_reference_on_the_way() {
    let mut s = session(MOTOR, reality());
    assert!(s.follow(1.0).unwrap_err().contains("no controller"));
    s.send_controller(&pi()).unwrap();
    s.follow(5.0).unwrap();
    assert_eq!(*s.phase(), Phase::Following);
    wait(&mut s, |s| s.live().y.last().is_some_and(|y| (y - 5.0).abs() < 0.01));
    for i in 0..20 {
        s.follow(5.0 - i as f64 * 0.5).unwrap();
    }
    wait(&mut s, |s| s.live().r.last() == Some(&-4.5) && s.live().y.last().is_some_and(|y| (y + 4.5).abs() < 0.01));
    assert!(s.start(&Experiment::Step { from: 0.0, to: 1.0, wait: 0.0, total: 1.0 }).unwrap_err().contains("Stop it first"));
    assert!(s.set_limits(-1.0, 1.0).is_err());
    // A long time later the trace has not grown without end.
    for _ in 0..60 * 60 {
        s.poll(1.0 / 60.0);
    }
    let n = s.live().len();
    assert!((20_000..=22_000).contains(&n), "{n}");
    assert!(s.live().t.windows(2).all(|t| (t[1] - t[0] - 0.002).abs() < 1e-9));
    s.stop();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.message().is_none() && s.finished().is_none());
}

#[test]
fn stops_at_the_safety_limit() {
    let mut s = session("20/s", reality());
    s.set_safety(Some((-10.0, 10.0))).unwrap();
    s.start(&Experiment::Step { from: 0.0, to: 5.0, wait: 0.1, total: 3.0 }).unwrap();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.message().unwrap().contains("safe range at 10."), "{:?}", s.message());
    assert!(s.finished().is_none());
    let last = *s.live().y.last().unwrap();
    assert!(last > 9.0 && last <= 10.0, "{last}");
    // Outside of the range it cannot start again until the range is changed.
    s.start(&Experiment::Step { from: 0.0, to: 5.0, wait: 0.1, total: 3.0 }).unwrap();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.live().is_empty() && s.message().is_some());
    s.set_safety(None).unwrap();
    record(&mut s, Experiment::Step { from: 0.0, to: 1.0, wait: 0.1, total: 0.5 });
}

#[test]
fn a_controller_that_blows_up_switches_off() {
    let mut s = session(MOTOR, reality());
    // A filter with a pole far outside of the unit circle.
    let wild = Section { b0: 1.0, b1: 0.0, b2: 0.0, a1: -1e20, a2: 0.0 };
    s.send_controller(&Recipe { sections: vec![wild], hold: false, ..pi() }).unwrap();
    s.start(&Experiment::Loop { from: 0.0, to: 1.0, wait: 0.0, total: 1.0 }).unwrap();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.message().unwrap().contains("calculated no usable number"), "{:?}", s.message());
    assert!(s.live().u.iter().all(|u| u.abs() <= 12.0) && s.finished().is_none());
}

#[test]
fn stop_works_at_any_moment() {
    let step = Experiment::Step { from: 0.0, to: 5.0, wait: 0.1, total: 3.0 };
    let mut s = session(MOTOR, reality());
    s.stop();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    // Before the order has even left.
    s.start(&step).unwrap();
    s.stop();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.live().is_empty());
    // In the middle, and a new start in the same frame.
    s.start(&step).unwrap();
    wait(&mut s, |s| s.live().len() > 300);
    s.stop();
    s.start(&step).unwrap();
    assert!(s.start(&step).is_err());
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert_eq!(s.finished().unwrap().len(), 1501);
    // Stopped and left alone.
    s.start(&step).unwrap();
    wait(&mut s, |s| s.live().len() > 300);
    s.stop();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.finished().is_none() && s.message().unwrap().contains("stopped before its end"));
}

#[test]
fn mistakes_are_explained_before_anything_moves() {
    let mut s = session(MOTOR, reality());
    let step = |from, to, wait, total| Experiment::Step { from, to, wait, total };
    s.set_limits(-6.0, 6.0).unwrap();
    for (e, says) in [
        (step(0.0, 7.0, 0.1, 1.0), "limits are -6 to 6"),
        (step(0.0, f64::NAN, 0.1, 1.0), "ordinary numbers"),
        (step(1.0, 1.0, 0.1, 1.0), "does not change"),
        (step(0.0, 1.0, 1.0, 1.0), "before the end"),
        (step(0.0, 1.0, 0.0, 0.01), "only 5 samples"),
        (step(0.0, 1.0, 0.0, -1.0), "length"),
        (Experiment::Prbs { bias: 5.0, size: 2.0, hold: 0.1, total: 1.0 }, "would get 7"),
        (Experiment::Prbs { bias: 0.0, size: 2.0, hold: 0.0, total: 1.0 }, "shorter than the test"),
        (Experiment::Chirp { bias: 0.0, size: 2.0, slow: 1.0, fast: 300.0, total: 1.0 }, "up to 125 Hz"),
        (Experiment::Loop { from: 0.0, to: 1.0, wait: 0.0, total: 1.0 }, "no controller"),
    ] {
        let error = s.start(&e).unwrap_err();
        assert!(error.contains(says), "{e:?}: {error}");
        assert_eq!(*s.phase(), Phase::Ready);
    }
    assert!(s.set_limits(-24.0, 24.0).unwrap_err().contains("-12 to 12 at most"));
    assert!(s.set_limits(1.0, 1.0).is_err() && s.set_safety(Some((2.0, 1.0))).is_err() && s.set_sample(0.0).is_err());
    let mut big = pi();
    big.sections = vec![Section { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }; 9];
    assert!(s.send_controller(&big).unwrap_err().contains("room for 8"));
    // A controller belongs to one sample time.
    s.send_controller(&pi()).unwrap();
    s.set_sample(0.005).unwrap();
    assert!(s.follow(1.0).unwrap_err().contains("this sample time"));
    s.poll(0.01);
    assert_eq!(s.info().unwrap().sample, 0.005);
    s.send_controller(&pi()).unwrap();
    s.poll(0.01);
    assert_eq!(s.info().unwrap().sample, 0.002);
}

#[test]
fn unstable_machines_wait_at_rest() {
    let m = plants::find("pendulum-up").unwrap();
    let r = Reality { sample: 0.005, u_min: -m.limit, u_max: m.limit, ..Default::default() };
    let mut s = connect(Box::new(VirtualBoard::new(&m.tf(&m.defaults()), Some((m, m.defaults())), r, 1.0).unwrap()));
    for _ in 0..600 {
        s.poll(1.0 / 60.0);
    }
    for _ in 0..2 {
        s.start(&Experiment::Step { from: 0.0, to: 0.1 * m.limit, wait: 0.1, total: 0.3 }).unwrap();
        wait(&mut s, |s| !s.live().is_empty());
        assert_eq!(s.live().y[0], 0.0);
        wait(&mut s, |s| *s.phase() == Phase::Ready);
    }
}

#[test]
fn a_fast_virtual_board_saves_time() {
    let slow = parse("50/(60s+1)").unwrap();
    let r = Reality { sample: 0.5, u_min: 0.0, u_max: 1.0, ..Default::default() };
    let mut s = connect(Box::new(VirtualBoard::new(&slow, None, r, 60.0).unwrap()));
    s.start(&Experiment::Step { from: 0.0, to: 1.0, wait: 10.0, total: 300.0 }).unwrap();
    let mut seconds = 0.0;
    while *s.phase() != Phase::Ready {
        s.poll(1.0 / 60.0);
        seconds += 1.0 / 60.0;
    }
    assert!((4.5..6.0).contains(&seconds), "{seconds}");
    let f = ident::fit(&s.finished().unwrap(), Model::First).unwrap();
    assert!((f.tf.den[0] / 60.0 - 1.0).abs() < 0.02, "{}", f.tf);
}

#[test]
fn slow_sample_times_do_not_look_like_silence() {
    let slow = parse("50/(600s+1)").unwrap();
    let r = Reality { sample: 3.0, u_min: 0.0, u_max: 1.0, ..Default::default() };
    let mut s = connect(Box::new(VirtualBoard::new(&slow, None, r, 1.0).unwrap()));
    assert_eq!(record(&mut s, Experiment::Step { from: 0.0, to: 1.0, wait: 0.0, total: 90.0 }).len(), 31);
}

/// A bad cable: bytes get lost or changed on the way, in both directions.
struct BadCable {
    board: VirtualBoard,
    rng: Rng,
    /// Chance per byte.
    chance: f64,
    cut: bool,
}

impl BadCable {
    fn spoil(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        for b in bytes {
            if self.rng.unit() >= self.chance {
                out.push(*b);
            } else if self.rng.unit() < 0.5 {
                out.push(b ^ (1 << (self.rng.next() % 7)));
            }
        }
        out
    }
}

impl Port for BadCable {
    fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
        let mut clean = vec![];
        self.board.read(&mut clean)?;
        if !self.cut {
            let bytes = self.spoil(&clean);
            into.extend(bytes);
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let bytes = self.spoil(bytes);
        if self.cut { Ok(()) } else { self.board.write(&bytes) }
    }

    fn elapse(&mut self, seconds: f64) {
        self.board.elapse(seconds);
    }
}

#[test]
fn a_bad_cable_costs_samples_but_never_changes_an_experiment() {
    let plant = parse(MOTOR).unwrap();
    let e = Experiment::Prbs { bias: 1.0, size: 3.0, hold: 0.06, total: 3.0 };
    let clean = {
        let mut s = session(MOTOR, reality());
        s.set_limits(-5.0, 5.0).unwrap();
        record(&mut s, e)
    };
    let mut lost = 0;
    for seed in 0..30 {
        let board = VirtualBoard::new(&plant, None, reality(), 1.0).unwrap();
        let mut s = connect(Box::new(BadCable { board, rng: Rng(seed), chance: 0.002, cut: false }));
        s.set_limits(-5.0, 5.0).unwrap();
        s.send_controller(&pi()).unwrap();
        s.start(&e).unwrap();
        wait(&mut s, |s| *s.phase() == Phase::Ready);
        let Some(r) = s.finished() else {
            // A damaged byte can turn into the stop sign. That ends the test, and the app says so.
            assert!(s.message().is_some());
            continue;
        };
        lost += usize::from(s.message().is_some_and(|m| m.contains("got lost on the way")));
        assert!(r.len() <= clean.len() && r.len() + 10 > clean.len(), "seed {seed}: {}", r.len());
        let wrong = (0..r.len()).filter(|i| r.u[*i] != clean.u[*i] || (r.y[*i] - clean.y[*i]).abs() > 0.05).count();
        assert!(wrong < 10, "seed {seed}: {wrong}");
    }
    assert!(lost > 20, "{lost}");
}

#[test]
fn a_dead_line_ends_with_a_sentence() {
    struct Dead(&'static [u8]);
    impl Port for Dead {
        fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
            into.extend_from_slice(self.0);
            Ok(())
        }
        fn write(&mut self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
    }
    for (bytes, says) in [
        (&b""[..], "does not answer"),
        (b"\xF3\x80\x9C\x00\n\x8F", "baud rate"),
        (b"Hello from my own sketch\r\n", "not the Polecat sketch"),
    ] {
        let mut s = Session::new(Box::new(Dead(bytes)));
        let mut seconds = 0.0;
        while *s.phase() == Phase::Connecting {
            s.poll(0.02);
            seconds += 0.02;
        }
        assert!((8.9..9.2).contains(&seconds), "{seconds}");
        let Phase::Failed(why) = s.phase() else { panic!() };
        assert!(why.contains(says), "{why}");
        assert!(s.start(&Experiment::Step { from: 0.0, to: 1.0, wait: 0.0, total: 1.0 }).is_err());
        s.stop();
    }
    assert!(open("no-such-port", 115_200).is_err());
}

/// A port that a test can cut and mend while a session owns it.
struct Shared(std::rc::Rc<std::cell::RefCell<BadCable>>);

impl Port for Shared {
    fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
        self.0.borrow_mut().read(into)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.borrow_mut().write(bytes)
    }
    fn elapse(&mut self, seconds: f64) {
        self.0.borrow_mut().elapse(seconds);
    }
}

#[test]
fn a_cut_line_stops_the_machine_and_a_restart_brings_the_settings_back() {
    let plant = parse(MOTOR).unwrap();
    let board = || VirtualBoard::new(&plant, None, reality(), 1.0).unwrap();
    let cable = std::rc::Rc::new(std::cell::RefCell::new(BadCable { board: board(), rng: Rng(1), chance: 0.0, cut: false }));
    let mut s = connect(Box::new(Shared(cable.clone())));
    s.set_limits(-4.0, 4.0).unwrap();
    s.set_safety(Some((-20.0, 20.0))).unwrap();
    s.send_controller(&pi()).unwrap();
    s.follow(5.0).unwrap();
    wait(&mut s, |s| s.live().len() > 500);

    // Cut: the board stops by itself, and the app notices.
    cable.borrow_mut().cut = true;
    wait(&mut s, |s| *s.phase() == Phase::Connecting);
    assert!(s.message().unwrap().contains("broke off"));
    let mut told = vec![];
    cable.borrow_mut().board.write(b".\n").unwrap();
    cable.borrow_mut().board.read(&mut told).unwrap();
    let told = String::from_utf8(told).unwrap();
    assert!(told.starts_with("end ") && told.contains(" silent "), "{told}");

    // Mended in time.
    cable.borrow_mut().cut = false;
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    s.follow(5.0).unwrap();
    wait(&mut s, |s| s.live().len() > 500);

    // A new board in the middle of the run, as after a dip of the supply.
    cable.borrow_mut().board = board();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.message().unwrap().contains("started again by itself"), "{:?}", s.message());
    s.poll(0.02);
    let since = s.log().iter().rposition(|l| l.starts_with("< hello")).unwrap();
    let after: Vec<&String> = s.log().iter().skip(since).collect();
    for word in ["limits -4 4", "safe -20 20", "new 0 2000", "pi 1.5 "] {
        assert!(after.iter().any(|l| l.contains(word)), "{word}: {after:?}");
    }
    s.follow(5.0).unwrap();
    wait(&mut s, |s| s.live().len() > 500);
    assert!(s.live().u.iter().all(|u| *u <= 4.0));
}

#[test]
fn a_frozen_app_stops_the_machine() {
    let mut s = session(MOTOR, reality());
    s.start(&Experiment::Step { from: 0.0, to: 5.0, wait: 0.1, total: 9.0 }).unwrap();
    wait(&mut s, |s| s.live().len() > 100);
    s.poll(4.0);
    assert_eq!(*s.phase(), Phase::Ready);
    assert!(s.message().unwrap().contains("heard nothing"), "{:?}", s.message());
    // One second after the last sign of life, which was at most a quarter of a second old.
    let last = *s.live().t.last().unwrap();
    assert!((0.99..1.5).contains(&last), "{last}");
}
