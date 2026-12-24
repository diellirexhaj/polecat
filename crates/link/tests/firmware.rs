//! The real sketch, compiled for this computer, with simulated time, a simulated serial link and the
//! machine of the simulator on its pins. The app side is the same [`Session`] as with a real board.
//! Without a C++ compiler these tests are skipped, and say so.

use polecat_core::controller::*;
use polecat_core::ident::{self, Model, Record};
use polecat_core::parse::parse;
use polecat_core::sim::{Reality, Rig, Rng, Scenario, simulate};
use polecat_link::{Experiment, Phase, Port, Session, VirtualBoard};
use std::cell::RefCell;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::sync::OnceLock;

const FIRST: &str = "EDIT FROM HERE";
const LAST: &str = "EDIT UP TO HERE";

/// The hardware of the test in place of the part that people edit.
const RIG: &str = r#"
#define MACHINE_NAME "Test rig 1"
const uint32_t SERIAL_BAUD = 115200;
const float U_MIN = -12.0f;
const float U_MAX = 12.0f;
void beginHardware() {}
float readSensor() { return (float)sense(); }
void writeActuator(float u) { move(u); }
"#;

fn sketch() -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware/polecat_board/polecat_board.ino");
    std::fs::read_to_string(file).unwrap()
}

fn compiler() -> Option<cc::Tool> {
    let host = if cfg!(windows) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") { "aarch64-apple-darwin" } else { "x86_64-apple-darwin" }
    } else {
        "x86_64-unknown-linux-gnu"
    };
    cc::Build::new().cpp(true).host(host).target(host).opt_level(1).cargo_metadata(false).try_get_compiler().ok()
}

/// Compiles `main` from `tests/board` around a sketch. Warnings count as errors.
fn build(tool: &cc::Tool, dir: &Path, main: &str, sketch: &str, defines: &[&str]) -> PathBuf {
    let stub = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/board");
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("sketch.cpp"), sketch).unwrap();
    std::fs::copy(stub.join(main), dir.join(main)).unwrap();
    let exe = dir.join("board.exe");
    let mut c = tool.to_command();
    c.current_dir(dir);
    if tool.is_like_msvc() {
        c.args(["/nologo", "/EHsc", "/W3", "/WX", "/D_CRT_SECURE_NO_WARNINGS", main, "/Fe:board.exe"]).arg(format!("/I{}", stub.display()));
        c.args(defines.iter().map(|d| format!("/D{d}")));
    } else {
        c.args(["-std=c++11", "-Wall", "-Werror", "-Wno-unused-function", main, "-o", "board.exe", "-lm"]).arg(format!("-I{}", stub.display()));
        c.args(defines.iter().map(|d| format!("-D{d}")));
    }
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    exe
}

/// Inside of the target folder, so that nothing is left behind elsewhere.
fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("board").join(name)
}

/// The sketch as for an Uno, compiled once for all tests.
fn uno() -> Option<&'static Path> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    let built = BUILT.get_or_init(|| {
        let tool = compiler()?;
        let text = sketch();
        let (head, rest) = text.split_once(FIRST).unwrap();
        let (_, tail) = rest.split_once(LAST).unwrap();
        // Both marks stand inside of comments.
        let text = format!("{head}*/{RIG}/*{tail}");
        Some(build(&tool, &folder("uno"), "board.cpp", &text, &["__AVR__"]))
    });
    if built.is_none() {
        eprintln!("skipped: no C++ compiler");
    }
    built.as_deref()
}

/// What the sensor of the chip looks at.
enum World {
    Machine(Box<Rig>),
    Numbers(Vec<f64>),
}

struct Chip {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    world: World,
    /// Last command, and all commands with the sample they came in.
    u: Option<f64>,
    moves: Vec<(usize, f64)>,
    samples: usize,
    out: Vec<u8>,
    rest: f64,
}

