//! Everything that is calculated from a project, and the searches that run beside the interface.

use polecat_core::advice::{self, Case, Finding};
use polecat_core::controller::{Controller, Recipe};
use polecat_core::freq::{self, Margins, Point};
use polecat_core::locus::{self, Locus};
use polecat_core::project::{Project, Source};
use polecat_core::sim::{self, Reality, Scenario, Shape, StepInfo, Trace};
use polecat_core::tf::Tf;
use polecat_core::{C64, tune};

/// The parts of a project that decide how the loop behaves.
#[derive(Clone, PartialEq)]
pub struct Key {
    pub source: Source,
    pub controller: Controller,
    pub reality: Reality,
    pub scenario: Scenario,
}

impl Key {
    pub fn of(p: &Project) -> Key {
        Key { source: p.source.clone(), controller: p.controller.clone(), reality: p.reality, scenario: p.scenario }
    }
}

/// What one controller does with the machine.
#[derive(Clone)]
pub struct Outcome {
    pub open: Tf,
    pub margins: Margins,
    /// With the delay of sampling and computing.
    pub chip: Margins,
    pub points: Vec<Point>,
    pub ideal: Option<Trace>,
    pub real: Option<Trace>,
    pub ideal_info: Option<StepInfo>,
    pub real_info: Option<StepInfo>,
}

impl Outcome {
    pub fn new(p: &Project, g: &Tf, c: &Controller, w: &[f64]) -> Outcome {
        let mut p = p.clone();
        p.controller = c.clone();
        let open = c.transfer().series(g);
        let ideal = p.ideal(g).ok();
        let real = p.real(g).ok();
        Outcome {
            margins: freq::margins(&open),
            chip: p.chip_margins(g, c),
            points: freq::sweep(&open, w),
            ideal_info: ideal.as_ref().and_then(|t| sim::step_info(t, &p.scenario)),
            real_info: real.as_ref().and_then(|t| sim::step_info(t, &p.scenario)),
            ideal,
            real,
            open,
        }
    }
}

pub struct Analysis {
    pub key: Key,
    pub plant: Tf,
    pub w: Vec<f64>,
    pub now: Outcome,
    /// The loop with the delay of sampling and computing.
    pub chip: Vec<Point>,
    pub chip_margins: Margins,
    pub plant_points: Vec<Point>,
    /// Loop without its own gain, the subject of the root locus.
    pub unit: Tf,
    pub locus: Locus,
    pub closed: Vec<C64>,
    pub recipe: Result<Recipe, String>,
    pub findings: Vec<Finding>,
    /// The machine alone after a step of its input.
    pub alone: Option<Trace>,
    pub alone_size: f64,
}

impl Analysis {
    pub fn new(p: &Project) -> Result<Analysis, String> {
        let plant = p.source.tf()?;
        let c = &p.controller;
        let open = c.transfer().series(&plant);
        let (lo, hi) = freq::interesting_range(&[&open, &plant]);
        let w = freq::grid(&[&open, &plant], lo, hi, 460);
        let now = Outcome::new(p, &plant, c, &w);
        let chip_open = p.chip_loop(&plant, c);
        let chip_margins = now.chip.clone();
        let unit = c.transfer_unit().series(&plant).pade(2);
        let locus = locus::locus(&unit, 0);
        let closed = locus::closed_poles(&unit, c.gain);
        let findings = advice::review(&Case {
            project: p,
            plant: &plant,
            ideal: &now.margins,
            chip: &chip_margins,
            real: now.real.as_ref(),
            ideal_info: now.ideal_info.as_ref(),
            real_info: now.real_info.as_ref(),
        });
        let alone_size = sim::round_nicely(if p.reality.limits_on { p.reality.u_max.max(-p.reality.u_min) * 0.25 } else { 1.0 });
        // The machine alone is often much slower than the loop.
        let slowest = plant.poles().iter().map(|s| -s.re).filter(|x| *x > 1e-9).fold(f64::INFINITY, f64::min);
        let long = if slowest.is_finite() { (5.0 / slowest).clamp(p.scenario.duration * 0.5, p.scenario.duration * 20.0) } else { p.scenario.duration };
        let long = sim::round_nicely(long + 2.0 * plant.delay);
        let alone = sim::step_response(&plant.scaled(alone_size), long, 600).ok();
        Ok(Analysis {
            key: Key::of(p),
            chip: freq::sweep(&chip_open, &w),
            plant_points: freq::sweep(&plant, &w),
            recipe: c.digital(p.reality.sample, p.reality.limits()),
            alone,
            alone_size,
            plant,
            w,
            now,
            chip_margins,
            unit,
            locus,
            closed,
            findings,
        })
    }
}

