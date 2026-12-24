//! Finds controller gains: by the classic rules of the textbooks, by an optimiser that respects a limit on
//! fragility, and by optimal state feedback.

use crate::controller::{Controller, Digital, Kind, Limits, Pid};
use crate::freq::{self, Margins, margins};
use crate::ident::{Simple, simplify};
use crate::poly;
use crate::ss::{self, Ss};
use crate::tf::Tf;
use nalgebra::{DMatrix, DVector};
use num_complex::Complex64 as C64;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Form {
    P,
    Pi,
    Pd,
    Pid,
}

impl Form {
    pub const ALL: [Form; 4] = [Form::P, Form::Pi, Form::Pd, Form::Pid];

    pub fn name(self) -> &'static str {
        match self {
            Form::P => "P",
            Form::Pi => "PI",
            Form::Pd => "PD",
            Form::Pid => "PID",
        }
    }

    pub fn integral(self) -> bool {
        matches!(self, Form::Pi | Form::Pid)
    }
}

/// The derivative acts up to this many times its corner frequency.
pub const FILTER: f64 = 10.0;

/// The controller that makes the loop cross 0 dB at `wc` with phase margin `pm` (degrees). `ratio` is
/// Ti/Td of a PID. `None` when the form cannot give the phase that is needed.
pub fn at_crossover(plant: &Tf, form: Form, wc: f64, pm: f64, ratio: f64) -> Option<Pid> {
    let p = plant.at(wc);
    let size = p.norm();
    if !(size > 0.0 && size.is_finite()) {
        return None;
    }
    let need = freq::wrap(-180.0 + pm - p.arg().to_degrees()).to_radians();
    let pid = match form {
        Form::P => Pid::new(1.0 / size, 0.0, 0.0, 0.0),
        Form::Pi => {
            if !(-PI / 2.0..=1e-9).contains(&need) {
                return None;
            }
            Pid::new(need.cos() / size, (-wc * need.sin() / size).max(0.0), 0.0, 0.0)
        }
        Form::Pd | Form::Pid => {
            let shape = |td: f64| {
                let s = C64::new(0.0, wc);
                let i = if form == Form::Pid { (s * td * ratio).inv() } else { C64::new(0.0, 0.0) };
                i + 1.0 + s * td / (s * td / FILTER + 1.0)
            };
            // The phase rises with the derivative time up to here.
            let top = ((1.0 + 1.0 / FILTER) / FILTER).sqrt().recip() / wc;
            if need > shape(top).arg() || need < if form == Form::Pd { 0.0 } else { -PI / 2.0 } {
                return None;
            }
            let (mut a, mut b) = ((1e-5 / wc).ln(), top.ln());
            for _ in 0..50 {
                let m = 0.5 * (a + b);
                if shape(m.exp()).arg() < need { a = m } else { b = m }
            }
            let td = a.exp();
            let kp = 1.0 / (size * shape(td).norm());
            let ki = if form == Form::Pid { kp / (td * ratio) } else { 0.0 };
            Pid::new(kp, ki, kp * td, td / FILTER)
        }
    };
    pid.is_finite().then_some(pid)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Goal {
    /// Follow the reference quickly and without swinging.
    Follow,
    /// Hold against loads and pushes.
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wish {
    pub form: Form,
    pub goal: Goal,
    /// Largest allowed peak of the sensitivity: 1.2 is calm, 2.0 is sharp.
    pub ms: f64,
    /// The loop must not cross 0 dB above this frequency (rad/s).
    #[serde(default)]
    pub fastest: Option<f64>,
}

impl Default for Wish {
    fn default() -> Self {
        Wish { form: Form::Pid, goal: Goal::Follow, ms: 1.6, fastest: None }
    }
}

/// Peaks of the sensitivity and of the closed loop on a prepared grid.
struct Grid {
    w: Vec<f64>,
    p: Vec<C64>,
}

impl Grid {
    fn peaks(&self, c: &Tf) -> (f64, f64) {
        let one = C64::new(1.0, 0.0);
        self.w.iter().zip(&self.p).fold((0.0, 0.0), |(s, t), (w, p)| {
            let l = c.at(*w) * p;
            let d = (one + l).inv();
            (f64::max(s, d.norm()), f64::max(t, (l * d).norm()))
        })
    }
}

/// The best controller of a form that stays below the wished fragility. `others` are the loop shaping
/// blocks that are already there.
pub fn optimise(plant: &Tf, others: &Tf, wish: &Wish) -> Result<Pid, String> {
    // Some machines move the wrong way round, a cooler for example. They need negative gains.
    let reversed = || {
        let p = forward(&plant.scaled(-1.0), others, wish)?;
        Ok(Pid { kp: -p.kp, ki: -p.ki, kd: -p.kd, ..p })
    };
    if plant.poles().iter().any(|p| p.re > 1e-9 * p.norm()) {
        // The sign at rest says nothing about an unstable machine.
        return forward(plant, others, wish).or_else(|e| reversed().map_err(|_: String| e));
    }
    if first_sign(&plant.series(others)) < 0.0 { reversed() } else { forward(plant, others, wish) }
}

/// Direction in which the machine moves in the end after a positive input.
fn first_sign(g: &Tf) -> f64 {
    let last = |p: &[f64]| p.iter().rev().find(|c| **c != 0.0).copied().unwrap_or(1.0);
    (last(&g.num) / last(&g.den)).signum()
}

fn forward(plant: &Tf, others: &Tf, wish: &Wish) -> Result<Pid, String> {
    let g = plant.series(others);
    let (lo, hi) = freq::interesting_range(&[&g]);
    // The filter of the derivative acts far above the crossover, and that is where fragility can hide.
    let w = freq::grid(&[&g], lo / 3.0, hi * 100.0, 420);
    let grid = Grid { p: w.iter().map(|w| g.at(*w)).collect(), w };
    // An unstable machine cannot be calmed below a limit that its own poles set.
    let unstable = plant.poles().iter().any(|p| p.re > 0.0);
    let mut best: Option<(f64, [f64; 3], Pid)> = None;
    let mut limit = wish.ms.max(1.02);

    let score = |x: [f64; 3], limit: f64, best: f64| -> Option<(f64, Pid)> {
        if wish.fastest.is_some_and(|f| x[0].exp() > f) {
            return None;
        }
        let pid = at_crossover(&g, wish.form, x[0].exp(), x[1], x[2].exp())?;
        let c = pid.transfer();
        let (ms, mt) = grid.peaks(&c);
        let most_t = if unstable { limit * 1.3 } else { limit };
        if ms > limit || mt > most_t {
            return None;
        }
        let cost = match wish.goal {
            Goal::Hold if wish.form.integral() => 1.0 / pid.ki,
            Goal::Hold => 1.0 / pid.kp,
            Goal::Follow => {
                // Overshoot that a smaller part of the reference can remove does not count against the loop.
                let weights: &[f64] = if wish.form.integral() { &[1.0, 0.5, 0.0] } else { &[1.0] };
                let costs = weights.iter().filter_map(|b| tracking_cost(&g, &Pid { b: *b, ..pid }, x[0].exp(), wish.form.integral()));
                costs.fold(f64::INFINITY, f64::min)
            }
        };
        if !cost.is_finite() || cost >= best {
            return None;
        }
        // The expensive test only for candidates that would win.
        (freq::unstable_closed_loop_poles(&c.series(&g)) == 0).then_some((cost, pid))
    };
    while best.is_none() && limit < 12.0 {
        let ratios: &[f64] = if wish.form == Form::Pid { &[2.5, 4.0, 8.0, 20.0] } else { &[4.0] };
        for wc in freq::log_space(lo, hi, 44) {
            for pm in [25.0, 35.0, 45.0, 55.0, 65.0, 75.0, 85.0] {
                for ratio in ratios {
                    let x = [wc.ln(), pm, ratio.ln()];
                    let top = best.as_ref().map_or(f64::INFINITY, |b| b.0);
                    if let Some((cost, pid)) = score(x, limit, top) {
                        best = Some((cost, x, pid));
                    }
                }
            }
        }
        if best.is_none() {
            if !unstable && limit > 3.0 {
                break;
            }
            limit *= 1.25;
        }
    }
    let (mut cost, mut x, mut pid) = best.ok_or_else(|| {
        let other = if wish.form == Form::Pid { "Try optimal control (LQG) or add blocks to the loop." } else { "Try another form, for example PID." };
        format!("A {} controller cannot hold this machine. {other}", wish.form.name())
    })?;
    let mut step = [0.12, 5.0, 0.35];
    for _ in 0..28 {
        let mut better = false;
        for i in 0..3 {
            for sign in [1.0, -1.0] {
                let mut y = x;
                y[i] += sign * step[i];
                y[1] = y[1].clamp(10.0, 100.0);
                y[2] = y[2].clamp(1.8f64.ln(), 60f64.ln());
                if let Some((c, p)) = score(y, limit, cost) {
                    (cost, x, pid) = (c, y, p);
                    better = true;
                }
            }
        }
        if !better {
            step.iter_mut().for_each(|s| *s *= 0.6);
        }
    }
    if wish.form.integral() && wish.goal == Goal::Follow {
        let cost = |b: f64| tracking_cost(&g, &Pid { b, ..pid }, x[0].exp(), true).unwrap_or(f64::INFINITY);
        pid.b = [1.0, 0.8, 0.6, 0.4, 0.2, 0.0].into_iter().min_by(|a, b| cost(*a).total_cmp(&cost(*b))).unwrap();
    }
    Ok(pid)
}

/// Time weighted error after a step of the reference.
fn tracking_cost(g: &Tf, pid: &Pid, wc: f64, integral: bool) -> Option<f64> {
    let n = 500;
    let h = 24.0 / wc / n as f64;
    let mut body = crate::sim::Body::linear(g, h).ok()?;
    let mut c = Digital::new(Controller::from_pid(*pid).digital(h, Limits::NONE).ok()?);
    let mut y_end = 0.0;
    let mut trace = [0.0; 500];
    for v in &mut trace {
        let y = body.output();
        if !(y.abs() < 1e3) {
            return None;
        }
        *v = y;
        y_end = y;
        body.advance(c.step(1.0, y));
    }
    // Without an integral the end value is what it is, so judge how fast it gets there and how far off.
    let goal = if integral { 1.0 } else { y_end };
    let cost: f64 = trace.iter().enumerate().map(|(i, y)| (i as f64 + 2.0) * h * h * (y - goal).abs()).sum();
    let over = trace.iter().fold(0.0_f64, |m, y| m.max(y - goal));
    Some(cost * (1.0 + 12.0 * (over - 0.02).max(0.0)) + if integral { 0.0 } else { (1.0 - goal).abs() * h * h * 1e4 })
}

/// One line of the comparison of tuning rules.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub name: &'static str,
    pub about: &'static str,
    pub pid: Pid,
    pub margins: Margins,
}

/// All classic rules that apply to this machine.
pub fn rules(plant: &Tf, form: Form) -> Vec<Suggestion> {
    let mut out: Vec<(&'static str, &'static str, Pid)> = Vec::new();
    let std = |k: f64, ti: f64, td: f64| {
        let ki = if ti.is_finite() && ti > 0.0 { k / ti } else { 0.0 };
        Pid::new(k, ki, k * td, td / FILTER)
    };
    let sign = first_sign(plant);
    // The critical gain only exists when more gain leads to swinging.
    if let (true, Some((ku, w))) = (plant.poles().iter().all(|p| p.re <= 1e-9 * p.norm()), freq::critical_gain(&plant.scaled(sign))) {
        let (ku, pu) = (ku * sign, 2.0 * PI / w);
        match form {
            Form::P => out.push(("Ziegler-Nichols, critical gain", "1942. Fast and restless.", std(0.5 * ku, f64::INFINITY, 0.0))),
            Form::Pi => {
                out.push(("Ziegler-Nichols, critical gain", "1942. Fast and restless.", std(0.45 * ku, pu / 1.2, 0.0)));
                out.push(("Tyreus-Luyben", "1992. The calm version of Ziegler-Nichols.", std(ku / 3.2, 2.2 * pu, 0.0)));
            }
            Form::Pid => {
                out.push(("Ziegler-Nichols, critical gain", "1942. Fast and restless.", std(0.6 * ku, pu / 2.0, pu / 8.0)));
                out.push(("Tyreus-Luyben", "1992. The calm version of Ziegler-Nichols.", std(ku / 2.2, 2.2 * pu, pu / 6.3)));
            }
            Form::Pd => {}
        }
    }
    match simplify(plant) {
        Some(Simple::Lag { k, t, l }) if l > 1e-3 * t && k != 0.0 => {
            let a = k * l / t;
            let r = l / t;
            match form {
                Form::P => out.push(("Ziegler-Nichols, step", "1942. From the step response.", std(1.0 / a, f64::INFINITY, 0.0))),
                Form::Pi => {
                    out.push(("Ziegler-Nichols, step", "1942. From the step response.", std(0.9 / a, l / 0.3, 0.0)));
                    out.push(("Cohen-Coon", "1953. For long dead times.", std((0.9 + r / 12.0) / a, l * (30.0 + 3.0 * r) / (9.0 + 20.0 * r), 0.0)));
                    out.push(("Chien-Hrones-Reswick", "1952. Without overshoot.", std(0.35 / a, 1.2 * t, 0.0)));
                    out.push(("SIMC", "Skogestad, 2003. Simple and well balanced.", std(t / (k * 2.0 * l), t.min(8.0 * l), 0.0)));
                    out.push((
                        "AMIGO",
                        "Åström and Hägglund, 2004. Made for robustness.",
                        std(0.15 / k + (0.35 - l * t / (l + t).powi(2)) * t / (k * l), 0.35 * l + 13.0 * l * t * t / (t * t + 12.0 * l * t + 7.0 * l * l), 0.0),
                    ));
                    let slow = t.max(3.0 * l);
                    out.push(("Lambda", "Dahlin, 1968. Very calm, loved by paper mills.", std(t / (k * (slow + l)), t, 0.0)));
                }
                Form::Pid => {
                    out.push(("Ziegler-Nichols, step", "1942. From the step response.", std(1.2 / a, 2.0 * l, 0.5 * l)));
                    out.push((
                        "Cohen-Coon",
                        "1953. For long dead times.",
                        std((4.0 / 3.0 + r / 4.0) / a, l * (32.0 + 6.0 * r) / (13.0 + 8.0 * r), 4.0 * l / (11.0 + 2.0 * r)),
                    ));
                    out.push(("Chien-Hrones-Reswick", "1952. Without overshoot.", std(0.6 / a, t, 0.5 * l)));
                    out.push((
                        "AMIGO",
                        "Åström and Hägglund, 2004. Made for robustness.",
                        std((0.2 + 0.45 * t / l) / k, l * (0.4 * l + 0.8 * t) / (l + 0.1 * t), 0.5 * l * t / (0.3 * l + t)),
                    ));
                    let slow = t.max(l);
                    out.push(("IMC", "Rivera and Morari, 1986. From the model itself.", std((t + l / 2.0) / (k * (slow + l / 2.0)), t + l / 2.0, t * l / (2.0 * t + l))));
                }
                Form::Pd => {}
            }
        }
        Some(Simple::Integrator { k, l }) if l > 0.0 && k != 0.0 => {
            let a = k * l;
            match form {
                Form::P => out.push(("Ziegler-Nichols, step", "1942. From the step response.", std(1.0 / a, f64::INFINITY, 0.0))),
                Form::Pi => {
                    out.push(("Ziegler-Nichols, step", "1942. From the step response.", std(0.9 / a, l / 0.3, 0.0)));
                    out.push(("SIMC", "Skogestad, 2003. Simple and well balanced.", std(0.5 / a, 8.0 * l, 0.0)));
                    out.push(("AMIGO", "Åström and Hägglund, 2004. Made for robustness.", std(0.35 / a, 13.4 * l, 0.0)));
                }
                Form::Pid => {
                    out.push(("Ziegler-Nichols, step", "1942. From the step response.", std(1.2 / a, 2.0 * l, 0.5 * l)));
                    out.push(("AMIGO", "Åström and Hägglund, 2004. Made for robustness.", std(0.45 / a, 8.0 * l, 0.5 * l)));
                }
                Form::Pd => out.push(("Lag cancelled", "The derivative takes out the slowest lag, and half the gain that is possible.", std(0.5 / a, f64::INFINITY, l))),
            }
        }
        _ => {}
    }
    out.into_iter()
        .filter(|(_, _, p)| p.is_finite() && p.kp != 0.0)
        .map(|(name, about, pid)| Suggestion { name, about, margins: margins(&pid.transfer().series(plant)), pid })
        .collect()
}

/// Optimal control in words instead of matrices: three speeds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lqg {
    /// How fast the machine should move, rad/s.
    pub control: f64,
    /// How fast the estimate follows the sensor, rad/s.
    pub estimate: f64,
    /// How fast steady errors disappear, rad/s. 0 for no integral.
    pub integral: f64,
}

