//! From measurement to model: fits transfer functions to recorded input and output.
//!
//! The gain, the zeros and the offset enter the response linearly and are solved for exactly at every
//! trial. Only the time constants and the dead time have to be searched, which makes the search short
//! and keeps it from getting lost.

use crate::poly;
use crate::ss::Ss;
use crate::tf::Tf;
use nalgebra::{DMatrix, DVector};
use num_complex::Complex64 as C64;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

/// A measurement with a fixed sample time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub dt: f64,
    pub u: Vec<f64>,
    pub y: Vec<f64>,
    /// Reference, empty for open loop tests.
    #[serde(default)]
    pub r: Vec<f64>,
    /// Where it comes from.
    #[serde(default)]
    pub origin: Origin,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Origin {
    /// Nobody knows, as in older projects.
    #[default]
    Unknown,
    /// Measured with this kind of machine selected.
    Machine(String),
    /// From a file: name and unit of input and output, as far as its header tells.
    File { input: String, input_unit: String, output: String, output_unit: String },
}

impl Record {
    /// `true` when the numbers can be used. A file from somewhere else may hold anything.
    pub fn is_sound(&self) -> bool {
        let n = self.y.len();
        let good = |v: &[f64]| v.iter().all(|x| x.abs() < 1e30);
        self.dt > 1e-12 && self.dt < 1e12 && self.u.len() == n && (self.r.is_empty() || self.r.len() == n) && good(&self.u) && good(&self.y) && good(&self.r)
    }

    pub fn len(&self) -> usize {
        self.y.len()
    }

    pub fn is_empty(&self) -> bool {
        self.y.is_empty()
    }

    pub fn duration(&self) -> f64 {
        self.dt * self.len().saturating_sub(1) as f64
    }

    /// From samples at any times. Values are held until the next sample, like an actuator does.
    pub fn from_samples(name: &str, t: &[f64], u: &[f64], y: &[f64], r: &[f64]) -> Result<Record, String> {
        let n = t.len();
        if n < 8 || u.len() != n || y.len() != n {
            return Err("At least 8 rows with time, input and output are needed.".into());
        }
        let mut steps: Vec<f64> = t.windows(2).map(|q| q[1] - q[0]).collect();
        if steps.iter().any(|d| !(*d >= 0.0)) {
            return Err("The time column has to count upwards.".into());
        }
        steps.sort_by(f64::total_cmp);
        let dt = steps[steps.len() / 2];
        if dt <= 0.0 {
            return Err("The time column does not move on.".into());
        }
        let even = steps[0] > 0.98 * dt && steps[steps.len() - 1] < 1.02 * dt;
        if even {
            let dt = (t[n - 1] - t[0]) / (n - 1) as f64;
            return Ok(Record { name: name.into(), dt, u: u.to_vec(), y: y.to_vec(), r: r.to_vec(), origin: Origin::Unknown });
        }
        let count = (((t[n - 1] - t[0]) / dt).round() as usize + 1).min(2_000_000);
        let mut out = Record { name: name.into(), dt, ..Default::default() };
        let mut j = 0;
        for i in 0..count {
            let x = t[0] + i as f64 * dt;
            while j + 1 < n && t[j + 1] <= x {
                j += 1;
            }
            let span = if j + 1 < n { t[j + 1] - t[j] } else { 0.0 };
            let f = if span > 0.0 { ((x - t[j]) / span).clamp(0.0, 1.0) } else { 0.0 };
            out.u.push(u[j]);
            out.y.push(if j + 1 < n { y[j] + f * (y[j + 1] - y[j]) } else { y[j] });
            if r.len() == n {
                out.r.push(r[j]);
            }
        }
        Ok(out)
    }

    /// The part between two times, starting again at zero.
    pub fn cut(&self, from: f64, to: f64) -> Record {
        let a = ((from / self.dt).round().max(0.0) as usize).min(self.len());
        let b = ((to / self.dt).round().max(0.0) as usize + 1).clamp(a, self.len());
        let part = |v: &Vec<f64>| if v.len() == self.len() { v[a..b].to_vec() } else { vec![] };
        Record { name: self.name.clone(), dt: self.dt, u: part(&self.u), y: part(&self.y), r: part(&self.r), origin: self.origin.clone() }
    }

    /// Fewer samples for a quick fit: the input averaged, the output taken as it is.
    fn thinned(&self, most: usize) -> Record {
        let k = self.len().div_ceil(most);
        if k <= 1 {
            return self.clone();
        }
        let n = self.len() / k;
        Record {
            name: self.name.clone(),
            dt: self.dt * k as f64,
            u: (0..n).map(|i| self.u[i * k..(i + 1) * k].iter().sum::<f64>() / k as f64).collect(),
            y: (0..n).map(|i| self.y[i * k]).collect(),
            r: vec![],
            origin: Origin::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Model {
    First,
    IntegratorLag,
    Second,
    SecondZero,
    IntegratorSecond,
    Third,
}

impl Model {
    pub const ALL: [Model; 6] =
        [Model::First, Model::IntegratorLag, Model::Second, Model::SecondZero, Model::IntegratorSecond, Model::Third];

    pub fn name(self) -> &'static str {
        match self {
            Model::First => "First order",
            Model::IntegratorLag => "Integrator with lag",
            Model::Second => "Second order",
            Model::SecondZero => "Second order with zero",
            Model::IntegratorSecond => "Integrator, second order",
            Model::Third => "Third order",
        }
    }

    pub fn formula(self) -> &'static str {
        match self {
            Model::First => "K / (Ts + 1)",
            Model::IntegratorLag => "K / (s(Ts + 1))",
            Model::Second => "K / (s²/ω² + 2ζs/ω + 1)",
            Model::SecondZero => "K(T₀s + 1) / (s²/ω² + 2ζs/ω + 1)",
            Model::IntegratorSecond => "K / (s(s²/ω² + 2ζs/ω + 1))",
            Model::Third => "K / ((Ts + 1)(s²/ω² + 2ζs/ω + 1))",
        }
    }

    /// Fits only count as better when they are clearly better, so simple models come first.
    fn complexity(self) -> usize {
        match self {
            Model::First | Model::IntegratorLag => 1,
            Model::Second => 2,
            Model::SecondZero | Model::IntegratorSecond | Model::Third => 3,
        }
    }

    fn zeros(self) -> usize {
        usize::from(self == Model::SecondZero)
    }

    fn integrates(self) -> bool {
        matches!(self, Model::IntegratorLag | Model::IntegratorSecond)
    }

    /// Denominator with constant term 1 (or an integrator) from the logarithms of the parameters.
    fn den(self, p: &[f64]) -> Vec<f64> {
        let quad = |w: f64, z: f64| {
            let (w, z) = (w.exp(), z.exp());
            vec![1.0 / (w * w), 2.0 * z / w, 1.0]
        };
        match self {
            Model::First => vec![p[0].exp(), 1.0],
            Model::IntegratorLag => vec![p[0].exp(), 1.0, 0.0],
            Model::Second | Model::SecondZero => quad(p[0], p[1]),
            Model::IntegratorSecond => poly::mul(&quad(p[0], p[1]), &[1.0, 0.0]),
            Model::Third => poly::mul(&quad(p[0], p[1]), &[p[2].exp(), 1.0]),
        }
    }

    fn names(self) -> &'static [&'static str] {
        match self {
            Model::First | Model::IntegratorLag => &["T"],
            Model::Second | Model::SecondZero | Model::IntegratorSecond => &["ω", "ζ"],
            Model::Third => &["ω", "ζ", "T"],
        }
    }