impl Chip {
    fn new(exe: &Path, world: World, clock: f64, sense: f64) -> Chip {
        let mut child = Command::new(exe)
            .args([clock.to_string(), sense.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        Chip { child, to, from, world, u: None, moves: vec![], samples: 0, out: vec![], rest: 0.0 }
    }

    fn sense(&mut self) -> f64 {
        self.samples += 1;
        match &mut self.world {
            World::Machine(rig) => {
                // The time since the last sample, with the command from then.
                if self.samples > 1 {
                    rig.run(self.u.unwrap_or(0.0), 0.0);
                }
                rig.measure()
            }
            World::Numbers(list) => list[self.samples % list.len()],
        }
    }

    fn get<const N: usize>(&mut self) -> [u8; N] {
        let mut b = [0; N];
        self.from.read_exact(&mut b).unwrap();
        b
    }
}

impl Port for Chip {
    fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
        into.append(&mut self.out);
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.to.write_all(b"W").unwrap();
        self.to.write_all(&(bytes.len() as u16).to_le_bytes()).unwrap();
        self.to.write_all(bytes).unwrap();
        Ok(())
    }

    fn elapse(&mut self, seconds: f64) {
        let us = seconds * 1e6 + self.rest;
        self.rest = us.fract();
        self.to.write_all(b"T").unwrap();
        self.to.write_all(&(us as u32).to_le_bytes()).unwrap();
        self.to.flush().unwrap();
        loop {
            match self.get::<1>()[0] {
                b'S' => {
                    let y = self.sense();
                    self.to.write_all(&y.to_le_bytes()).unwrap();
                    self.to.flush().unwrap();
                }
                b'U' => {
                    let u = f32::from_le_bytes(self.get()) as f64;
                    self.u = Some(u);
                    self.moves.push((self.samples, u));
                }
                b'D' => {
                    let n = u32::from_le_bytes(self.get()) as usize;
                    let mut b = vec![0; n];
                    self.from.read_exact(&mut b).unwrap();
                    self.out.extend(b);
                    return;
                }
                other => panic!("{other}"),
            }
        }
    }
}

impl Drop for Chip {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The test keeps one hand on the chip while the session owns the port.
#[derive(Clone)]
struct Shared {
    chip: Rc<RefCell<Chip>>,
    /// Chance that a byte is damaged or lost.
    chance: f64,
    rng: Rc<RefCell<Rng>>,
}

impl Shared {
    fn spoil(&self, bytes: &[u8]) -> Vec<u8> {
        let mut rng = self.rng.borrow_mut();
        let mut out = vec![];
        for b in bytes {
            if rng.unit() >= self.chance {
                out.push(*b);
            } else if rng.unit() < 0.5 {
                out.push(b ^ (1 << (rng.next() % 7)));
            }
        }
        out
    }
}

impl Port for Shared {
    fn read(&mut self, into: &mut Vec<u8>) -> Result<(), String> {
        let mut clean = vec![];
        self.chip.borrow_mut().read(&mut clean)?;
        into.extend(self.spoil(&clean));
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let bytes = self.spoil(bytes);
        self.chip.borrow_mut().write(&bytes)
    }

