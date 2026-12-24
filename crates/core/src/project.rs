//! Everything that belongs to one design, saved as readable JSON.

use crate::controller::{Controller, Pid};
use crate::freq::{Margins, margins};
use crate::ident::{Fit, Record};
use crate::parse::parse;
use crate::plants::{self, Machine};
use crate::sampled::SampledLoop;
use crate::sim::{Reality, Rng, Scenario, Shape, Trace, simulate, simulate_ideal};
use crate::tf::Tf;
use crate::tune::{self, Goal, Wish};
use num_complex::Complex64 as C64;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const VERSION: u32 = 1;

// There is one of these per project, so its size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Formula { text: String },
    Library { id: String, values: Vec<f64> },
    Measured {
        record: String,
        fit: Fit,
        /// Kind of machine that was measured, for its units and its picture.
        #[serde(default)]
        of: Option<String>,
        /// What the columns of the file were called, for a machine of any other kind.
        #[serde(default)]
        signals: Option<Signals>,
    },
}

impl Source {
    pub fn machine(id: &str) -> Source {
        let m = plants::find(id).unwrap_or(&plants::MACHINES[0]);
        Source::Library { id: m.id.into(), values: m.defaults() }
    }

    pub fn library(&self) -> Option<(&'static Machine, &[f64])> {
        match self {
            Source::Library { id, values } => {
                let m = plants::find(id)?;
                (values.len() == m.params.len()).then_some((m, values.as_slice()))
            }
            _ => None,
        }
    }

    pub fn tf(&self) -> Result<Tf, String> {
        let g = match self {
            Source::Formula { text } => parse(text)?,
            Source::Library { .. } => {
                let (m, v) = self.library().ok_or("This project uses a machine this version does not know.")?;
                m.tf(v)
            }
            Source::Measured { fit, .. } => fit.tf.clone(),
        };
        if !g.is_valid() || g.is_zero() {
            return Err("With these numbers the machine does nothing.".into());
        }
        if g.relative_degree() < 0 {
            return Err("This has more zeros than poles. No real machine behaves like that.".into());
        }
        if g.relative_degree() == 0 {
            return Err("This reacts without any delay, so there is nothing to control. The denominator needs a higher power of s than the numerator.".into());
        }
        Ok(g)
    }

    /// Input and output of the machine while it rests, for a model that only knows the distance from there.
    pub fn rest(&self) -> Option<(f64, f64)> {
        match self {
            Source::Measured { fit, of: None, .. } if fit.u0 != 0.0 || fit.y0 != 0.0 => Some((fit.u0, fit.y0)),
            _ => None,
        }
    }