    fn starts(self, total: f64, dt: f64) -> Vec<Vec<f64>> {
        let times = |n: usize| crate::freq::log_space(dt * 0.7, total * 4.0, n);
        match self {
            Model::First | Model::IntegratorLag => times(14).iter().map(|t| vec![t.ln()]).collect(),
            _ => {
                let mut out = Vec::new();
                for t in times(12) {
                    for z in [0.05_f64, 0.25, 0.7, 1.6] {
                        match self {
                            Model::Third => {
                                for f in [0.2, 1.5] {
                                    out.push(vec![(1.0 / t).ln(), z.ln(), (t * f).ln()]);
                                }
                            }
                            _ => out.push(vec![(1.0 / t).ln(), z.ln()]),
                        }
                    }
                }
                out
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Value {
    pub name: String,
    pub value: f64,
    /// One standard deviation as a part of the value (or in seconds for the dead time).
    pub doubt: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fit {
    pub model: Model,
    pub tf: Tf,
    /// 100 % is perfect, 0 % is no better than a flat line.
    pub percent: f64,
    pub values: Vec<Value>,
    /// Offset of the output, and the input that belongs to it.
    pub y0: f64,
    pub u0: f64,
    /// Constant load the fit found, in units of the input. Only for models that integrate.
    pub bias: f64,
    pub recommended: bool,
}

/// Input before the test started, as far as it can be known: either what the first sample says, or zero
/// for a recording that starts with the step already on.
fn rest_inputs(u: &[f64]) -> Vec<f64> {
    let constant = u.iter().all(|x| (x - u[0]).abs() <= 1e-12 * u[0].abs());
    if constant || u[0] == 0.0 { vec![0.0] } else { vec![u[0], 0.0] }
}

/// Points for the search, and for the last improvements.
const QUICK: usize = 1200;
const EXACT: usize = 30_000;

struct Trial {
    columns: Vec<Vec<f64>>,
    coeff: Vec<f64>,
    cost: f64,
}

/// Response of `num/den` with a dead time to the recorded input.
fn respond(num: &[f64], den: &[f64], u: &[f64], u0: f64, dt: f64, delay: f64) -> Option<Vec<f64>> {
    let mut m = Ss::from_tf(&Tf::new(num, den))?.sampled(dt);
    let whole = (delay / dt).floor();
    let part = delay / dt - whole;
    let whole = whole as usize;
    let at = |i: usize, back: usize| if i >= back { u[i - back] - u0 } else { 0.0 };
    let mut out = Vec::with_capacity(u.len());
    for i in 0..u.len() {
        let y = m.output(0.0);
        if !y.is_finite() {
            return None;
        }
        out.push(y);
        m.advance((1.0 - part) * at(i, whole) + part * at(i, whole + 1));
    }
    Some(out)
}

fn try_out(model: Model, p: &[f64], delay: f64, rec: &Record, u0: f64) -> Option<Trial> {
    let den = model.den(p);
    if den.iter().any(|c| !c.is_finite()) {
        return None;
    }
    let n = rec.len();
    let mut columns = vec![vec![1.0; n]];
    for z in 0..=model.zeros() {
        let mut num = vec![1.0];
        num.resize(z + 1, 0.0);
        columns.push(respond(&num, &den, &rec.u, u0, rec.dt, delay)?);
    }
    if model.integrates() {
        columns.push(respond(&[1.0], &den, &vec![1.0; n], 0.0, rec.dt, 0.0)?);
    }
    let n_all = columns.len();
    let sizes: Vec<f64> = columns.iter().map(|c| c.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-300)).collect();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let solve = |k: usize| -> Option<Vec<f64>> {
        let ata = DMatrix::from_fn(k, k, |i, j| dot(&columns[i], &columns[j]) / (sizes[i] * sizes[j]) + if i == j { 1e-12 } else { 0.0 });
        let aty = DVector::from_fn(k, |i, _| dot(&columns[i], &rec.y) / sizes[i]);
        let x = ata.cholesky()?.solve(&aty);
        Some((0..n_all).map(|i| if i < k { x[i] / sizes[i] } else { 0.0 }).collect())
    };
    let mut coeff = solve(n_all)?;
    if model.integrates() {
        // A load that cancels the input is no load, but a trick: a huge gain that works for one
        // moment and then nothing. It follows almost every curve and is always wrong.
        let most = 0.8 * rec.u.iter().map(|u| (u - u0).abs()).fold(0.0, f64::max);
        if (coeff[n_all - 1] / coeff[1]).abs() > most {
            coeff = solve(n_all - 1)?;
        }
    }
    let k = n_all;
    let cost = (0..n)
        .map(|i| {
            let y: f64 = (0..k).map(|j| coeff[j] * columns[j][i]).sum();
            (rec.y[i] - y).powi(2)
        })
        .sum::<f64>();
    cost.is_finite().then_some(Trial { columns, coeff, cost })
}

/// Nelder and Mead's simplex search.
pub fn minimise(start: &[f64], size: &[f64], most: usize, mut f: impl FnMut(&[f64]) -> f64) -> (Vec<f64>, f64) {
    let n = start.len();
    let mut s: Vec<(Vec<f64>, f64)> = Vec::with_capacity(n + 1);
    let v = f(start);
    s.push((start.to_vec(), v));
    for i in 0..n {
        let mut p = start.to_vec();
        p[i] += size[i];
        let v = f(&p);
        s.push((p, v));
    }
    let mut used = n + 1;
    while used < most {
        s.sort_by(|a, b| a.1.total_cmp(&b.1));
        let spread = (s[n].1 - s[0].1).abs();
        if spread <= 1e-13 * s[0].1.abs() + 1e-300 {
            break;
        }
        let centre: Vec<f64> = (0..n).map(|i| s[..n].iter().map(|p| p.0[i]).sum::<f64>() / n as f64).collect();
        let along = |t: f64, worst: &[f64]| -> Vec<f64> { (0..n).map(|i| centre[i] + t * (worst[i] - centre[i])).collect() };
        let p = along(-1.0, &s[n].0);
        let v = f(&p);
        used += 1;
        if v < s[0].1 {
            let q = along(-2.0, &s[n].0);
            let w = f(&q);
            used += 1;
            s[n] = if w < v { (q, w) } else { (p, v) };
        } else if v < s[n - 1].1 {
            s[n] = (p, v);
        } else {
            let q = along(if v < s[n].1 { -0.5 } else { 0.5 }, &s[n].0);
            let w = f(&q);
            used += 1;
            if w < v.min(s[n].1) {
                s[n] = (q, w);
            } else {
                let best = s[0].0.clone();
                for e in s.iter_mut().skip(1) {
                    for i in 0..n {
                        e.0[i] = best[i] + 0.5 * (e.0[i] - best[i]);
                    }
                    e.1 = f(&e.0);
                    used += 1;
                }
            }
        }
    }
    s.sort_by(|a, b| a.1.total_cmp(&b.1));
    s.swap_remove(0)
}

pub fn fit(record: &Record, model: Model) -> Option<Fit> {
    if record.len() < 12 || !record.is_sound() {
        return None;
    }
    let tries = rest_inputs(&record.u).into_iter().filter_map(|u0| fit_from(record, model, u0));
    // Only a clear advantage speaks against what the first sample says.
    tries.reduce(|a, b| if 100.0 - b.percent < 0.8 * (100.0 - a.percent) { b } else { a })
}

/// Total square of the output around its mean, the measure for a fit.
fn flatness(y: &[f64]) -> f64 {
    let mean = y.iter().sum::<f64>() / y.len() as f64;
    y.iter().map(|y| (y - mean).powi(2)).sum()
}

fn fit_from(record: &Record, model: Model, u0: f64) -> Option<Fit> {
    let mut rec = record.thinned(QUICK);
    let mut flat = flatness(&rec.y);
    if flat <= 0.0 || rec.u.iter().all(|u| *u == u0) {
        return None;
    }
    let total = rec.duration();
    let most_delay = 0.45 * total;
    let cost_on = |rec: &Record, flat: f64, p: &[f64]| {
        let (delay, rest) = p.split_last().unwrap();
        let d = delay * total;
        // Outside of the range the cost keeps rising, so the search finds its way back.
        let outside = (-d).max(d - most_delay).max(0.0) / total;
        let c = try_out(model, rest, d.clamp(0.0, most_delay), rec, u0).map_or(f64::INFINITY, |t| t.cost);
        c * (1.0 + 20.0 * outside) + flat * outside
    };
    let cost = |p: &[f64]| cost_on(&rec, flat, p);
    let coarse = rec.thinned(300);
    let mut starts: Vec<(Vec<f64>, f64)> = Vec::new();
    for s in model.starts(total, rec.dt) {
        for d in [0.0, 0.01, 0.04, 0.12, 0.3] {
            let c = try_out(model, &s, d * total, &coarse, u0).map_or(f64::INFINITY, |t| t.cost);
            let mut p = s.clone();
            p.push(d);
            starts.push((p, c));
        }
    }
    starts.sort_by(|a, b| a.1.total_cmp(&b.1));
    let size: Vec<f64> = (0..starts[0].0.len()).map(|i| if i + 1 == starts[0].0.len() { 0.02 } else { 0.3 }).collect();
    let (mut best, _) = starts
        .iter()
        .step_by(3)
        .take(4)
        .map(|(p, _)| {
            let (p, _) = minimise(p, &size, 160, cost);
            let small: Vec<f64> = size.iter().map(|s| s * 0.05).collect();
            minimise(&p, &small, 160, cost)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    // A long recording was thinned so much that a short dead time and a short lag look the same.
    // With more and more of its samples they come apart.
    let mut most = QUICK;
    while record.len().div_ceil(most) > 1 && most < EXACT {
        most = (most * 5).min(EXACT);
        let step = rec.dt / total;
        rec = record.thinned(most);
        flat = flatness(&rec.y);
        let size: Vec<f64> = size.iter().enumerate().map(|(i, s)| if i + 1 == size.len() { 0.7 * step } else { *s }).collect();
        // Sideways along the valley where lag and dead time replace each other, and then to its floor.
        for part in [1.0, 0.15] {
            let size: Vec<f64> = size.iter().map(|s| s * part).collect();
            best = minimise(&best, &size, 90, |p| cost_on(&rec, flat, p)).0;
        }
    }
    let (delay, rest) = best.split_last()?;
    let delay = (delay * total).clamp(0.0, most_delay);
    let trial = try_out(model, rest, delay, &rec, u0)?;

    // y = y0 + b0·x + b1·x'
    let mut num: Vec<f64> = trial.coeff[1..=1 + model.zeros()].to_vec();
    num.reverse();
    let k = trial.coeff[1];
    let tf = Tf::with_delay(&num, &model.den(rest), if delay < 0.02 * rec.dt { 0.0 } else { delay });
    if !tf.is_valid() || k == 0.0 {
        return None;
    }
    let bias = if model.integrates() { trial.coeff.last().unwrap() / k } else { 0.0 };

    let mut values = vec![Value { name: "K".into(), value: k, doubt: 0.0 }];
    for (n, p) in model.names().iter().zip(rest) {
        values.push(Value { name: n.to_string(), value: p.exp(), doubt: 0.0 });
    }
    values.push(Value { name: "L".into(), value: delay, doubt: 0.0 });
    for (v, d) in values.iter_mut().zip(doubts(model, rest, delay, &rec, u0, &trial)) {
        v.doubt = d;
    }
    Some(Fit {
        model,
        tf,
        percent: 100.0 * (1.0 - (trial.cost / flat).sqrt()),
        values,
        y0: trial.coeff[0],
        u0,
        bias,
        recommended: false,
    })
}

/// Standard deviations from the slope of the response along each parameter.
fn doubts(model: Model, p: &[f64], delay: f64, rec: &Record, u0: f64, trial: &Trial) -> Vec<f64> {
    let n = rec.len();
    let sum = |t: &Trial, coeff: &[f64]| -> Vec<f64> {
        (0..n).map(|i| t.columns.iter().zip(coeff).map(|(c, a)| a * c[i]).sum()).collect()
    };
    let base = sum(trial, &trial.coeff);
    let mut slopes: Vec<Vec<f64>> = vec![trial.columns[1].iter().map(|x| x * trial.coeff[1]).collect()];
    for i in 0..=p.len() {
        let mut q = p.to_vec();
        let mut d = delay;
        let h = if i < p.len() { 1e-4 } else { 0.2 * rec.dt };
        if i < p.len() { q[i] += h } else { d += h }
        match try_out(model, &q, d, rec, u0) {
            Some(t) => slopes.push(sum(&t, &trial.coeff).iter().zip(&base).map(|(a, b)| (a - b) / h).collect()),
            None => return vec![0.0; p.len() + 2],
        }
    }
    slopes.push(trial.columns[0].clone());
    let k = slopes.len();
    let size: Vec<f64> = slopes.iter().map(|s| s.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-300)).collect();
    let jtj = DMatrix::from_fn(k, k, |i, j| {
        slopes[i].iter().zip(&slopes[j]).map(|(a, b)| a * b).sum::<f64>() / (size[i] * size[j]) + if i == j { 1e-12 } else { 0.0 }
    });
    let var = trial.cost / (n - k.min(n - 1)) as f64;
    match jtj.try_inverse() {
        Some(inv) => (0..k - 1).map(|i| (var * inv[(i, i)]).max(0.0).sqrt() / size[i]).collect(),
        None => vec![0.0; k - 1],
    }
}

/// Fits all models and marks the simplest one that is about as good as the best.
pub fn fit_all(record: &Record) -> Vec<Fit> {
    let mut fits: Vec<Fit> = Model::ALL.iter().filter_map(|m| fit(record, *m)).collect();
    recommend(&mut fits);
    fits
}

pub fn recommend(fits: &mut [Fit]) {
    let best = fits.iter().map(|f| f.percent).fold(f64::NEG_INFINITY, f64::max);
    let good = |f: &Fit| 100.0 - f.percent <= 1.06 * (100.0 - best) + 0.25;
    fits.sort_by(|a, b| a.model.complexity().cmp(&b.model.complexity()).then(b.percent.total_cmp(&a.percent)));
    fits.iter_mut().for_each(|f| f.recommended = false);
    if let Some(f) = fits.iter_mut().find(|f| good(f)) {
        f.recommended = true;
    }
}

/// What a model says the output should have been.
pub fn replay(fit: &Fit, record: &Record) -> Vec<f64> {
    let g = &fit.tf;
    let y = respond(&g.num, &g.den, &record.u, fit.u0, record.dt, g.delay);
    // The load was there all the time, so it does not wait for the dead time.
    let at_rest = g.num.last().copied().unwrap_or(0.0);
    let drift = if fit.bias == 0.0 { None } else { respond(&[at_rest * fit.bias], &g.den, &vec![1.0; record.len()], 0.0, record.dt, 0.0) };
    let drift = drift.unwrap_or_else(|| vec![0.0; record.len()]);
    y.unwrap_or_default().iter().zip(drift).map(|(y, d)| y + d + fit.y0).collect()
}

/// A simple stand-in, `K e^(-Ls)/(Ts+1)` or `K e^(-Ls)/s`, for the classic tuning rules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Simple {
    Lag { k: f64, t: f64, l: f64 },
    Integrator { k: f64, l: f64 },
}

pub fn simplify(g: &Tf) -> Option<Simple> {
    let poles = g.poles();
    let integrators = g.integrators();
    if integrators > 1 || poles.iter().any(|p| p.re > 0.0 || (p.re == 0.0 && p.im != 0.0)) || g.is_zero() {
        return None;
    }
    let slowest = poles.iter().filter(|p| p.re < 0.0).map(|p| -1.0 / p.re).fold(0.0, f64::max);
    if integrators == 1 {
        // The response ends as a straight line that starts late by L.
        let k = poly::eval_real(&g.num, 0.0) / g.den[g.den.len() - 2];
        let lags: f64 = poles.iter().filter(|p| p.norm() > 0.0).map(|p| -(C64::new(1.0, 0.0) / p).re).sum();
        let leads: f64 = g.zeros().iter().map(|z| -(C64::new(1.0, 0.0) / z).re).sum();
        return Some(Simple::Integrator { k, l: (g.delay + lags - leads).max(0.0) });
    }
    let duration = 8.0 * slowest + 2.0 * g.delay;
    let t = crate::sim::step_response(g, duration, 1000).ok()?;
    let rec = Record { dt: duration / 1000.0, u: t.u, y: t.y, ..Default::default() };
    let f = fit(&rec, Model::First)?;
    Some(Simple::Lag { k: f.tf.num[0], t: f.tf.den[0], l: f.tf.delay })
}

/// Limit cycle of a relay test: critical gain and period (Åström and Hägglund).
pub fn relay(record: &Record) -> Option<(f64, f64)> {
    let n = record.len();
    if n < 12 || !record.is_sound() {
        return None;
    }
    let half = &record.u[n / 3..];
    let (lo, hi) = half.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), u| (a.min(*u), b.max(*u)));
    let middle = (lo + hi) / 2.0;
    if hi <= lo {
        return None;
    }
    let ups: Vec<usize> = (n / 3 + 1..n).filter(|i| record.u[i - 1] < middle && record.u[*i] >= middle).collect();
    if ups.len() < 3 {
        return None;
    }
    let (first, last) = (ups[0], ups[ups.len() - 1]);
    let period = (last - first) as f64 * record.dt / (ups.len() - 1) as f64;
    // First harmonic of input and output over whole periods.
    let harmonic = |v: &[f64]| {
        (first..last)
            .map(|i| C64::from_polar(v[i], -TAU * (i - first) as f64 * record.dt / period))
            .sum::<C64>()
            .norm()
    };
    let (u, y) = (harmonic(&record.u), harmonic(&record.y));
    (y > 0.0).then_some((u / y, period))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub w: f64,
    pub value: C64,
    /// 1 where the output is explained by the input, 0 where it is only noise.
    pub coherence: f64,
}

/// Frequency response straight from the data, without any model (Welch).
pub fn spectrum(record: &Record) -> Vec<Measured> {
    let n = record.len();
    if n < 64 || !record.is_sound() {
        return vec![];
    }
    let size = (n / 5).next_power_of_two().clamp(32, 1 << 16).min(n.next_power_of_two() / 2);
    let window: Vec<f64> = (0..size).map(|i| 0.5 - 0.5 * (TAU * i as f64 / size as f64).cos()).collect();
    let half = size / 2;
    let (mut suu, mut syy) = (vec![0.0; half], vec![0.0; half]);
    let mut syu = vec![C64::new(0.0, 0.0); half];
    let mut count = 0;
    let mut start = 0;
    while start + size <= n {
        let part = |v: &[f64]| -> Vec<C64> {
            let v = &v[start..start + size];
            let mean = v.iter().sum::<f64>() / size as f64;
            let mut z: Vec<C64> = v.iter().zip(&window).map(|(x, w)| C64::new((x - mean) * w, 0.0)).collect();
            fft(&mut z);
            z
        };
        let (u, y) = (part(&record.u), part(&record.y));
        for i in 0..half {
            suu[i] += u[i].norm_sqr();
            syy[i] += y[i].norm_sqr();
            syu[i] += y[i] * u[i].conj();
        }
        count += 1;
        start += (size / 4).max(1);
    }
    if count < 2 {
        return vec![];
    }
    let strongest = suu.iter().copied().fold(0.0, f64::max);
    let dw = TAU / (size as f64 * record.dt);
    // Neighbours are joined so that the points are evenly spread on a logarithmic axis.
    let mut out = Vec::new();
    let mut i = 2;
    while i < half {
        let j = ((i as f64 * 1.08) as usize).max(i + 1).min(half);
        let (a, b, c) = (
            suu[i..j].iter().sum::<f64>(),
            syy[i..j].iter().sum::<f64>(),
            syu[i..j].iter().sum::<C64>(),
        );
        if a > 1e-7 * strongest * (j - i) as f64 && b > 0.0 {
            let w = dw * (i + j - 1) as f64 / 2.0;
            // The input is held between the samples, which looks like half a sample of delay.
            let hold = C64::from_polar(1.0, w * record.dt / 2.0) / sinc(w * record.dt / 2.0);
            out.push(Measured { w, value: c / a * hold, coherence: (c.norm_sqr() / (a * b)).min(1.0) });
        }
        i = j;
    }
    out
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 { 1.0 } else { x.sin() / x }
}

/// Fast Fourier transform, length a power of two.
pub fn fft(a: &mut [C64]) {
    let n = a.len();
    debug_assert!(n.is_power_of_two());
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            a.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let turn: Vec<C64> = (0..len / 2).map(|k| C64::from_polar(1.0, -2.0 * PI * k as f64 / len as f64)).collect();
        for chunk in a.chunks_mut(len) {
            for k in 0..len / 2 {
                let (x, y) = (chunk[k], chunk[k + len / 2] * turn[k]);
                chunk[k] = x + y;
                chunk[k + len / 2] = x - y;
            }
        }
        len *= 2;
    }
}

/// Columns of a text file with numbers. Finds out by itself what separates the columns and whether the
/// decimal sign is a comma.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub names: Vec<String>,
    pub columns: Vec<Vec<f64>>,
}

