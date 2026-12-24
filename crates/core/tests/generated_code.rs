//! Compiles what the code export writes and checks that it calculates the same as the simulator.
//! Languages whose compiler is not installed are skipped, and the test says so.

use polecat_core::codegen::{Language, Subject, generate};
use polecat_core::controller::*;
use polecat_core::parse::parse;
use polecat_core::sim::Rng;
use std::path::Path;
use std::process::Command;

fn controllers() -> Vec<(Controller, Limits)> {
    let pid = |b, c| Pid { kp: 2.0, ki: 7.0, kd: 0.08, tf: 0.006, b, c };
    let limits = |a| Limits { min: -3.0, max: 2.5, anti_windup: a };
    let block = |kind| Block { on: true, kind };
    vec![
        (Controller::from_pid(Pid::new(1.3, 0.0, 0.0, 0.0)), Limits::NONE),
        (Controller::from_pid(pid(1.0, 0.0)), limits(AntiWindup::Hold)),
        (Controller { gain: -1.5, ..Controller::from_pid(pid(0.6, 1.0)) }, limits(AntiWindup::Hold)),
        (Controller::from_pid(pid(0.3, 0.2)), limits(AntiWindup::BackCalculation)),
        // Nothing to lead back here.
        (Controller::from_pid(Pid::new(9.0, 0.0, 0.0, 0.0)), limits(AntiWindup::BackCalculation)),
        (Controller::from_pid(Pid::new(9.0, 0.0, 0.2, 0.0)), limits(AntiWindup::BackCalculation)),
        (
            Controller {
                gain: 0.8,
                pid: pid(0.7, 0.0),
                blocks: vec![
                    block(Kind::Notch { w: 90.0, depth_db: 22.0, width: 0.4 }),
                    block(Kind::Lead { w: 40.0, deg: 30.0 }),
                    block(Kind::Lowpass { w: 300.0, order: 1 }),
                ],
                feedforward: Feedforward { reference: 0.2, velocity: 0.03, acceleration: 0.0004 },
                reference_filter: 0.02,
                ..Default::default()
            },
            limits(AntiWindup::Hold),
        ),
        (
            Controller {
                pid_on: false,
                blocks: vec![block(Kind::Custom { num: vec![30.0, 400.0, 900.0], den: vec![1.0, 80.0, 2500.0, 0.0], label: "LQG */\n#error \\".into() })],
                ..Default::default()
            },
            limits(AntiWindup::Off),
        ),
    ]
}

const N: usize = 1500;

fn signals() -> Vec<(f64, f64)> {
    let mut rng = Rng(5);
    let mut y = 0.4;
    (0..N)
        .map(|i| {
            y += 0.05 * rng.normal() - 0.01 * y;
            // Now and then the sensor is broken. That must do no harm, and be forgotten afterwards.
            let seen = match i {
                300 | 301 => f64::NAN,
                700 => f64::INFINITY,
                _ => y,
            };
            (if (i / 200) % 2 == 0 { 1.0 } else { -0.5 }, seen)
        })
        .collect()
}

fn expected(r: &Recipe) -> Vec<f64> {
    let mut d = Digital::new(r.clone());
    d.reset(0.4);
    signals().iter().map(|(r, y)| d.step(*r, *y)).collect()
}

fn compare(what: &str, i: usize, stdout: &[u8], want: &[f64], tolerance: f64) {
    let got: Vec<f64> = String::from_utf8_lossy(stdout).split_whitespace().map(|s| s.parse().unwrap()).collect();
    assert_eq!(got.len(), N, "{what} {i}");
    for (k, (a, b)) in got.iter().zip(want).enumerate() {
        assert!((a - b).abs() <= tolerance * (1.0 + b.abs()), "{what}, controller {i}, sample {k}: {a} against {b}");
    }
}

