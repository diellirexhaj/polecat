<p align="center"><img src="web/icon.svg" width="72" alt=""></p>

<h1 align="center">Polecat</h1>

<p align="center">Control design from the real motor to the code on its chip.<br>Free, open source, one small program.</p>

<p align="center"><a href="https://diellirexhaj.github.io/polecat/app/"><b>Try it in your browser</b></a> · <a href="https://diellirexhaj.github.io/polecat/">Website</a> · <a href="#get-it">Download</a></p>

<p align="center">
<img src="docs/images/film.webp" width="720" alt="A robot arm made of toy blocks. Badly tuned it swings around its target, tuned by Polecat it moves there once and stops. Then three pictures of the program."><br>
<sub>The workshop is an AI animation, not a real machine. The arm moves the way Polecat calculated it.
<a href="https://github.com/diellirexhaj/polecat/raw/main/docs/video/polecat.mp4">Download the film with sound</a> (28 seconds, 1.6 MB).</sub>
</p>

![The design view: step response, root locus, actuator and Bode diagram of a motor](docs/images/design.png)

A controller that looks perfect in a plot often fails on the real machine. The motor has only 12 V, the
encoder counts in steps, the chip needs time to calculate. Polecat shows the design on paper and the
design **on the chip** in the same chart, while you change it.

It covers the whole path, in five steps:

1. **Machine.** Pick one of 15 machines, type a formula, or load a measurement. Polecat finds the
   model that fits and says how sure it is.
2. **Design.** Let it tune, or pull on the curves. Everything answers at once.
3. **Reality.** Sample time, voltage limits, encoder steps, noise, friction and play. See what is left of
   the design.
4. **Board.** Connect an Arduino, ESP32, Pico or Teensy, measure the real machine, run the controller on
   it, and compare with the prediction.
5. **Code.** Take the controller home as C, Arduino, Rust, Python or PLC code. The simulation runs the
   same arithmetic.

You need no board to try all of this: a simulated one is built in.

**Why Polecat?** A control engineer moves the *poles* of a machine until it does what it should. In Polecat you
grab them and pull. A polecat is also a small, fast and stubborn animal, and the eyes of this one are a pair of
poles.

## State of the project

This is version 0.1. Please read this before you trust it with something heavy:

* **The sketch has never run on a real board.** It compiles for the Uno, Mega, ESP32, Pico and Teensy, and the
  tests let it drive a simulated motor through the same serial protocol, but nobody has loaded it onto a board
  yet. If you are the first, start with the motor supply switched off and [tell us what happened](../../issues).
* The calculations are compared with python-control and SciPy, and the generated C, Arduino, Rust and
  Python code is compiled or run and compared with the simulation. The PLC code (Structured Text) is not:
  there was no PLC to test it on.
* One input, one output. No multivariable control, no model predictive control.
* Used by hand on Windows 11 only. On Linux all tests pass and the program starts.
  On a Mac with an Apple chip it starts and runs a test by itself. The version for Intel Macs is only built.

## Get it