/// The cells of one line. A separator between quotes belongs to the cell.
fn cells(line: &str, sep: char) -> Vec<&str> {
    let bare = |s: &str| -> std::ops::Range<usize> {
        let t = s.trim();
        let from = s.len() - s.trim_start().len();
        if t.len() > 1 && t.starts_with('"') && t.ends_with('"') { from + 1..from + t.len() - 1 } else { from..from + t.len() }
    };
    let mut quoted = false;
    let ends = move |c: char| {
        quoted ^= c == '"';
        !quoted && if sep == ' ' { c.is_whitespace() } else { c == sep }
    };
    let mut out: Vec<&str> = line.split(ends).map(|s| &s[bare(s)]).collect();
    if sep == ' ' {
        out.retain(|s| !s.is_empty());
    } else if out.last().is_some_and(|s| s.is_empty()) {
        // Some programs end every line with a separator.
        out.pop();
    }
    out
}

fn cell_number(s: &str) -> Option<f64> {
    // A cell never holds the separator, so a comma can only be a decimal sign.
    let x: Option<f64> = if s.contains(',') { s.replace(',', ".").parse().ok() } else { s.parse().ok() };
    x.filter(|x| x.is_finite())
}

/// Numbers of a line, when it holds nothing else.
fn row(line: &str, sep: char) -> Option<Vec<f64>> {
    let v: Option<Vec<f64>> = cells(line, sep).into_iter().map(cell_number).collect();
    v.filter(|v| v.len() > 1)
}