fn run(c: &mut Command, what: &str) -> Vec<u8> {
    let o = c.output().unwrap_or_else(|e| panic!("{what}: {e}"));
    assert!(o.status.success(), "{what}:\n{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    o.stdout
}

fn c_compiler() -> Option<cc::Tool> {
    let host = if cfg!(windows) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") { "aarch64-apple-darwin" } else { "x86_64-apple-darwin" }
    } else {
        "x86_64-unknown-linux-gnu"
    };
    cc::Build::new().host(host).target(host).opt_level(1).cargo_metadata(false).try_get_compiler().ok()
}

fn compile_c(tool: &cc::Tool, dir: &Path, source: &str, exe: &str, include: Option<&Path>) {
    let mut c = tool.to_command();
    c.current_dir(dir);
    if tool.is_like_msvc() {
        c.args(["/W3", "/WX", "/wd4505", source, &format!("/Fe:{exe}")]);
        if let Some(i) = include {
            c.arg(format!("/I{}", i.display()));
        }
    } else {
        c.args(["-Wall", "-Wno-unused-function", "-Werror", source, "-o", exe, "-lm"]);
        if let Some(i) = include {
            c.arg(format!("-I{}", i.display()));
        }
    }
    run(&mut c, source);
}

fn each(mut f: impl FnMut(usize, &Subject, &[f64])) {
    let plant = parse("5 exp(-0.01s)/(s(0.1s+1))").unwrap();
    for (i, (controller, limits)) in controllers().iter().enumerate() {
        let recipe = controller.digital(0.002, *limits).unwrap();
        let want = expected(&recipe);
        f(i, &Subject { name: "test */ *) \"\"\" C:\\unit\n#error \\ rig", plant: &plant, controller, recipe: &recipe, note: "" }, &want);
    }
}

fn input_file(dir: &Path) {
    let text: String = signals().iter().map(|(r, y)| format!("{r:?} {y:?}\n")).collect();
    std::fs::write(dir.join("input.txt"), text).unwrap();
}

#[test]
fn c_code_calculates_the_same() {
    let Some(tool) = c_compiler() else { return eprintln!("skipped: no C compiler") };
    let dir = tempfile::tempdir().unwrap();
    input_file(dir.path());
    each(|i, s, want| {
        std::fs::write(dir.path().join(format!("c{i}.h")), generate(s, Language::C)).unwrap();
        // Once with double, where it has to be exact, and once with float like on the chip.
        for (real, tolerance) in [("double", 1e-12), ("float", 2e-3)] {
            let main = format!(
                "#define _CRT_SECURE_NO_WARNINGS\n#include <stdio.h>\n#define CTL_REAL {real}\n#include \"c{i}.h\"\nint main(void) {{\n  ctl_t c; double r, y; FILE *f = fopen(\"input.txt\", \"r\");\n  ctl_reset(&c, (ctl_real)0.4);\n  while (fscanf(f, \"%lf %lf\", &r, &y) == 2) printf(\"%.17g\\n\", (double)ctl_step(&c, (ctl_real)r, (ctl_real)y));\n  return 0;\n}}\n"
            );
            let name = format!("c{i}_{real}");
            std::fs::write(dir.path().join(format!("{name}.c")), main).unwrap();
            // A float compiler rightly warns about the long constants, so only the exact one is strict.
            if real == "double" {
                compile_c(&tool, dir.path(), &format!("{name}.c"), &format!("{name}.exe"), None);
            } else {
                let mut c = tool.to_command();
                c.current_dir(dir.path());
                if tool.is_like_msvc() {
                    c.args(["/w", &format!("{name}.c"), &format!("/Fe:{name}.exe")]);
                } else {
                    c.args(["-w", &format!("{name}.c"), "-o", &format!("{name}.exe"), "-lm"]);
                }
                run(&mut c, &name);
            }
            let out = run(Command::new(dir.path().join(format!("{name}.exe"))).current_dir(dir.path()), &name);
            compare(&format!("C {real}"), i, &out, want, tolerance);
        }
    });
}