pub struct LqgResult {
    pub block: Kind,
    /// Gains of the states and, last, of the integral.
    pub feedback: Vec<f64>,
    pub observer: Vec<f64>,
    pub poles: Vec<C64>,
}

/// State feedback from an observer, both optimal, as one block from the error to the actuator.
///
/// The weights follow from the speeds: a machine with response `P` crosses over where `|P|² = r`.
pub fn lqg(plant: &Tf, want: &Lqg) -> Result<LqgResult, String> {
    let g = plant.pade(2);
    if g.relative_degree() <= 0 {
        return Err("Optimal control needs a machine with more poles than zeros.".into());
    }
    if !(want.control > 0.0 && want.estimate > 0.0 && want.integral >= 0.0) {
        return Err("The speeds have to be larger than zero.".into());
    }
    let s = Ss::from_tf(&g).unwrap();
    let n = s.order();
    let with_integral = want.integral > 0.0;
    let m = n + usize::from(with_integral);
    // States of the machine and the integral of its output.
    let mut a = DMatrix::zeros(m, m);
    a.view_mut((0, 0), (n, n)).copy_from(&s.a);
    let mut b = DVector::zeros(m);
    b.rows_mut(0, n).copy_from(&s.b);
    let mut q = DMatrix::zeros(m, m);
    q.view_mut((0, 0), (n, n)).copy_from(&(&s.c * s.c.transpose()));
    if with_integral {
        for j in 0..n {
            a[(n, j)] = s.c[j];
        }
        q[(n, n)] = want.integral * want.integral;
    }
    let r = g.at(want.control).norm_sqr();
    let k = ss::lqr(&a, &b, &q, r)?;
    let l = ss::kalman(&s.a, &s.c, &(&s.b * s.b.transpose()), g.at(want.estimate).norm_sqr())?;

    // With y = -e: x' = (A - B Kx - L C) x - B ki z - L e, z' = -e, u = -Kx x - ki z
    let kx = k.rows(0, n).into_owned();
    let core = &s.a - &s.b * kx.transpose() - &l * s.c.transpose();
    let mut ac = DMatrix::zeros(m, m);
    ac.view_mut((0, 0), (n, n)).copy_from(&core);
    let mut bc = DVector::zeros(m);
    bc.rows_mut(0, n).copy_from(&(-&l));
    let mut cc = DVector::zeros(m);
    cc.rows_mut(0, n).copy_from(&(-&kx));
    if with_integral {
        for i in 0..n {
            ac[(i, n)] = -s.b[i] * k[n];
        }
        bc[n] = -1.0;
        cc[n] = -k[n];
    }
    let mut c = Ss { a: ac, b: bc, c: cc, d: 0.0 }.to_tf();
    if with_integral {
        // This pole is at zero by construction; rounding must not move it.
        *c.den.last_mut().unwrap() = 0.0;
    }
    // Coefficients that are only rounding would become far away zeros.
    let top = c.num.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    while c.num.len() > 1 && c.num[0].abs() < 1e-11 * top {
        c.num.remove(0);
    }
    let l_open = c.series(&g);
    let poles = poly::roots(&poly::add(&l_open.den, &l_open.num));
    // The design works with an approximated dead time, the machine does not.
    if poles.iter().any(|p| p.re >= 0.0) || freq::unstable_closed_loop_poles(&c.series(plant)) > 0 {
        return Err("The result would not be stable with these speeds. Choose values that lie closer together.".into());
    }
    Ok(LqgResult {
        block: Kind::Custom { num: c.num, den: c.den, label: "LQG".into() },
        feedback: k.iter().copied().collect(),
        observer: l.iter().copied().collect(),
        poles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;
    use crate::plants::MACHINES;
    use crate::sim::{Scenario, natural_duration, simulate_ideal, step_info};

    #[test]
    fn crossover_and_margin_are_hit_exactly() {
        let g = parse("3 exp(-0.02s)/(s(0.2s+1))").unwrap();
        for (form, wc) in [(Form::Pid, 6.0), (Form::Pd, 6.0), (Form::Pi, 1.0)] {
            let pid = at_crossover(&g, form, wc, 50.0, 4.0).unwrap();
            let m = margins(&pid.transfer().series(&g)).phase.unwrap();
            assert!((m.w - wc).abs() < 1e-3 * wc && (m.deg - 50.0).abs() < 0.05, "{form:?} {m:?}");
        }
    }

    #[test]
    fn optimiser_keeps_its_promise() {
        for t in ["1/(s+1)^4", "2 exp(-s)/(5s+1)", "10/(s(s+4))", "1/(s^2+0.4s+4)"] {
            let g = parse(t).unwrap();
            for ms in [1.3, 1.8] {
                for goal in [Goal::Follow, Goal::Hold] {
                    let pid = optimise(&g, &Tf::gain(1.0), &Wish { form: Form::Pid, goal, ms, fastest: None }).unwrap();
                    let m = margins(&pid.transfer().series(&g));
                    assert!(m.stable && m.ms <= ms * 1.02, "{t} {goal:?}: {} instead of {ms}", m.ms);
                }
            }
        }
    }

    #[test]
    fn machines_that_move_the_wrong_way_get_negative_gains() {
        let (a, b) = (parse("2 exp(-0.1s)/(s+1)").unwrap(), parse("-2 exp(-0.1s)/(s+1)").unwrap());
        let tuned = |g| optimise(g, &Tf::gain(1.0), &Wish::default()).unwrap();
        let (p, q) = (tuned(&a), tuned(&b));
        assert_eq!((p.kp, p.ki, p.kd, p.tf), (-q.kp, -q.ki, -q.kd, q.tf));
        assert!(margins(&q.transfer().series(&b)).stable);
        for (x, y) in rules(&a, Form::Pid).iter().zip(&rules(&b, Form::Pid)) {
            assert!(x.margins.stable == y.margins.stable && (x.pid.kp + y.pid.kp).abs() < 1e-9 * x.pid.kp, "{}", x.name);
        }
        let g = parse("-3/(s-1)").unwrap();
        assert!(margins(&tuned(&g).transfer().series(&g)).stable);
    }

    #[test]
    fn classic_rules_stay_stable_with_a_long_dead_time_and_a_high_gain() {
        for t in ["200exp(-0.05s)/(0.1s+1)", "20exp(-s)/(10s+1)"] {
            for r in rules(&parse(t).unwrap(), Form::Pi).iter().filter(|r| r.name != "Cohen-Coon") {
                assert!(r.margins.stable, "{t}: {}", r.name);
            }
        }
    }

    /// The approximated dead time is stable here, the real one is not.
    #[test]
    fn optimal_control_checks_the_real_dead_time() {
        let g = parse("exp(-s)/(s+1)").unwrap();
        assert!(lqg(&g, &Lqg { control: 20.0, estimate: 50.0, integral: 0.5 }).is_err());
        assert!(lqg(&g, &Lqg { control: 0.8, estimate: 2.0, integral: 0.3 }).is_ok());
    }

    #[test]
    fn sharper_is_faster() {
        let g = parse("1/(s+1)^4").unwrap();
        let ki = |ms| optimise(&g, &Tf::gain(1.0), &Wish { form: Form::Pid, goal: Goal::Hold, ms, fastest: None }).unwrap().ki;
        assert!(ki(2.0) > ki(1.4) && ki(1.4) > ki(1.15));
    }

    #[test]
    fn beats_ziegler_nichols() {
        let g = parse("1/(s+1)^3").unwrap();
        let s = Scenario { duration: 25.0, ..Default::default() };
        let run = |p: Pid| step_info(&simulate_ideal(&g, &Controller::from_pid(p), &s).unwrap(), &s).unwrap();
        let ours = run(optimise(&g, &Tf::gain(1.0), &Wish::default()).unwrap());
        let zn = run(rules(&g, Form::Pid)[0].pid);
        assert!(ours.settling.unwrap() < zn.settling.unwrap(), "{ours:?} {zn:?}");
        assert!(ours.overshoot < 10.0 && zn.overshoot > 20.0);
    }

    #[test]
    fn every_machine_can_be_tuned() {
        for m in MACHINES {
            let g = m.tf(&m.defaults());
            let pid = optimise(&g, &Tf::gain(1.0), &Wish::default()).unwrap_or_else(|e| panic!("{}: {e}", m.id));
            let c = Controller::from_pid(pid);
            assert!(margins(&c.transfer().series(&g)).stable, "{}", m.id);
            let s = Scenario { duration: natural_duration(&g, &c), ..Default::default() };
            let t = simulate_ideal(&g, &c, &s).unwrap();
            assert!((t.y.last().unwrap() - 1.0).abs() < 0.1, "{}: ends at {}", m.id, t.y.last().unwrap());
        }
    }

    #[test]
    fn classic_rules_give_their_textbook_numbers() {
        // Critical gain 8, period 3.6276.
        let r = rules(&parse("1/(s+1)^3").unwrap(), Form::Pid);
        let zn = &r[0].pid;
        assert!((zn.kp - 4.8).abs() < 1e-3 && (zn.ti() - 1.8138).abs() < 1e-3 && (zn.td() - 0.45345).abs() < 1e-3, "{zn:?}");
        let r = rules(&parse("2 exp(-s)/(4s+1)").unwrap(), Form::Pi);
        let simc = r.iter().find(|s| s.name == "SIMC").unwrap().pid;
        assert!((simc.kp - 1.0).abs() < 0.01 && (simc.ti() - 4.0).abs() < 0.03, "{simc:?}");
    }

    #[test]
    fn optimal_control_has_the_promised_speed() {
        for t in ["1/s^2", "10/(s(s+2))", "1/(s^2-4)", "5/(s^2+0.2s+9)"] {
            let g = parse(t).unwrap();
            let r = lqg(&g, &Lqg { control: 5.0, estimate: 25.0, integral: 1.0 }).unwrap();
            let l = r.block.transfer().series(&g);
            let m = margins(&l);
            assert!(m.stable && l.integrators() >= 1, "{t}");
            // Next to its own resonance the last machine follows a little less for a moment, but the loop is as fast.
            let b = if t.starts_with("5/") { m.crossover().unwrap() } else { m.bandwidth.unwrap() };
            assert!(b > 2.0 && b < 25.0, "{t}: {b}");
        }
    }
}