pub fn read_table(text: &str) -> Result<Table, String> {
    let useful = |l: &&str| !l.is_empty() && !l.starts_with(['#', '%']);
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(useful).collect();
    if lines.is_empty() {
        return Err("The file is empty.".into());
    }
    // The separator is the one that turns most lines into the same number of numbers.
    let sample = &lines[..lines.len().min(400)];
    let mut best = (0, ',', 0);
    for sep in [';', '\t', ',', ' '] {
        let widths: Vec<usize> = sample.iter().filter_map(|l| row(l, sep)).map(|r| r.len()).collect();
        for w in &widths {
            let count = widths.iter().filter(|x| *x == w).count();
            if count > best.0 {
                best = (count, sep, *w);
            }
        }
    }
    let (_, sep, width) = best;
    let first = lines.iter().position(|l| row(l, sep).is_some_and(|r| r.len() == width)).unwrap_or(0);
    // Above the numbers there may be a title, the names, and a line with the units.
    let names = lines[..first].iter().map(|l| cells(l, sep)).find(|c| c.len() == width);
    let names = names.map_or_else(|| (1..=width).map(|i| format!("Column {i}")).collect(), |c| c.into_iter().map(String::from).collect());
    let mut columns = vec![Vec::with_capacity(lines.len()); width];
    let mut skipped = 0;
    for l in &lines[first..] {
        match row(l, sep).filter(|r| r.len() == width) {
            Some(r) => columns.iter_mut().zip(r).for_each(|(c, v)| c.push(v)),
            None => skipped += 1,
        }
    }
    let good = columns.first().map_or(0, Vec::len);
    if good < 8 || skipped > good {
        return Err("No table of numbers was found in this file. One row per sample is expected, for example time, input, output.".into());
    }
    Ok(Table { names, columns })
}