/// Feedforward that follows from the machine itself: the first terms of 1/G(s).
pub fn feedforward_of(g: &Tf) -> Option<[f64; 3]> {
    // 1/G = den/num as a power series in s, from the lowest power up.
    let num: Vec<f64> = g.num.iter().rev().copied().collect();
    let den: Vec<f64> = g.den.iter().rev().copied().collect();
    let zero = num.iter().position(|x| *x != 0.0)?;
    if zero > 0 {
        return None;
    }
    let at = |v: &[f64], i: usize| v.get(i).copied().unwrap_or(0.0);
    let mut out = [0.0; 3];
    for i in 0..3 {
        let mut x = at(&den, i);
        for (j, o) in out[..i].iter().enumerate() {
            x -= o * at(&num, i - j);
        }
        out[i] = x / num[0];
    }
    out.iter().all(|x| x.is_finite()).then_some(out)
}

/// One line of the table that compares tuning rules.
#[derive(Clone)]
pub struct RuleRow {
    pub name: String,
    pub about: String,
    pub controller: Controller,
    pub outcome: Outcome,
}

pub fn rule_rows(p: &Project, form: tune::Form, w: &[f64]) -> Vec<RuleRow> {
    let Ok(g) = p.source.tf() else { return vec![] };
    let mut p = p.clone();
    if p.scenario.shape != Shape::Step {
        p.scenario.shape = Shape::Step;
    }
    tune::rules(&g, form)
        .into_iter()
        .map(|s| {
            let c = Controller { pid_on: true, pid: s.pid, gain: 1.0, blocks: vec![], ..p.controller.clone() };
            RuleRow { name: s.name.into(), about: s.about.into(), outcome: Outcome::new(&p, &g, &c, w), controller: c }
        })
        .collect()
}

/// A calculation beside the interface. In the browser it runs at once instead.
pub struct Job<T> {
    #[cfg(not(target_arch = "wasm32"))]
    waiting: Option<std::sync::mpsc::Receiver<T>>,
    #[cfg(target_arch = "wasm32")]
    waiting: Option<T>,
}

impl<T> Default for Job<T> {
    fn default() -> Self {
        Job { waiting: None }
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn busy(&self) -> bool {
        self.waiting.is_some()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn start(&mut self, ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
        self.waiting = Some(rx);
    }

    #[cfg(target_arch = "wasm32")]
    pub fn start(&mut self, ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) {
        self.waiting = Some(f());
        ctx.request_repaint();
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn poll(&mut self) -> Option<T> {
        use std::sync::mpsc::TryRecvError;
        match self.waiting.as_ref()?.try_recv() {
            Ok(x) => {
                self.waiting = None;
                Some(x)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.waiting = None;
                None
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn poll(&mut self) -> Option<T> {
        self.waiting.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polecat_core::plants::MACHINES;

    #[test]
    fn every_machine_is_analysed_fast_enough_to_drag() {
        for m in MACHINES {
            let mut p = Project::for_machine(m.id);
            let g = p.source.tf().unwrap();
            p.controller.pid = polecat_core::project::tune(&p, &g, &Default::default()).unwrap();
            let t = std::time::Instant::now();
            for _ in 0..3 {
                let a = Analysis::new(&p).unwrap();
                assert!(a.now.margins.stable, "{}", m.id);
                assert!(a.alone.is_some());
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / 3.0;
            println!("{:16} {ms:6.1} ms", m.id);
            assert!(ms < 400.0, "{} takes {ms} ms", m.id);
        }
    }

    #[test]
    fn feedforward_follows_from_the_machine() {
        // 1/G = (s² + 2s)/10
        let [a, b, c] = feedforward_of(&Tf::new(&[10.0], &[1.0, 2.0, 0.0])).unwrap();
        assert!(a.abs() < 1e-12 && (b - 0.2).abs() < 1e-12 && (c - 0.1).abs() < 1e-12);
        // 1/G = (1 + s)/(2 + s) = 0.5 + 0.25 s − 0.125 s² ...
        let [a, b, c] = feedforward_of(&Tf::new(&[1.0, 2.0], &[1.0, 1.0])).unwrap();
        assert!((a - 0.5).abs() < 1e-12 && (b - 0.25).abs() < 1e-12 && (c + 0.125).abs() < 1e-12);
    }
}