    fn elapse(&mut self, seconds: f64) {
        self.chip.borrow_mut().elapse(seconds);
    }
}

const PLANT: &str = "4 exp(-0.01s)/(0.02s^2 + 0.25s + 1)";

fn reality(sample: f64) -> Reality {
    Reality { sample, u_min: -12.0, u_max: 12.0, ..Default::default() }
}

fn machine(plant: &str, sample: f64) -> World {
    World::Machine(Box::new(Rig::new(&parse(plant).unwrap(), None, &reality(sample)).unwrap()))
}

fn board(world: World, clock: f64, sense: f64) -> Option<Shared> {
    let chip = Chip::new(uno()?, world, clock, sense);
    Some(Shared { chip: Rc::new(RefCell::new(chip)), chance: 0.0, rng: Rc::new(RefCell::new(Rng(1))) })
}

fn connect(port: impl Port + 'static) -> Session {
    let mut s = Session::new(Box::new(port));
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    s
}

fn wait(s: &mut Session, done: impl Fn(&Session) -> bool) {
    for _ in 0..5000 {
        if done(s) {
            return;
        }
        s.poll(1.0 / 60.0);
    }
    panic!("nothing happened: {:?} {:?} {:?}", s.phase(), s.message(), s.log().iter().rev().take(10).collect::<Vec<_>>());
}

fn record(s: &mut Session, e: Experiment) -> Record {
    s.start(&e).unwrap();
    wait(s, |s| *s.phase() == Phase::Ready);
    s.finished().unwrap_or_else(|| panic!("{e:?}: {:?}", s.message()))
}

fn controller() -> Controller {
    Controller {
        gain: 0.9,
        pid: Pid { kp: 0.8, ki: 2.5, kd: 0.03, tf: 0.02, b: 0.7, c: 0.2 },
        blocks: vec![
            Block { on: true, kind: Kind::Notch { w: 60.0, depth_db: 20.0, width: 0.4 } },
            Block { on: true, kind: Kind::Lowpass { w: 200.0, order: 2 } },
        ],
        feedforward: Feedforward { reference: 0.05, velocity: 0.01, acceleration: 0.0002 },
        reference_filter: 0.03,
        ..Default::default()
    }
}

#[test]
fn says_who_it_is_and_starts_with_the_actuator_off() {
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    let s = connect(b.clone());
    let i = s.info().unwrap();
    assert_eq!((i.name.as_str(), i.sample, i.u_min, i.u_max, i.sections), ("Test rig 1", 0.005, -12.0, 12.0, 4));
    let chip = b.chip.borrow();
    assert_eq!(chip.moves[0], (0, 0.0), "off before the first measurement");
    assert!(chip.moves.iter().all(|m| m.1 == 0.0));
}

#[test]
fn closed_loop_calculates_like_the_app() {
    let recipes = [
        controller().digital(0.005, reality(0.005).limits()).unwrap(),
        // Narrower limits than the board, so that all kinds of windup protection have work to do.
        controller().digital(0.005, Limits { min: -1.0, max: 1.6, anti_windup: AntiWindup::Hold }).unwrap(),
        controller().digital(0.005, Limits { min: -1.0, max: 1.6, anti_windup: AntiWindup::BackCalculation }).unwrap(),
        controller().digital(0.005, Limits::NONE).unwrap(),
    ];
    for (i, recipe) in recipes.iter().enumerate() {
        let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
        let mut s = connect(b);
        s.send_controller(recipe).unwrap();
        let r = record(&mut s, Experiment::Loop { from: 0.0, to: 5.0, wait: 0.5, total: 3.0 });
        assert_eq!((r.len(), r.r[99], r.r[100], s.message()), (601, 0.0, 5.0, None));
        let mut d = Digital::new(recipe.clone());
        d.recipe.u_min = d.recipe.u_min.max(-12.0);
        d.recipe.u_max = d.recipe.u_max.min(12.0);
        d.reset(r.y[0]);
        for k in 0..r.len() {
            let want = d.step(r.r[k], r.y[k]);
            assert!((r.u[k] - want).abs() < 2e-4 * (1.0 + want.abs()), "controller {i}, sample {k}: {} against {want}", r.u[k]);
        }
        assert!((r.y[600] - 5.0).abs() < 0.3 || i > 0, "{}", r.y[600]);
    }
}

#[test]
fn a_controller_that_blows_up_switches_off() {
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    let mut s = connect(b.clone());
    let wild = Section { b0: 1.0, b1: 0.0, b2: 0.0, a1: -1e20, a2: 0.0 };
    let recipe = controller().digital(0.005, reality(0.005).limits()).unwrap();
    s.send_controller(&Recipe { sections: vec![wild], ..recipe }).unwrap();
    s.start(&Experiment::Loop { from: 0.0, to: 1.0, wait: 0.0, total: 1.0 }).unwrap();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.message().unwrap().contains("calculated no usable number"), "{:?}", s.message());
    let chip = b.chip.borrow();
    assert!(chip.u == Some(0.0) && chip.moves.iter().all(|m| m.1.abs() <= 12.0));
}

#[test]
fn closed_loop_equals_the_simulation() {
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    let plant = parse(PLANT).unwrap();
    let scenario = Scenario { size: 5.0, duration: 3.0, ..Default::default() };
    let want = simulate(&plant, None, &controller(), &reality(0.005), &scenario).unwrap();
    let mut s = connect(b);
    s.send_controller(&controller().digital(0.005, reality(0.005).limits()).unwrap()).unwrap();
    let r = record(&mut s, Experiment::Loop { from: 0.0, to: 5.0, wait: 0.0, total: 3.0 });
    assert_eq!(r.len(), want.len());
    for i in 0..r.len() {
        assert!((r.y[i] - want.y[i]).abs() < 1e-3 && (r.u[i] - want.u[i]).abs() < 1e-3, "{i}: {} {}, {} {}", r.y[i], want.y[i], r.u[i], want.u[i]);
    }
}

#[test]
fn every_test_runs_like_on_the_virtual_board() {
    for e in [
        Experiment::Step { from: 1.0, to: 4.0, wait: 0.5, total: 2.0 },
        Experiment::Prbs { bias: 1.0, size: 3.0, hold: 0.08, total: 4.0 },
        Experiment::Chirp { bias: 0.5, size: 2.0, slow: 0.5, fast: 20.0, total: 4.0 },
        Experiment::Relay { bias: 0.0, size: 3.0, band: 0.1, total: 4.0 },
    ] {
        let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
        let real = record(&mut connect(b), e);
        let board = VirtualBoard::new(&parse(PLANT).unwrap(), None, reality(0.005), 1.0).unwrap();
        let same = record(&mut connect(board), e);
        assert_eq!((real.len(), real.dt), (same.len(), same.dt));
        for i in 0..real.len() {
            // The sweep adds up its frequency as float on the chip.
            let near = |a: f64, b: f64| (a - b).abs() < if matches!(e, Experiment::Chirp { .. }) { 0.02 } else { 1e-4 };
            assert!(near(real.u[i], same.u[i]) && near(real.y[i], same.y[i]), "{e:?} {i}: {} {}, {} {}", real.u[i], same.u[i], real.y[i], same.y[i]);
        }
    }
}

#[test]
fn a_slow_link_thins_out_but_the_record_stays_true() {
    let plant = "4/(0.002s^2 + 0.06s + 1)";
    let Some(b) = board(machine(plant, 0.001), 0.0, 100.0) else { return };
    let mut s = connect(b);
    s.set_sample(0.001).unwrap();
    s.start(&Experiment::Prbs { bias: 1.0, size: 3.0, hold: 0.03, total: 3.0 }).unwrap();
    assert!(s.message().unwrap().contains("so 1 of 4 is recorded, one every 4 ms"), "{:?}", s.message());
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    let r = s.finished().unwrap();
    assert!(!s.message().unwrap().contains("lost") && !s.message().unwrap().contains("The board was too slow"), "{:?}", s.message());
    assert_eq!((r.dt, r.len()), (0.004, 751));
    // 30 ms are not a multiple of 4 ms.
    let changes: Vec<usize> = (2..r.len()).filter(|i| r.u[*i] != r.u[*i - 1]).collect();
    assert!(changes.len() > 30 && changes.iter().all(|i| (i - 1) % 8 == 0));
    let f = ident::fit(&r, Model::Second).unwrap();
    let w = 1.0 / 0.002f64.sqrt();
    for (v, want) in f.values.iter().zip([4.0, w, 0.03 * w]) {
        assert!((v.value / want - 1.0).abs() < 0.02, "{:?}", f.values);
    }
}

#[test]
fn stops_when_the_app_falls_silent() {
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    let mut s = connect(b.clone());
    s.send_controller(&controller().digital(0.005, reality(0.005).limits()).unwrap()).unwrap();
    s.follow(5.0).unwrap();
    wait(&mut s, |s| s.live().len() > 400);
    let start = b.chip.borrow().samples;
    // Time passes on the board, but the app does nothing.
    let mut quiet = b.clone();
    quiet.elapse(0.7);
    assert_ne!(b.chip.borrow().u, Some(0.0), "still running");
    quiet.elapse(0.6);
    let chip = b.chip.borrow();
    assert_eq!(chip.u, Some(0.0));
    let off = chip.moves.iter().rfind(|m| m.1 != 0.0).unwrap().0 - start;
    assert!((140..=202).contains(&off), "off after {off} samples of 5 ms");
    assert!(String::from_utf8_lossy(&chip.out).contains(" silent "));
    drop(chip);
    s.poll(0.0);
    assert_eq!(*s.phase(), Phase::Ready);
    assert!(s.message().unwrap().contains("heard nothing"), "{:?}", s.message());
}

/// Lines of the board that are not data, without checksum.
fn answers(b: &mut Shared, bytes: &[u8]) -> Vec<String> {
    b.write(bytes).unwrap();
    b.elapse(0.05);
    let mut out = vec![];
    b.read(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let words = |l: &str| l.split('*').next().unwrap().to_string();
    text.lines().filter(|l| !l.starts_with(|c: char| c.is_ascii_digit())).map(words).collect()
}

#[test]
fn damaged_lines_are_refused_and_stop_always_works() {
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    // Listen to a session to get lines that are right.
    let mut s = connect(b.clone());
    s.set_limits(-6.0, 6.0).unwrap();
    s.set_safety(Some((-50.0, 50.0))).unwrap();
    s.start(&Experiment::Step { from: 0.0, to: 5.0, wait: 0.1, total: 30.0 }).unwrap();
    wait(&mut s, |s| s.live().len() > 10);
    let sent: Vec<String> = s.log().iter().filter_map(|l| l.strip_prefix("> ")).map(String::from).collect();
    s.stop();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    let mut b = b.clone();
    // Whatever is still on the way.
    answers(&mut b, b"");
    let start = sent.iter().find(|l| l.contains(" step ")).unwrap();
    let hello = sent.iter().find(|l| l.contains("hello")).unwrap();
    for line in sent.iter().filter(|l| !l.contains("hello")) {
        for i in 0..line.len() {
            let mut bytes = line.clone().into_bytes();
            bytes[i] ^= 1 << (i % 3);
            if bytes[i] == b'!' {
                continue;
            }
            bytes.push(b'\n');
            assert_eq!(answers(&mut b, &bytes), ["bad"], "{line} {i}");
            let short = format!("{}{}\n", &line[..i], &line[i + 1..]);
            assert_eq!(answers(&mut b, short.as_bytes()), ["bad"], "{short}");
        }
    }
    assert_eq!(b.chip.borrow().u, Some(0.0));
    assert!(answers(&mut b, b"y\n")[0].starts_with("y "));
    // Too long, empty, nonsense, and a question typed by hand.
    assert_eq!(answers(&mut b, format!("{}\n", "7".repeat(300)).as_bytes()), ["bad"]);
    assert!(answers(&mut b, b"\n\r\n").is_empty());
    assert_eq!(answers(&mut b, b"?\n"), ["hello 1 5000 -12 12 4 1000 115200 Test rig 1"]);

    // The right line works, twice the same runs it once, and `!` ends it in the middle of another line.
    let id = start.split(' ').next().unwrap();
    // After hello the board forgets the last order, so the same number is new again.
    answers(&mut b, format!("{hello}\n").as_bytes());
    assert_eq!(answers(&mut b, format!("{start}\n").as_bytes()), [format!("ok {id}")]);
    b.elapse(0.3);
    assert_eq!(b.chip.borrow().u, Some(5.0));
    let before = b.chip.borrow().moves.len();
    assert_eq!(answers(&mut b, format!("{start}\n").as_bytes()), [format!("ok {id}")]);
    assert!(b.chip.borrow().moves[before..].iter().all(|m| m.1 == 5.0), "it did not start again");
    let end = answers(&mut b, b"12 limits -1!");
    assert!(end[0].starts_with(&format!("end {id} stopped ")), "{end:?}");
    assert_eq!(b.chip.borrow().u, Some(0.0));
}

#[test]
fn orders_need_a_hello_first() {
    let Some(mut b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    // The line end comes first, in case the last line before the start was cut.
    assert_eq!(answers(&mut b, b""), ["", "boot"]);
    // The checksum of the examples in PROTOCOL.md, calculated independently of this crate.
    let sum = |body: &str| {
        let mut crc = 0xFFFFu32;
        for byte in body.bytes() {
            crc ^= (byte as u32) << 8;
            for _ in 0..8 {
                crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 } & 0xFFFF;
            }
        }
        format!("{body}*{crc:04X}\n")
    };
    assert_eq!(answers(&mut b, sum("1 step 1 100 0 5 10").as_bytes()), ["no 1 hello"]);
    answers(&mut b, sum("0 hello").as_bytes());
    for (body, says) in [
        ("1 step 1 100 0 5", "no 1 what"),
        ("1 step 1 100 0 five 10", "no 1 what"),
        ("1 step 1 100 0 5 10 7 8 9", "no 1 what"),
        ("1 step 0 100 0 5 10", "no 1 what"),
        ("1 loop 1 100 0 5 10", "no 1 controller"),
        ("1 limits -13 12", "no 1 range"),
        ("1 limits 3 2", "no 1 range"),
        ("1 limits -12.0001 12", "ok 1"),
        ("2 rate 100", "no 2 fast"),
        ("2 new 5 5000", "no 2 sections"),
        ("2 new 1 4000", "no 2 fast"),
        ("2 new 1 5000", "ok 2"),
        ("3 sec 1 1 0 0 0 0", "no 3 sections"),
        ("3 jump", "no 3 what"),
        ("3 safe", "ok 3"),
        ("4 prbs 1 100 0 5 0", "no 4 what"),
        ("4 prbs 1 100 0 5 10", "ok 4"),
        ("5 safe", "no 5 busy"),
        ("5 ref 3", "no 5 busy"),
    ] {
        assert_eq!(answers(&mut b, sum(body).as_bytes()), [says], "{body}");
    }
    let protocol = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware/PROTOCOL.md")).unwrap();
    let mut examples = 0;
    for line in protocol.lines().filter(|l| l.starts_with("> ") || l.starts_with("< ")) {
        let Some((body, given)) = line[2..].split_once('*') else { continue };
        let want = sum(body);
        let want = want.trim_end().split_once('*').unwrap().1;
        assert!(given == want || given == &want[2..], "{line} should end in {want}");
        examples += 1;
    }
    assert!(examples > 5);
}

#[test]
fn a_bad_cable_never_changes_an_experiment() {
    let e = Experiment::Prbs { bias: 1.0, size: 3.0, hold: 0.08, total: 3.0 };
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    let clean = record(&mut connect(b), e);
    let mut good = 0;
    for seed in 0..12 {
        let mut b = board(machine(PLANT, 0.005), 0.0, 0.0).unwrap();
        b.chance = 0.002;
        b.rng = Rc::new(RefCell::new(Rng(seed)));
        let mut s = connect(b);
        s.set_limits(-5.0, 5.0).unwrap();
        s.send_controller(&controller().digital(0.005, reality(0.005).limits()).unwrap()).unwrap();
        s.start(&e).unwrap();
        wait(&mut s, |s| *s.phase() == Phase::Ready);
        let Some(r) = s.finished() else {
            assert!(s.message().is_some());
            continue;
        };
        good += 1;
        let wrong = (0..r.len()).filter(|i| r.u[*i] != clean.u[*i] || (r.y[*i] - clean.y[*i]).abs() > 0.1).count();
        assert!(r.len() + 10 > clean.len() && wrong < 10, "seed {seed}: {wrong}");
    }
    assert!(good > 6, "{good}");
}

#[test]
fn numbers_of_all_sizes_arrive() {
    let mut list = vec![0.0, 1.0, -1.0, 0.1, 999999.4, 999999.6, 99999.95, 0.00999999, 1e7, 9999999.0, 12345678.0, 100.0, -0.001, 1e-31, 1e29];
    let mut rng = Rng(9);
    while list.len() < 400 {
        list.push((1.0 + 9.0 * rng.unit()) * 10f64.powi((rng.unit() * 40.0) as i32 - 20) * rng.both().signum());
    }
    let Some(b) = board(World::Numbers(list.clone()), 0.0, 0.0) else { return };
    let mut s = connect(b);
    let r = record(&mut s, Experiment::Step { from: 0.0, to: 1.0, wait: 0.1, total: 4.0 });
    assert!(s.message().is_none(), "{:?}", s.message());
    // Six digits, and nothing below 1e-30. Where in the list the test began does not matter.
    let same = |want: f64, y: f64| if want.abs() < 1e-30 { y == 0.0 } else { (y - want).abs() <= 5.1e-6 * want.abs() };
    let fits = |first: usize| r.y.iter().enumerate().filter(|(i, y)| same(list[(first + i) % list.len()], **y)).count();
    let best = (0..list.len()).map(fits).max().unwrap();
    assert_eq!(best, r.y.len());
}

#[test]
fn a_broken_sensor_and_the_safe_range_switch_off() {
    let mut list = vec![1.0; 2000];
    list[1500] = f64::NAN;
    list[700] = 3.5;
    let Some(b) = board(World::Numbers(list), 0.0, 0.0) else { return };
    let mut s = connect(b.clone());
    s.set_safety(Some((0.0, 3.0))).unwrap();
    for (says, at) in [("left the safe range at 3.5", 700), ("no usable number", 1500)] {
        s.start(&Experiment::Step { from: 0.0, to: 1.0, wait: 0.1, total: 30.0 }).unwrap();
        wait(&mut s, |s| *s.phase() == Phase::Ready);
        assert!(s.message().unwrap().contains(says), "{:?}", s.message());
        assert!(s.finished().is_none());
        let moves = b.chip.borrow().moves.clone();
        // In the very sample that was wrong.
        assert_eq!(moves.iter().rfind(|m| m.1 != 0.0).unwrap().0, at - 1);
        assert!(moves.contains(&(at, 0.0)));
    }
}

#[test]
fn the_clock_may_start_over_in_the_middle() {
    let e = Experiment::Step { from: 1.0, to: 4.0, wait: 0.5, total: 2.0 };
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 0.0) else { return };
    let want = record(&mut connect(b), e);
    // micros() is back at zero about a second later.
    let b = board(machine(PLANT, 0.005), 4_294_967_296.0 - 1_000_000.0, 0.0).unwrap();
    let mut s = connect(b.clone());
    let got = record(&mut s, e);
    assert_eq!((got, s.message()), (want, None));
}

#[test]
fn a_sensor_that_is_too_slow_is_reported() {
    // 7 ms for a sample of 5 ms.
    let Some(b) = board(machine(PLANT, 0.005), 0.0, 7000.0) else { return };
    let mut s = connect(b);
    s.start(&Experiment::Step { from: 0.0, to: 4.0, wait: 1.0, total: 2.0 }).unwrap();
    wait(&mut s, |s| *s.phase() == Phase::Ready);
    assert!(s.message().unwrap().contains("The board was too slow for"), "{:?}", s.message());
    let r = s.finished().unwrap();
    assert_eq!(r.dt, 0.005);
    // The step still comes at its time, only seen a little later: such a board has no time to send all rows.
    assert!(s.message().unwrap().contains("got lost"));
    let step = r.u.iter().position(|u| *u == 4.0).unwrap();
    assert!((200..=210).contains(&step), "{step}");
}

#[test]
fn the_delivered_sketch_moves_the_right_pins_on_all_boards() {
    let Some(tool) = compiler() else { return eprintln!("skipped: no C++ compiler") };
    let text = sketch();
    let boards = [&["__AVR__"][..], &["__AVR__", "__AVR_ATmega2560__"], &["ARDUINO_ARCH_ESP32"], &["ARDUINO_ARCH_RP2040"], &["CORE_TEENSY"]];
    for (i, defines) in boards.iter().enumerate() {
        for kind in 1..=3 {
            let (sensor, driver) = (kind, (kind + i) % 3 + 1);
            let changed = text
                .replace("#define SENSOR_KIND 1", &format!("#define SENSOR_KIND {sensor}"))
                .replace("#define DRIVER_KIND 1", &format!("#define DRIVER_KIND {driver}"));
            assert!(sensor + driver == 2 || changed != text);
            let exe = build(&tool, &folder(&format!("pins{i}{kind}")), "pins.cpp", &changed, defines);
            let o = Command::new(exe).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&o.stdout), "good", "{defines:?}, sensor {sensor}, driver {driver}");
        }
    }
}