/// Splits "Temperature (°C)", "speed [rad/s]" or "Voltage / V" into a name and a unit.
pub fn name_and_unit(header: &str) -> (String, String) {
    let h = header.trim();
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some((name, rest)) = h.split_once(open)
            && let Some((unit, _)) = rest.split_once(close)
            && !name.trim().is_empty()
        {
            return (name.trim().into(), unit.trim().into());
        }
    }
    match h.split_once(" / ") {
        Some((name, unit)) => (name.trim().into(), unit.trim().into()),
        None => (h.into(), String::new()),
    }
}

impl Table {
    /// Best guess which columns are time, input, output and reference.
    pub fn guess(&self) -> (Option<usize>, usize, usize, Option<usize>) {
        let fits = |i: usize, words: &[&str]| {
            let n = self.names[i].to_lowercase();
            // Short words have to stand alone.
            let alone = |w: &str| n.strip_prefix(w).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric));
            words.iter().any(|w| if w.len() <= 2 { alone(w) } else { n.contains(w) })
        };
        let find = |words: &[&str], taken: &[Option<usize>]| (0..self.names.len()).find(|i| !taken.contains(&Some(*i)) && fits(*i, words));
        let rising = |i: usize| self.columns[i].windows(2).all(|q| q[1] >= q[0]) && self.columns[i].last() > self.columns[i].first();
        let time = (0..self.names.len()).find(|i| fits(*i, &["t", "time", "zeit", "sec", "ms", "us", "millis", "micros"]) && rising(*i));
        let time = time.or_else(|| rising(0).then_some(0).filter(|_| self.columns.len() > 2));
        let r = find(&["r", "ref", "setpoint", "target", "sp", "soll"], &[time]);
        let u = find(&["u", "input", "pwm", "duty", "volt", "power", "torque", "force", "cmd", "command", "actuator", "eingang", "stell"], &[time, r]);
        let y = find(&["y", "output", "speed", "pos", "angle", "temp", "level", "meas", "rpm", "ist", "ausgang"], &[time, r, u]);
        let mut rest = (0..self.columns.len()).filter(|i| Some(*i) != time && Some(*i) != r && Some(*i) != u && Some(*i) != y);
        let u = u.or_else(|| rest.next()).unwrap_or(0);
        let y = y.or_else(|| rest.next()).unwrap_or(u);
        (time, u, y, r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;
    use crate::sim::{Body, Rng};

    /// A made-up measurement: pseudo random steps, noise, an offset.
    fn measure(g: &Tf, dt: f64, n: usize, noise: f64, hold: usize) -> Record {
        let mut rng = Rng(3);
        let mut body = Body::linear(g, dt / 20.0).unwrap();
        let mut rec = Record { dt, ..Default::default() };
        let mut u = 1.0;
        for i in 0..n {
            if i % hold == 0 {
                u = if i < hold { 1.0 } else if rng.unit() > 0.5 { 3.0 } else { -1.0 };
            }
            rec.u.push(u);
            rec.y.push(7.0 + body.output() + noise * rng.normal());
            for _ in 0..20 {
                body.advance(u - 1.0);
            }
        }
        rec
    }

    #[test]
    fn finds_first_order_with_dead_time() {
        let g = parse("3.2 exp(-0.37s)/(1.8s+1)").unwrap();
        let f = fit(&measure(&g, 0.02, 1500, 0.02, 90), Model::First).unwrap();
        assert!((f.tf.num[0] - 3.2).abs() < 0.03 && (f.tf.den[0] - 1.8).abs() < 0.03, "{}", f.tf);
        assert!((f.tf.delay - 0.37).abs() < 0.01 && (f.y0 - 7.0).abs() < 0.01, "{}", f.tf);
        assert!(f.percent > 97.0);
    }

    #[test]
    fn doubts_are_honest() {
        // The true value should be within three standard deviations nearly always.
        let g = parse("2/(0.5s+1)").unwrap();
        let f = fit(&measure(&g, 0.01, 1000, 0.1, 60), Model::First).unwrap();
        for (v, want) in f.values.iter().zip([2.0, 0.5, 0.0]) {
            let off = if v.name == "L" { (v.value - want).abs() } else { (v.value / want).ln().abs() };
            assert!(off < 4.0 * v.doubt + 1e-3, "{v:?}");
            assert!(v.doubt > 0.0 && v.doubt < 0.05, "{v:?}");
        }
    }

    #[test]
    fn finds_resonance_and_integrator() {
        let g = parse("5/(s^2/400 + 0.03s + 1)").unwrap();
        let f = fit(&measure(&g, 0.005, 1500, 0.02, 60), Model::Second).unwrap();
        assert!((f.values[1].value - 20.0).abs() < 0.2 && (f.values[2].value - 0.3).abs() < 0.01, "{:?}", f.values);
        let g = parse("4/(s(0.2s+1))").unwrap();
        let f = fit(&measure(&g, 0.01, 1500, 0.02, 60), Model::IntegratorLag).unwrap();
        assert!((f.values[0].value - 4.0).abs() < 0.05 && (f.values[1].value - 0.2).abs() < 0.01, "{:?}", f.values);
    }

    #[test]
    fn picks_the_simplest_good_model() {
        for (text, want) in [
            ("3/(0.8s+1)", Model::First),
            ("5/(s^2/400 + 0.02s + 1)", Model::Second),
            ("4/(s(0.2s+1))", Model::IntegratorLag),
        ] {
            let fits = fit_all(&measure(&parse(text).unwrap(), 0.01, 1200, 0.03, 70));
            let got = fits.iter().find(|f| f.recommended).unwrap();
            assert_eq!(got.model, want, "{text}: {:?}", fits.iter().map(|f| (f.model, f.percent)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn spectrum_lies_on_the_bode_plot() {
        let g = parse("5/(s^2/400 + 0.03s + 1)").unwrap();
        let s = spectrum(&measure(&g, 0.005, 30_000, 0.01, 7));
        let good: Vec<_> = s.iter().filter(|m| m.coherence > 0.98 && m.w < 60.0).collect();
        assert!(good.len() > 15);
        for m in good {
            let want = g.at(m.w);
            assert!((m.value - want).norm() < 0.12 * want.norm(), "{}: {} {want}", m.w, m.value);
        }
    }

    #[test]
    fn relay_finds_the_critical_point() {
        // 1/(s+1)³ is critical at gain 8 and √3 rad/s. A relay swings near that point, not exactly on it.
        let g = parse("1/(s+1)^3").unwrap();
        let dt = 0.01;
        let mut body = Body::linear(&g, dt).unwrap();
        let mut rec = Record { dt, ..Default::default() };
        for _ in 0..6000 {
            let y = body.output();
            let u = if y > 0.0 { -1.0 } else { 1.0 };
            rec.u.push(u);
            rec.y.push(y);
            body.advance(u);
        }
        let (ku, tu) = relay(&rec).unwrap();
        assert!((ku / 8.0 - 1.0).abs() < 0.06 && (tu / (TAU / 3f64.sqrt()) - 1.0).abs() < 0.03, "{ku} {tu}");
    }

    #[test]
    fn reads_tables_from_everywhere() {
        let rows = |sep: &str, dec: &str| {
            (0..20).map(|i| format!("{}{sep}{}{sep}{}", i, "1.5".replace('.', dec), format!("{:.2}", i as f64 * 0.1).replace('.', dec))).collect::<Vec<_>>().join("\n")
        };
        for (text, names) in [
            (format!("time,u,y\n{}", rows(",", ".")), "time"),
            (format!("Zeit;Eingang;Ausgang\n{}", rows(";", ",")), "Zeit"),
            (format!("# log\n{}", rows("\t", ".")), "Column 1"),
        ] {
            let t = read_table(&text).unwrap();
            assert_eq!(t.names[0], names);
            assert_eq!((t.columns[1][3], t.columns[2][3]), (1.5, 0.3));
            assert_eq!(t.guess(), (Some(0), 1, 2, None));
        }
        assert!(read_table("hello\nworld").is_err());
    }

    #[test]
    fn reads_what_programs_and_loggers_really_write() {
        let n = 12;
        let make = |head: &str, line: &dyn Fn(f64) -> String| (0..n).fold(head.to_string(), |s, i| s + &line(i as f64) + "\n");
        let comma = |x: f64| format!("{x:.2}").replace('.', ",");
        let files = [
            make("\"time\",\"u\",\"y\"\n", &|i| format!("\"{}\",\"1,5\",\"{}\"", comma(i * 0.01), comma(i * 0.1))),
            make("Motor test 12\ntime,u,y\n", &|i| format!("{},1.5,{}", i * 0.01, i * 0.1)),
            make("sep=;\ntime;u;y\ns;V;rad\n", &|i| format!("{};1,5;{}", comma(i * 0.01), comma(i * 0.1))),
            make("\u{feff}", &|i| format!("{};1.5;{}", i * 0.01, i * 0.1)),
            make("\u{feff}# made by a logger\ntime u y\n", &|i| format!("{} 1,5 {}", comma(i * 0.01), comma(i * 0.1))),
            make("time, u, y\n", &|i| format!("{}, 1.5, {},", i * 0.01, i * 0.1)),
        ];
        for f in &files {
            let t = read_table(f).unwrap();
            assert_eq!(t.columns.len(), 3, "{f}");
            assert_eq!(t.columns[0].len(), n, "{f}");
            for (c, want) in t.columns.iter().zip([0.03, 1.5, 0.3]) {
                assert!((c[3] - want).abs() < 1e-9, "{f}: {:?}", t.columns);
            }
            assert!(t.names[1] == "u" || t.names[1] == "Column 2", "{:?}", t.names);
        }
        // Rows with a cell too many or too few are left out.
        let t = read_table(&(files[1].clone() + "0.2,1\n0.2,1,2,3\n")).unwrap();
        assert_eq!(t.columns[0].len(), n);
    }

    #[test]
    fn guesses_the_columns_from_their_names() {
        let table = |names: &[&str]| Table {
            names: names.iter().map(|n| n.to_string()).collect(),
            columns: (0..names.len()).map(|i| (0..10).map(|k| if i == 0 { k as f64 } else { (k % 3) as f64 }).collect()).collect(),
        };
        assert_eq!(table(&["time", "speed_ref", "current", "pwm", "speed"]).guess(), (Some(0), 3, 4, Some(1)));
        assert_eq!(table(&["t [s]", "y [rad]", "u [V]"]).guess(), (Some(0), 2, 1, None));
        assert_eq!(table(&["a", "b", "c"]).guess(), (Some(0), 1, 2, None));
        assert_eq!(name_and_unit("Temperatur (°C)"), ("Temperatur".into(), "°C".into()));
        assert_eq!(name_and_unit("speed [rad/s]"), ("speed".into(), "rad/s".into()));
        assert_eq!(name_and_unit("pwm"), ("pwm".into(), "".into()));
    }

    /// A minute at 1 kHz of a motor that needs 30 ms.
    #[test]
    fn a_long_recording_keeps_its_fast_parts() {
        let g = parse("20exp(-0.01s)/(0.03s+1)").unwrap();
        let f = fit(&measure(&g, 0.001, 60_000, 0.02, 1500), Model::First).unwrap();
        assert!((f.tf.delay - 0.01).abs() < 5e-4 && (f.tf.den[0] - 0.03).abs() < 5e-4, "{} {}", f.tf, f.percent);
        let g = parse("exp(-0.004s)/((0.02s+1)(0.004s+1))").unwrap();
        let f = fit_all(&measure(&g, 0.001, 60_000, 1e-4, 1500)).into_iter().find(|f| f.recommended).unwrap();
        assert_eq!(f.model, Model::Second, "{} {}", f.tf, f.percent);
        assert!((f.tf.delay - 0.004).abs() < 5e-4, "{}", f.tf);
    }

    #[test]
    fn a_recording_may_start_with_the_input_on() {
        let g = parse("4/(0.5s+1)").unwrap();
        let mut body = Body::linear(&g, 0.01).unwrap();
        let mut r = Record { dt: 0.01, ..Default::default() };
        for i in 0..800 {
            let u = if i < 400 { 5.0 } else { 2.0 };
            r.u.push(u);
            r.y.push(1.0 + body.output());
            body.advance(u);
        }
        let f = fit(&r, Model::First).unwrap();
        assert!(f.percent > 99.0 && (f.tf.num[0] - 4.0).abs() < 0.01 && (f.y0 - 1.0).abs() < 0.01, "{f:?}");
        // From a standstill at another working point the first sample is the truth.
        let mut later = measure(&g, 0.01, 800, 0.0, 100);
        later.u.iter_mut().for_each(|u| *u += 3.0);
        let f = fit(&later, Model::First).unwrap();
        assert!((f.u0 - 4.0).abs() < 1e-9 && (f.y0 - 7.0).abs() < 0.01, "{f:?}");
    }

    #[test]
    fn the_drawn_curve_is_the_fitted_one() {
        let g = parse("4 exp(-0.5s)/(s(0.2s+1))").unwrap();
        let (mut moved, mut pulled) = (Body::linear(&g, 0.01).unwrap(), Body::linear(&Tf::new(&g.num, &g.den), 0.01).unwrap());
        let mut r = Record { dt: 0.01, ..Default::default() };
        for i in 0..800 {
            let u = if i % 300 < 100 { 1.0 } else if i % 300 < 200 { 0.0 } else { -0.7 };
            let u = if i < 40 { 0.0 } else { u };
            r.u.push(u);
            r.y.push(moved.output() + pulled.output());
            moved.advance(u);
            pulled.advance(-0.2);
        }
        let f = fit(&r, Model::IntegratorLag).unwrap();
        assert!(f.percent > 99.0 && (f.bias + 0.2).abs() < 0.01, "{f:?}");
        let (n, y) = (r.len() as f64, replay(&f, &r));
        let off = (y.iter().zip(&r.y).map(|(a, b)| (a - b).powi(2)).sum::<f64>() / n).sqrt();
        let spread = (flatness(&r.y) / n).sqrt();
        assert!((100.0 * (1.0 - off / spread) - f.percent).abs() < 0.2, "{off} {spread} {}", f.percent);
    }

    #[test]
    fn broken_recordings_do_no_harm() {
        let good: Vec<f64> = (0..100).map(|i| (i % 7) as f64).collect();
        for r in [
            Record { dt: 0.0, u: good.clone(), y: good.clone(), ..Default::default() },
            Record { dt: 0.01, u: good[..50].to_vec(), y: good.clone(), ..Default::default() },
            Record { dt: 0.01, u: good.clone(), y: vec![1e308; 100], ..Default::default() },
        ] {
            assert!(!r.is_sound() && relay(&r).is_none() && spectrum(&r).is_empty() && fit_all(&r).is_empty());
        }
    }

    #[test]
    fn stand_in_for_a_high_order_plant() {
        let Some(Simple::Lag { k, t, l }) = simplify(&parse("2/((s+1)(0.4s+1)(0.1s+1))").unwrap()) else { panic!() };
        assert!((k - 2.0).abs() < 0.05 && t > 0.9 && t < 1.4 && l > 0.2 && l < 0.6, "{k} {t} {l}");
        let Some(Simple::Integrator { k, l }) = simplify(&parse("6/(s(s+3))").unwrap()) else { panic!() };
        assert!((k - 2.0).abs() < 1e-9 && (l - 1.0 / 3.0).abs() < 1e-9);
        assert!(simplify(&parse("1/(s-1)").unwrap()).is_none());
    }

    #[test]
    fn a_curve_that_settles_is_no_integrator() {
        // The input is on from the first sample, so nothing shows how it was before.
        for tau in [0.02, 0.12, 0.3] {
            let dt = 0.001;
            let y: Vec<f64> = (0..800).map(|i| 23.0 * (1.0 - (-(i as f64) * dt / tau).exp())).collect();
            let r = Record { name: "x".into(), dt, u: vec![5.0; 800], y, ..Default::default() };
            let fits = fit_all(&r);
            let got = fits.iter().find(|f| f.recommended).unwrap();
            assert!(!got.model.integrates(), "{got:?}");
            assert!((got.tf.dc_gain() - 4.6).abs() < 0.05, "{got:?}");
        }
    }
}