#[test]
fn arduino_sketch_compiles() {
    let Some(tool) = c_compiler() else { return eprintln!("skipped: no C compiler") };
    let dir = tempfile::tempdir().unwrap();
    let stub = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stub");
    each(|i, s, _| {
        let name = format!("sketch{i}.cpp");
        std::fs::write(dir.path().join(&name), format!("#include <Arduino.h>\n{}", generate(s, Language::Arduino))).unwrap();
        let mut c = tool.to_command();
        c.current_dir(dir.path());
        if tool.is_like_msvc() {
            c.args(["/c", "/w", "/TP", &name]).arg(format!("/I{}", stub.display()));
        } else {
            c.args(["-c", "-w", "-x", "c++", &name]).arg(format!("-I{}", stub.display()));
        }
        run(&mut c, &name);
    });
}

/// Runs the exported sketch against a clock and a serial line that belong to the test.
#[test]
fn the_exported_sketch_keeps_its_pace() {
    let Some(tool) = c_compiler() else { return eprintln!("skipped: no C compiler") };
    let dir = tempfile::tempdir().unwrap();
    let stub = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stub");
    let plant = parse("1/(s+1)").unwrap();
    let controller = Controller::from_pid(Pid::new(1.0, 0.0, 0.0, 0.0));
    let recipe = controller.digital(0.01, Limits { min: -10.0, max: 10.0, anti_windup: AntiWindup::Hold }).unwrap();
    let code = generate(&Subject { name: "pace", plant: &plant, controller: &controller, recipe: &recipe, note: "" }, Language::Arduino);
    let main = r#"
static unsigned long now_; static const char *typed = ""; static int writes;
unsigned long micros() { return now_; }
int analogRead(int) { return 0; }
void analogWrite(int, int) { writes++; }
void digitalWrite(int, int) {}
void pinMode(int, int) {}
void SerialPort::begin(long) {}
int SerialPort::available() { return (int)strlen(typed); }
int SerialPort::read() { return *typed ? *typed++ : -1; }
SerialPort Serial;
static void check(bool good, const char *what) { if (!good) { printf("%s", what); exit(1); } }
int main() {
  now_ = 4294960000UL; setup();
  for (int i = 0; i < 100; i++) { loop(); now_ += 5000; if (sizeof(now_) > 4) now_ &= 4294967295UL; }
  check(sizeof(now_) > 4 || writes == 50, "pace");
  typed = "5\r\n"; loop(); check(target == 5, "a number"); loop(); check(target == 5, "stays");
  typed = "-2."; loop(); check(target == 5, "half a number"); typed = "5\n"; loop(); check(target == -2.5f, "the rest");
  typed = "x7\n\n1 2\n99999999999999999999\n"; loop(); check(target == -2.5f, "nonsense");
  typed = "3\n"; loop(); check(target == 3, "after nonsense");
  now_ = next_us; loop(); writes = 0; now_ += 1000000; loop(); loop(); loop(); check(writes == 1, "no burst");
  now_ += 10000; loop(); check(writes == 2, "goes on");
  printf("good");
  return 0;
}
"#;
    std::fs::write(dir.path().join("pace.cpp"), format!("#include <Arduino.h>\n{code}{main}")).unwrap();
    let mut c = tool.to_command();
    c.current_dir(dir.path());
    if tool.is_like_msvc() {
        c.args(["/w", "/TP", "pace.cpp", "/Fe:pace.exe"]).arg(format!("/I{}", stub.display()));
    } else {
        c.args(["-w", "-x", "c++", "pace.cpp", "-o", "pace.exe", "-lm"]).arg(format!("-I{}", stub.display()));
    }
    run(&mut c, "pace.cpp");
    let out = Command::new(dir.path().join("pace.exe")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "good");
}