    /// The library machine this is, or that was measured.
    pub fn kind(&self) -> Option<&'static Machine> {
        match self {
            Source::Library { id, .. } => plants::find(id),
            Source::Measured { of: Some(id), .. } => plants::find(id),
            _ => None,
        }
    }

    /// Names and units of input and output.
    pub fn signals(&self) -> Signals {
        match self.kind() {
            Some(m) => Signals {
                input: m.input.into(),
                input_unit: m.input_unit.into(),
                output: m.output.into(),
                output_unit: m.output_unit.into(),
            },
            None => match self {
                Source::Measured { signals: Some(s), .. } => s.clone(),
                _ => Signals { input: "Input".into(), input_unit: "".into(), output: "Output".into(), output_unit: "".into() },
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Signals {
    pub input: String,
    pub input_unit: String,
    pub output: String,
    pub output_unit: String,
}

/// A design that was kept for comparison.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub name: String,
    pub controller: Controller,
    pub shown: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub source: Source,
    pub controller: Controller,
    #[serde(default)]
    pub reality: Reality,
    #[serde(default)]
    pub scenario: Scenario,
    #[serde(default)]
    pub kept: Vec<Kept>,
    #[serde(default)]
    /// Shared, because every step of the history holds the whole project.
    pub records: Vec<Arc<Record>>,
}

impl Default for Project {
    fn default() -> Self {
        Project::for_machine("dc-position")
    }
}

impl Project {
    /// A library machine with sensible limits, times and a first controller.
    pub fn for_machine(id: &str) -> Project {
        let source = Source::machine(id);
        let (m, v) = source.library().unwrap();
        let g = m.tf(v);
        let mut p = Project {
            version: VERSION,
            name: m.name.into(),
            notes: String::new(),
            controller: Controller::default(),
            reality: Reality { u_min: -m.limit, u_max: m.limit, ..Default::default() },
            scenario: Scenario {
                size: m.step,
                duration: m.duration,
                load: crate::sim::round_nicely(m.limit * 0.12),
                ..Default::default()
            },
            kept: vec![],
            records: vec![],
            source,
        };
        // Heaters, pumps and duty cycles only push in one direction.
        if matches!(m.id, "hotend") {
            p.reality.u_min = 0.0;
        }
        p.reality.sample = sensible_sample(&g, m.duration);
        p.reality.resolution = usual_resolution(m.step);
        p
    }

    pub fn for_plant(source: Source, name: &str) -> Result<Project, String> {
        let g = source.tf()?;
        let slowest = g.poles().iter().map(|p| p.norm()).filter(|w| *w > 0.0).fold(f64::INFINITY, f64::min);
        let slowest = if slowest.is_finite() { slowest } else { 1.0 };
        let duration = crate::sim::round_nicely(6.0 / slowest + 6.0 * g.delay);
        let dc = g.dc_gain().abs();
        let limit = if dc.is_finite() && dc > 0.0 { crate::sim::round_nicely(4.0 / dc) } else { 10.0 };
        Ok(Project {
            version: VERSION,
            name: name.into(),
            notes: String::new(),
            controller: Controller::default(),
            reality: Reality { sample: sensible_sample(&g, duration), u_min: -limit, u_max: limit, resolution: usual_resolution(1.0), ..Default::default() },
            scenario: Scenario { duration, load: limit * 0.1, ..Default::default() },
            kept: vec![],
            records: vec![],
            source,
        })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Project, String> {
        let p: Project = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("This is not a Polecat project ({e})."))?;
        if p.version > VERSION {
            return Err("This project was saved by a newer version of Polecat.".into());
        }
        p.source.tf()?;
        let (r, s) = (&p.reality, &p.scenario);
        let normal = |x: f64| x.abs() < 1e30;
        let time = |x: f64| x > 1e-12 && x < 1e12;
        if !(time(r.sample) && time(s.duration)) {
            return Err("The sample time or the length of the test in this project is no usable time.".into());
        }
        if ![r.u_min, r.u_max, s.size, s.load].into_iter().all(normal) || r.u_min > r.u_max {
            return Err("The limits or the test in this project have numbers that do not work.".into());
        }
        if let Some(b) = p.records.iter().find(|r| !r.is_sound()) {
            return Err(format!("The recording \"{}\" in this project is damaged.", b.name));
        }
        Ok(p)
    }

    pub fn ideal(&self, g: &Tf) -> Result<Trace, String> {
        simulate_ideal(g, &self.controller, &self.scenario)
    }

    pub fn real(&self, g: &Tf) -> Result<Trace, String> {
        simulate(g, self.source.library(), &self.controller, &self.reality, &self.scenario)
    }

    /// The open loop with what the chip does to it: the delay, and the least filter a derivative gets there.
    pub fn chip_loop(&self, g: &Tf, c: &Controller) -> Tf {
        let mut c = c.clone();
        c.pid.tf = c.pid.tf.max(self.reality.sample / 2.0);
        c.transfer().series(&self.plant_with_chip(g))
    }

    /// The margins of that loop. The verdict comes from the exact sampled loop: with few samples per
    /// swing, a delay alone does not tell the truth any more.
    pub fn chip_margins(&self, g: &Tf, c: &Controller) -> Margins {
        let mut m = margins(&self.chip_loop(g, c));
        let recipe = c.digital(self.reality.sample, self.reality.limits());
        let exact = recipe.as_ref().ok().and_then(|k| SampledLoop::new(g, k, self.reality.compute));
        let Some((l, poles)) = exact.and_then(|mut l| l.poles().map(|p| (l, p))) else { return m };
        const EDGE: f64 = 1e-6;
        let outside = poles.iter().filter(|z| z.norm() > 1.0 + EDGE).count();
        let inside = poles.iter().all(|z| z.norm() < 1.0 - EDGE);
        if m.stable && outside > 0 {
            m = Margins { stable: false, unstable_poles: outside, delay: None, bandwidth: None, ..m };
        } else if !m.stable && inside {
            // The curves are too far off to read margins from them.
            m = Margins { stable: true, ms: 1.0, mt: 0.0, ..Default::default() };
        }
        if m.stable {
            let top = std::f64::consts::PI / self.reality.sample;
            for w in crate::freq::log_space(top * 1e-3, top, 160) {
                let Some(v) = l.open(w) else { continue };
                let s = (v + 1.0).inv();
                if s.norm() > m.ms {
                    (m.ms, m.ms_w) = (s.norm(), w);
                }
                m.mt = m.mt.max((v * s).norm());
            }
        }
        m
    }

    /// The machine with the delay that sampling and computing add.
    pub fn plant_with_chip(&self, g: &Tf) -> Tf {
        let mut g = g.clone();
        g.delay += self.reality.sample * (0.5 + self.reality.compute);
        g
    }
}

/// Sensors that see a thousandth of the movement are common: a ten bit converter, a small encoder.
fn usual_resolution(size: f64) -> f64 {
    crate::sim::round_nicely(size.abs() / 1000.0)
}

/// How far the actuator jumps when the sensor moves by its smallest step, as a part of its range.
///
/// On paper a controller may be as nervous as it likes. On a motor this is what one hears rattle
/// and what makes it hot.
pub fn nervousness(p: &Project, c: &Controller) -> f64 {
    let r = &p.reality;
    let range = r.u_max - r.u_min;
    if !(range > 0.0) {
        return 0.0;
    }
    let step = r.resolution.max(2.0 * r.noise).max(1e-4 * p.scenario.size.abs());
    let t = c.transfer();
    let top = std::f64::consts::PI / r.sample.max(1e-12);
    let gain = (0..5).map(|i| t.at(top * 0.6_f64.powi(i)).norm()).fold(0.0, f64::max);
    gain * step / range
}

/// What tuning allows. Not far above this value the advisor speaks up.
pub const CALM: f64 = 0.05;

/// Tunes the PID part for the machine as it really is.
///
/// The textbook optimum often asks for more than the actuator can give and then swings against the
/// limits. So several speeds are tried in the full simulation, and the one that works best there wins.
pub fn tune(p: &Project, g: &Tf, wish: &Wish) -> Result<Pid, String> {
    let others = Controller { pid_on: false, ..p.controller.clone() }.transfer();
    let plant = p.plant_with_chip(g);
    let full = tune::optimise(&plant, &others, wish)?;
    if !p.reality.limits_on {
        return Ok(full);
    }
    let mut trial = p.clone();
    trial.scenario.shape = Shape::Step;
    trial.scenario.load_at = 0.6;
    trial.controller.pid_on = true;
    let mut judge = |pid: Pid| -> f64 {
        trial.controller.pid = pid;
        trial.real(g).map_or(f64::INFINITY, |t| real_cost(&t, &trial.scenario, wish.goal))
    };
    let nervous = |pid: &Pid| nervousness(p, &Controller { pid: *pid, pid_on: true, ..p.controller.clone() });
    let mut calmest = (nervous(&full), full);
    let margins = |pid: &Pid| p.chip_margins(g, &Controller { pid: *pid, pid_on: true, ..p.controller.clone() });
    let first = margins(&full);
    let paper = crate::freq::margins(&full.transfer().series(&others).series(&plant)).ms;
    let Some(mut fastest) = first.crossover().or(wish.fastest) else { return Ok(full) };
    let mut best = (if calmest.0 <= CALM && first.ms <= paper * 1.03 { judge(full) } else { f64::INFINITY }, full);
    // An unstable machine gets more fragile when the loop is slow. That is not what was asked for.
    let most = paper.max(wish.ms) * 1.03;
    for _ in 0..12 {
        fastest *= 0.62;
        let Ok(pid) = tune::optimise(&plant, &others, &Wish { fastest: Some(fastest), ..*wish }) else { break };
        if margins(&pid).ms > most {
            continue;
        }
        let n = nervous(&pid);
        if n < calmest.0 {
            calmest = (n, pid);
        }
        if n > CALM {
            continue;
        }
        let cost = judge(pid);
        if cost < best.0 {
            best = (cost, pid);
        }
    }
    if !best.0.is_finite() {
        best = (judge(calmest.1), calmest.1);
    }
    let allowed = nervous(&best.1).max(CALM) * 1.001;
    // Showing the proportional part less of the reference takes out overshoot and leaves the loop as it is.
    if wish.form.integral() {
        for b in [1.0, 0.8, 0.6, 0.4, 0.2, 0.0] {
            let pid = Pid { b, ..best.1 };
            let cost = judge(pid);
            if cost < best.0 {
                best = (cost, pid);
            }
        }
    }
    if !best.0.is_finite() {
        return Ok(best.1);
    }
    // The last improvement: small changes of all gains, judged by the simulated machine.
    let from = best.1;
    let build = |x: &[f64]| Pid {
        kp: from.kp * x[0].exp(),
        ki: from.ki * x[1].exp(),
        kd: from.kd * x[2].exp(),
        tf: from.tf * (x[2] - x[0] + x[4]).exp(),
        b: if wish.form.integral() { (from.b + x[3]).clamp(0.0, 1.0) } else { from.b },
        c: from.c,
    };
    let (x, _) = crate::ident::minimise(&[0.0; 5], &[0.15, 0.3, 0.15, 0.15, 0.2], 120, |x| {
        let pid = build(x);
        let m = margins(&pid);
        if m.stable && m.ms <= most && nervous(&pid) <= allowed && x.iter().all(|v| v.abs() < 3.0) { judge(pid) } else { f64::INFINITY }
    });
    Ok(rounded(build(&x)))
}

/// Gains with four digits: nobody needs more, and they are easier to read and to type.
fn rounded(p: Pid) -> Pid {
    let r = |x: f64| {
        if x == 0.0 || !x.is_finite() {
            return x;
        }
        let k = 10f64.powi(3 - x.abs().log10().floor() as i32);
        // Dividing once gives the closest number to the decimal one.
        (x * k).round() / k
    };
    Pid { kp: r(p.kp), ki: r(p.ki), kd: r(p.kd), tf: r(p.tf), b: (p.b * 100.0).round() / 100.0, c: p.c }
}

fn real_cost(t: &Trace, s: &Scenario, goal: Goal) -> f64 {
    if t.diverged || t.len() < 2 || s.size == 0.0 {
        return f64::INFINITY;
    }
    let dt = t.t[1] - t.t[0];
    let split = t.t.partition_point(|x| *x < s.load_time());
    let error = |i: usize| ((t.r[i] - t.y[i]) / s.size).abs();
    let late: f64 = (0..split).map(|i| error(i) * t.t[i] * dt).sum::<f64>() / s.load_time().max(1e-300);
    let over = t.y[..split].iter().fold(0.0_f64, |m, y| m.max(y / s.size - 1.0));
    let load: f64 = (split..t.len()).map(|i| error(i) * dt).sum();
    let load = if goal == Goal::Hold { 4.0 * load } else { 0.15 * load };
    (late + load) * (1.0 + 8.0 * (over - 0.03).max(0.0))
}

/// A usual sample time that is fast enough for this machine.
pub fn sensible_sample(g: &Tf, duration: f64) -> f64 {
    let fastest = g.poles().iter().map(|p| p.norm()).filter(|w| *w > 0.0).collect::<Vec<_>>();
    let typical = fastest.iter().copied().fold(f64::INFINITY, f64::min).max(6.0 / duration);
    let want = (0.02 / typical).min(duration / 500.0);
    let e = 10f64.powf(want.log10().floor());
    let m = want / e;
    e * if m >= 5.0 { 5.0 } else if m >= 2.0 { 2.0 } else { 1.0 }
}

/// The same machine with every number a little wrong.
pub fn vary(source: &Source, g: &Tf, rng: &mut Rng, percent: f64) -> (Tf, Option<(&'static Machine, Vec<f64>)>) {
    let part = percent / 100.0;
    if let Some((m, v)) = source.library() {
        let v: Vec<f64> = v.iter().map(|x| x * (1.0 + part * rng.both())).collect();
        return (m.tf(&v), Some((m, v)));
    }
    let mut shaken = |roots: Vec<C64>| -> Vec<C64> {
        let mut out = Vec::new();
        for r in roots {
            if r.im > 0.0 {
                let f = 1.0 + part * rng.both();
                out.push(r * f);
                out.push(r.conj() * f);
            } else if r.im == 0.0 {
                out.push(r * (1.0 + part * rng.both()));
            }
        }
        out
    };
    let (zeros, poles) = (shaken(g.zeros()), shaken(g.poles()));
    let k = 1.0 + part * rng.both();
    let mut t = Tf::zpk(&zeros, &poles, 1.0);
    // The gain at rest should vary by the wished amount too, not by the product of all the poles.
    let last = |p: &[f64]| p.iter().rev().find(|c| **c != 0.0).copied().unwrap_or(1.0);
    let scale = last(&g.num) / last(&g.den) / (last(&t.num) / last(&t.den));
    t = t.scaled(scale * k);
    t.delay = g.delay * (1.0 + part * rng.both());
    (t, None)
}

/// Many machines that are all a little different, under the same controller.
#[derive(Clone, Debug, Default)]
pub struct Crowd {
    pub traces: Vec<Trace>,
    pub runs: usize,
    pub stable: usize,
    pub worst_ms: f64,
    pub worst_phase: f64,
}

pub fn crowd(p: &Project, g: &Tf, percent: f64, runs: usize) -> Result<Crowd, String> {
    let mut rng = Rng(42);
    let mut out = Crowd { runs, worst_phase: f64::INFINITY, ..Default::default() };
    for _ in 0..runs {
        let (v, machine) = vary(&p.source, g, &mut rng, percent);
        let m = p.chip_margins(&v, &p.controller);
        out.stable += usize::from(m.stable);
        out.worst_ms = out.worst_ms.max(if m.stable { m.ms } else { f64::INFINITY });
        out.worst_phase = out.worst_phase.min(m.phase.map_or(f64::INFINITY, |p| p.deg));
        let machine = machine.as_ref().map(|(m, v)| (*m, v.as_slice()));
        out.traces.push(simulate(&v, machine, &p.controller, &p.reality, &p.scenario)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::{Block, Kind};

    #[test]
    fn projects_survive_saving() {
        for m in plants::MACHINES {
            let mut p = Project::for_machine(m.id);
            p.controller.blocks.push(Block { on: true, kind: Kind::Notch { w: 12.5, depth_db: 20.0, width: 0.5 } });
            p.kept.push(Kept { name: "first".into(), controller: p.controller.clone(), shown: true });
            assert_eq!(Project::from_json(&p.to_json()).unwrap(), p);
        }
        assert!(Project::from_json("{}").is_err());
        let p = Project::default();
        assert_eq!(Project::from_json(&format!("\u{feff}{}", p.to_json())).unwrap(), p);
        for change in [
            |p: &mut Project| p.scenario.duration = -1.0,
            |p: &mut Project| p.reality.sample = 0.0,
            |p: &mut Project| p.reality.u_min = 99.0,
            |p: &mut Project| p.records.push(Arc::new(Record { dt: 0.1, y: vec![1.0; 9], ..Default::default() })),
        ] {
            let mut p = Project::default();
            change(&mut p);
            assert!(Project::from_json(&p.to_json()).unwrap_err().ends_with('.'));
        }
    }

    /// Opening any machine and pressing "tune" has to work in the simulated reality, too.
    #[test]
    fn first_steps_with_every_machine() {
        for m in plants::MACHINES {
            let mut p = Project::for_machine(m.id);
            let g = p.source.tf().unwrap();
            p.controller.pid = tune(&p, &g, &Wish::default()).unwrap();
            let t = p.real(&g).unwrap();
            assert!(!t.diverged, "{} runs away", m.id);
            let n = t.len();
            let before = t.t.partition_point(|x| *x < p.scenario.load_time()) - 1;
            let size = p.scenario.size;
            assert!((t.y[before] / size - 1.0).abs() < 0.05, "{}: {} of {size} before the load, {n} samples", m.id, t.y[before]);
            let over = t.y[..before].iter().fold(0.0_f64, |m, y| m.max(y / size - 1.0));
            assert!(over < 0.1, "{}: {over} overshoot", m.id);
            let k = p.chip_margins(&g, &p.controller);
            assert!(k.stable && k.ms < 1.66, "{}: {}", m.id, k.ms);
        }
    }

    /// Few samples per swing: the added delay says robust, the loop swings up.
    #[test]
    fn the_verdict_for_the_chip_is_the_one_of_the_sampled_loop() {
        let mut p = Project::for_plant(Source::Formula { text: "2.6324/(s+2.6324)".into() }, "").unwrap();
        p.controller.pid = Pid::new(0.905, 1.268, 0.0343, 0.0076);
        p.reality = Reality { sample: 0.3084, compute: 0.01, limits_on: false, ..Default::default() };
        p.scenario.duration = 60.0;
        let g = p.source.tf().unwrap();
        let (m, t) = (p.chip_margins(&g, &p.controller), p.real(&g).unwrap());
        assert_eq!(m.stable, (t.y.last().unwrap() - 1.0).abs() < 0.05, "{m:?}");
        // The same with a derivative that is much too strong for so slow a chip.
        p.controller.pid.kd = 0.9;
        let (m, t) = (p.chip_margins(&g, &p.controller), p.real(&g).unwrap());
        assert!(!m.stable && (t.diverged || t.y.last().unwrap().abs() > 5.0), "{m:?}");
    }

    #[test]
    fn tuned_controllers_do_not_rattle() {
        for m in plants::MACHINES {
            let p = Project::for_machine(m.id);
            let g = p.source.tf().unwrap();
            let pid = tune(&p, &g, &Wish { form: tune::Form::Pid, ..Default::default() }).unwrap();
            let c = Controller { pid, ..Default::default() };
            let n = nervousness(&p, &c);
            // Balancing machines need quick reactions, so they may use more.
            let most = if g.poles().iter().all(|q| q.re < 1e-9) { 1.01 * CALM } else { 6.0 * CALM };
            assert!(n <= most, "{}: {n:.3} with {pid:?}", m.id);
        }
    }

    #[test]
    fn a_crowd_of_machines_stays_together() {
        let mut p = Project::for_machine("dc-position");
        let g = p.source.tf().unwrap();
        p.controller.pid = tune(&p, &g, &Wish::default()).unwrap();
        let c = crowd(&p, &g, 20.0, 25).unwrap();
        assert_eq!(c.stable, 25);
        assert!(c.worst_ms > 1.2 && c.worst_ms < 3.0, "{}", c.worst_ms);
        let f = Source::Formula { text: "3/(s(s+2)) exp(-0.05s)".into() };
        let g = f.tf().unwrap();
        let (v, _) = vary(&f, &g, &mut Rng(1), 0.0);
        assert!((v.at(1.0) - g.at(1.0)).norm() < 1e-9);
    }

    #[test]
    fn impossible_machines_get_an_explanation() {
        for t in ["s+1", "(s+1)/(s+2)", "0/(s+1)", "1/(s+"] {
            assert!(Source::Formula { text: t.into() }.tf().is_err(), "{t}");
        }
    }
}