| System | Download |
|---|---|
| Windows 10 and 11 | [polecat-windows-x64.zip](https://github.com/diellirexhaj/polecat/releases/latest/download/polecat-windows-x64.zip) |
| Linux | [polecat-linux-x64.zip](https://github.com/diellirexhaj/polecat/releases/latest/download/polecat-linux-x64.zip) |
| Mac with an Apple chip | [polecat-macos-arm64.zip](https://github.com/diellirexhaj/polecat/releases/latest/download/polecat-macos-arm64.zip) |
| Mac with an Intel chip | [polecat-macos-x64.zip](https://github.com/diellirexhaj/polecat/releases/latest/download/polecat-macos-x64.zip) |

Unpack it and start `polecat`. Nothing gets installed. The sketch for your board is in the folder `firmware`.

* **Windows:** the file is not signed, so Windows may show "Windows protected your PC". Choose *More info*, then *Run anyway*.
* **Mac:** the file is not signed either. Open a terminal in the folder and run `xattr -d com.apple.quarantine polecat`, then `./polecat`.
* **Linux:** needs a system from 2022 or newer. To reach a board your user must be in the group `dialout`
  (on Arch: `uucp`).

### Or build it

With [Rust](https://rustup.rs) 1.95 or newer:

```
git clone https://github.com/diellirexhaj/polecat
cd polecat
cargo run --release -p polecat
```

On Linux you also need `libudev-dev`, `libxkbcommon-dev` and `pkg-config`.

The browser version has everything except real boards: `rustup target add wasm32-unknown-unknown`, then
`tools/web.ps1`. The page is in `target/site`.

## What is in it

**Models.** 15 machines with physical numbers, from a DC motor to a maglev, a robot arm, a drone and an
upright pendulum. Formulas the way you write them: `10/(s^2+2s)`, `tf([10],[1 2 0])`, `zpk(...)`, dead time
as `exp(-0.1s)`. Six model structures with dead time are fitted to recordings, with confidence of every
number, from any CSV file: decimal commas, semicolons, milliseconds, German headers.

**Design.** PID in both forms, lead, lag, notch, low-pass and free blocks, feedforward, reference filter,
state feedback with an observer (LQG). A tuner that respects your actuator, your sensor and a limit on
fragility. Next to it the classic rules, each with its true result: Ziegler-Nichols, Cohen-Coon,
Chien-Hrones-Reswick, Tyreus-Luyben, SIMC, AMIGO, Lambda, IMC.

**Charts.** Step response, actuator, root locus, Bode, Nyquist, Nichols, sensitivity, machine alone,
measurement, live signals, and a moving picture of the machine. Up to six at a time, and you can pull on
the poles, the gain and the filters.

**Reality.** Sampling, computing time, jitter, saturation, rate limit, dead band, encoder steps, noise,
stiction, play, and machines that differ from their data sheet: one click simulates a whole crowd of them.
Three kinds of wind-up protection.

**Help.** An advisor that says in plain words what is wrong and repairs it with one click. Seven lessons
that check what you do. A dictionary. Every field explains itself.

**Files.** Projects are readable JSON, good for Git. A report as one HTML page. Curves as CSV. Scripts for
MATLAB and python-control.

![A controller runs on the simulated board (green), next to what the simulation predicted (orange)](docs/images/board.png)

![An arm against gravity, tested with its real limits](docs/images/arm.png)

## How it compares

| | Polecat | MATLAB with Control System and System Identification Toolbox | python-control |
|---|---|---|---|
| Price | free, MIT | paid licence | free, BSD |
| Interactive root locus, Bode, step | yes | yes | partly (`sisotool`) |
| Model from a measurement | six structures with dead time | far more methods | no |
| Limits, sampling and encoder in the same chart | yes | with Simulink | by hand |
| Code for a small chip | yes, built in | with Embedded Coder | no |
| Measures and runs on an Arduino | yes, new and untested on hardware | with support packages | no |
| Several inputs and outputs, MPC, H∞ | no | yes | partly |

If you need the last row, use MATLAB or python-control. Polecat writes scripts for both.

## Is it right?

Do not take it on trust, run the tests:

```
cargo test --workspace
```

* Margins, step responses, Riccati equations and discretisation against python-control and SciPy
  (`crates/core/tests/reference.rs`, numbers from `tools/reference.py`)
* The generated C, Arduino, Rust and Python code against the simulation, sample by sample
  (`crates/core/tests/generated_code.rs`)
* The real sketch, compiled for the PC, connected to the app and driving a simulated motor
  (`crates/link/tests`)

[How it works](docs/HOW-IT-WORKS.md) explains the methods and their sources, with the simplifications.

## Keys

`Ctrl K` finds everything: commands, charts, machines, lessons, words. `Ctrl T` tunes, `Ctrl D` keeps a
design for comparison, `Ctrl 1` to `Ctrl 5` change the step, `Esc` stops the board. The menu Help shows the rest.

## Layout

| | |
|---|---|
| `crates/core` | the mathematics, no interface, usable as a library |
| `crates/link` | talks to boards, and holds the simulated one |
| `crates/app` | the program |
| `firmware` | the sketch, its [guide](firmware/README.md) and the [protocol](firmware/PROTOCOL.md) |

## Help is welcome

The most useful thing right now is a report from a real motor: which board, which driver, the recording as
CSV, and what the controller did. After that: tests on macOS and Linux, and machines for the library.

## Licence

MIT, see [LICENSE](LICENSE). The program contains the fonts Inter (SIL Open Font License) and Hack (MIT
and Bitstream Vera License); their licences are in `crates/app/assets`.