#[test]
fn a_plc_gets_real_numbers_and_a_calm_start() {
    let plant = parse("1/(s+1)").unwrap();
    let controller = Controller::from_pid(Pid::new(1e-5, 2e-7, 0.0, 0.0));
    let recipe = controller.digital(0.01, Limits { min: 2.0, max: 1e25, anti_windup: AntiWindup::Hold }).unwrap();
    let t = generate(&Subject { name: "a (* b *)", plant: &plant, controller: &controller, recipe: &recipe, note: "" }, Language::StructuredText);
    let body = t.split_once("FUNCTION_BLOCK").unwrap().1;
    assert!(body.contains("1.0E-5") && body.contains("1.0E25") && !body.contains("1e"), "{t}");
    assert!(t.contains("IF Reset OR NOT started THEN") && t.contains("Command := 2.0;") && !t.contains("Command := 0.0;"));
    assert_eq!((t.matches("(*").count(), t.matches("*)").count()), (3, 3), "{t}");
}

#[test]
fn rust_code_calculates_the_same() {
    let dir = tempfile::tempdir().unwrap();
    input_file(dir.path());
    let rustc = std::env::var("RUSTC").unwrap_or("rustc".into());
    // All controllers in one program: starting the compiler is what takes time.
    let mut main = String::from("fn main() {\n    let text = std::fs::read_to_string(\"input.txt\").unwrap();\n    let rows: Vec<Vec<f64>> = text.lines().map(|l| l.split(' ').map(|x| x.parse().unwrap()).collect()).collect();\n");
    let mut wants = vec![];
    each(|i, s, want| {
        let code = generate(s, Language::Rust);
        assert!(code.contains("pub type Real = f32;"));
        std::fs::write(dir.path().join(format!("m{i}.rs")), code.replace("Real = f32", "Real = f64")).unwrap();
        main.insert_str(0, &format!("mod m{i};\n"));
        main.push_str(&format!("    let mut c = m{i}::Controller::new(0.4);\n    for q in &rows {{ println!(\"{{}}\", c.step(q[0], q[1])); }}\n"));
        wants.push(want.to_vec());
    });
    main.push_str("}\n");
    std::fs::write(dir.path().join("main.rs"), main).unwrap();
    run(Command::new(rustc).args(["--edition", "2021", "-A", "dead_code", "-D", "warnings", "main.rs", "-o", "main.exe"]).current_dir(dir.path()), "rustc");
    let out = run(Command::new(dir.path().join("main.exe")).current_dir(dir.path()), "rust");
    let lines: Vec<&str> = std::str::from_utf8(&out).unwrap().lines().collect();
    for (i, want) in wants.iter().enumerate() {
        compare("Rust", i, lines[i * N..(i + 1) * N].join("\n").as_bytes(), want, 1e-12);
    }
}

#[test]
fn python_code_calculates_the_same() {
    let python = ["python3", "python"].into_iter().find(|p| {
        Command::new(p).args(["-c", "print(1)"]).output().is_ok_and(|o| o.status.success())
    });
    let Some(python) = python else { return eprintln!("skipped: no Python") };
    let dir = tempfile::tempdir().unwrap();
    input_file(dir.path());
    let mut main = String::from("rows = [tuple(map(float, l.split())) for l in open('input.txt')]\n");
    let mut wants = vec![];
    each(|i, s, want| {
        std::fs::write(dir.path().join(format!("m{i}.py")), generate(s, Language::Python)).unwrap();
        main.push_str(&format!("import m{i}\nc = m{i}.Controller(0.4)\nfor r, y in rows: print(repr(c.step(r, y)))\n"));
        wants.push(want.to_vec());
    });
    std::fs::write(dir.path().join("main.py"), main).unwrap();
    let out = run(Command::new(python).arg("main.py").current_dir(dir.path()), "python");
    let text = String::from_utf8_lossy(&out);
    let lines: Vec<&str> = text.lines().collect();
    for (i, want) in wants.iter().enumerate() {
        compare("Python", i, lines[i * N..(i + 1) * N].join("\n").as_bytes(), want, 1e-12);
    }
}
