//! Frequency response, margins and an exact stability test that also works with dead time.

use crate::poly;
use crate::tf::{Response, Tf, angle_to_infinity};
use num_complex::Complex64 as C64;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

pub fn db(x: f64) -> f64 {
    20.0 * x.max(1e-300).log10()
}

pub fn from_db(x: f64) -> f64 {
    10f64.powf(x / 20.0)
}

#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub w: f64,
    pub value: C64,
    pub mag_db: f64,
    /// Degrees, without jumps.
    pub phase: f64,
}

pub fn point(r: &Response, w: f64) -> Point {
    let value = r.value(w);
    Point { w, value, mag_db: db(value.norm()), phase: r.phase(w).to_degrees() }
}

/// A range of frequencies in which something happens.
pub fn interesting_range(systems: &[&Tf]) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = 0.0_f64;
    let mut see = |w: f64| {
        if w.is_finite() && w > 0.0 {
            lo = lo.min(w);
            hi = hi.max(w);
        }
    };
    for g in systems {
        let mut own: Vec<f64> = g.poles().iter().chain(&g.zeros()).map(|r| r.norm()).filter(|r| *r > 0.0).collect();
        if g.delay > 0.0 {
            own.push(1.0 / g.delay);
        }
        own.iter().for_each(|w| see(*w));
        // Where a system crosses 0 dB, starting from its corner frequencies.
        let (a, b) = own.iter().fold((f64::INFINITY, 0.0_f64), |(a, b), w| (a.min(*w), b.max(*w)));
        let (a, b) = if b > 0.0 { (a, b) } else { (1.0, 1.0) };
        let grid = log_space(a * 1e-3, b * 1e3, 240);
        for w in grid.windows(2) {
            let (m0, m1) = (g.at(w[0]).norm(), g.at(w[1]).norm());
            if (m0 - 1.0) * (m1 - 1.0) < 0.0 {
                see(w[0]);
            }
        }
        // Outside of that it is a straight line k·w^-n, and those may cross very far away.
        let line = |k: f64, n: i32| if n == 0 { f64::NAN } else { k.abs().powf(1.0 / n as f64) };
        let last = |p: &[f64]| p.iter().rev().find(|c| **c != 0.0).copied().unwrap_or(0.0);
        let below = line(last(&g.num) / last(&g.den), g.integrators());
        let above = line(g.num[0] / g.den[0], g.relative_degree());
        if below < a * 1e-3 {
            see(below);
        }
        if above > b * 1e3 {
            see(above);
        }
    }
    if hi == 0.0 {
        return (0.01, 100.0);
    }
    (lo / 12.0, hi * 12.0)
}

pub fn log_space(a: f64, b: f64, n: usize) -> Vec<f64> {
    let (la, lb) = (a.ln(), b.ln());
    (0..n).map(|i| (la + (lb - la) * i as f64 / (n - 1).max(1) as f64).exp()).collect()
}

/// Logarithmic grid with extra points around every lightly damped resonance.
pub fn grid(systems: &[&Tf], lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let mut w = log_space(lo, hi, n);
    for g in systems {
        for r in g.poles().into_iter().chain(g.zeros()) {
            let size = r.norm();
            if r.im > 0.0 && size > lo && size < hi && r.re.abs() < 0.3 * size {
                let width = r.re.abs().max(1e-6 * size);
                for k in -24..=24_i32 {
                    let x = k as f64 / 6.0;
                    let f = r.im + width * x.signum() * (x.abs().exp() - 1.0);
                    if f > lo && f < hi {
                        w.push(f);
                    }
                }
            }
        }
    }
    w.sort_by(f64::total_cmp);
    w.dedup_by(|a, b| (*a - *b).abs() <= 1e-12 * *b);
    w
}

pub fn sweep(g: &Tf, w: &[f64]) -> Vec<Point> {
    let r = g.response();
    w.iter().map(|w| point(&r, *w)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GainMargin {
    pub db: f64,
    pub w: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhaseMargin {
    pub deg: f64,
    pub w: f64,
}

/// What the open loop says about the closed one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub stable: bool,
    /// Poles of the closed loop in the right half plane, counted exactly, also with dead time.
    pub unstable_poles: usize,
    /// The smallest increase of the gain that reaches the stability limit.
    pub gain_up: Option<GainMargin>,
    /// The smallest decrease that does, for loops that need a minimum gain.
    pub gain_down: Option<GainMargin>,
    pub phase: Option<PhaseMargin>,
    /// Extra dead time in seconds the loop survives.
    pub delay: Option<f64>,
    /// Peak of the sensitivity `1/(1+L)`: 1 is perfect, above 2 is fragile.
    pub ms: f64,
    pub ms_w: f64,
    /// Peak of `L/(1+L)`.
    pub mt: f64,
    /// Frequency up to which the output follows the reference (-3 dB).
    pub bandwidth: Option<f64>,
}

impl Margins {
    /// The highest frequency at which the open loop crosses 0 dB with the smallest phase margin.
    pub fn crossover(&self) -> Option<f64> {
        self.phase.map(|p| p.w)
    }
}

/// Every change of the gain that puts the closed loop on the limit of stability.
fn critical(l: &Tf, r: &Response, p: &[Point]) -> Vec<GainMargin> {
    let mut out = Vec::new();
    // At standstill, and infinitely fast: a pole that wanders through zero, or through infinity.
    let mut end = |k: f64, w: f64| {
        if k < 0.0 && k.is_finite() {
            out.push(GainMargin { db: -db(-k), w });
        }
    };
    end(l.dc_gain(), 0.0);
    if l.relative_degree() == 0 && l.delay == 0.0 {
        end(l.num[0] / l.den[0], p[p.len() - 1].w);
    }
    for q in p.windows(2) {
        // Odd multiples of 180°.
        let turn = |x: f64| ((x + 180.0) / 360.0).floor();
        if turn(q[0].phase) != turn(q[1].phase) {
            let target = 360.0 * turn(q[0].phase.max(q[1].phase)) - 180.0;
            let w = bisect(q[0].w, q[1].w, |w| r.phase(w).to_degrees() - target);
            // A jump on an undamped pole is not a crossing.
            if (r.phase(w).to_degrees() - target).abs() < 1.0 {
                out.push(GainMargin { db: -db(r.value(w).norm()), w });
            }
        }
    }
    out
}

fn swept(l: &Tf) -> (Vec<f64>, Response, Vec<Point>) {
    let (lo, hi) = interesting_range(&[l]);
    let w = grid(&[l], lo / 100.0, hi * 100.0, 1600);
    let r = l.response();
    let p = w.iter().map(|w| point(&r, *w)).collect();
    (w, r, p)
}

/// The smallest gain at which a machine under a plain proportional controller starts to swing for ever,
/// and the frequency of that swing. Only for machines that are stable at rest.
pub fn critical_gain(plant: &Tf) -> Option<(f64, f64)> {
    let (_, r, p) = swept(plant);
    let first = critical(plant, &r, &p).into_iter().filter(|g| g.w > 0.0).min_by(|a, b| a.db.total_cmp(&b.db))?;
    Some((from_db(first.db), first.w))
}

pub fn margins(l: &Tf) -> Margins {
    if !l.is_valid() {
        return Margins { unstable_poles: 1, ms: f64::INFINITY, mt: f64::INFINITY, ..Default::default() };
    }
    if l.is_zero() {
        return Margins { stable: l.poles().iter().all(|p| p.re < 0.0), ms: 1.0, ..Default::default() };
    }
    let (w, r, p) = swept(l);
    let mut phase_margins = Vec::new();
    let gain_margins = critical(l, &r, &p);
    for q in p.windows(2) {
        if (q[0].mag_db > 0.0) != (q[1].mag_db > 0.0) {
            let w = bisect(q[0].w, q[1].w, |w| r.value(w).norm() - 1.0);
            let deg = wrap(180.0 + r.phase(w).to_degrees());
            phase_margins.push(PhaseMargin { deg, w });
        }
    }
    let unstable_poles = unstable_closed_loop_poles(l);
    let stable = unstable_poles == 0;

    let s = |w: f64| (C64::new(1.0, 0.0) + r.value(w)).inv().norm();
    let t = |w: f64| (r.value(w) / (C64::new(1.0, 0.0) + r.value(w))).norm();
    let (ms, ms_w) = peak(&w, s);
    let (mt, _) = peak(&w, t);
    let low = t(w[0]);
    let bandwidth = (low > 0.5)
        .then(|| {
            let limit = low * std::f64::consts::FRAC_1_SQRT_2;
            // The first time: what comes after a gap does not follow any more.
            let i = (1..w.len()).find(|i| t(w[i - 1]) >= limit && t(w[*i]) < limit)?;
            Some(bisect(w[i - 1], w[i], |w| t(w) - limit))
        })
        .flatten();

    let by_size = |a: &f64, b: &f64| a.abs().total_cmp(&b.abs());
    Margins {
        stable,
        unstable_poles,
        gain_up: gain_margins.iter().filter(|g| g.db > 0.0).min_by(|a, b| by_size(&a.db, &b.db)).copied(),
        gain_down: gain_margins.iter().filter(|g| g.db <= 0.0).min_by(|a, b| by_size(&a.db, &b.db)).copied(),
        phase: phase_margins.iter().min_by(|a, b| by_size(&a.deg, &b.deg)).copied(),
        delay: stable
            .then(|| phase_margins.iter().map(|p| p.deg.rem_euclid(360.0).to_radians() / p.w).min_by(f64::total_cmp))
            .flatten(),
        ms,
        ms_w,
        mt,
        bandwidth: if stable { bandwidth } else { None },
    }
}

/// Into -180 … 180.
pub fn wrap(deg: f64) -> f64 {
    let d = (deg + 180.0).rem_euclid(360.0) - 180.0;
    if d == -180.0 { 180.0 } else { d }
}

fn bisect(mut a: f64, mut b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let fa = f(a);
    for _ in 0..60 {
        let m = (a * b).sqrt();
        if (f(m) > 0.0) == (fa > 0.0) { a = m } else { b = m }
    }
    (a * b).sqrt()
}

fn peak(w: &[f64], f: impl Fn(f64) -> f64) -> (f64, f64) {
    let (i, _) = w.iter().map(|w| f(*w)).enumerate().fold((0, 0.0), |m, (i, v)| if v > m.1 { (i, v) } else { m });
    let (mut a, mut b) = (w[i.saturating_sub(1)].ln(), w[(i + 1).min(w.len() - 1)].ln());
    for _ in 0..50 {
        let (m1, m2) = (a + 0.382 * (b - a), a + 0.618 * (b - a));
        if f(m1.exp()) > f(m2.exp()) { b = m2 } else { a = m1 }
    }
    let x = ((a + b) / 2.0).exp();
    if f(x) >= f(w[i]) { (f(x), x) } else { (f(w[i]), w[i]) }
}

/// Counts the unstable poles of `L/(1+L)` without approximating the dead time.
///
/// `den + num·e^(-sT)` turns by `(n - 2z)·90°` while the frequency goes from zero to infinity, where `z`
/// is the number of its zeros in the right half plane (Mikhailov). Poles on the imaginary axis are fine.
pub fn unstable_closed_loop_poles(l: &Tf) -> usize {
    if !l.is_valid() {
        return 1;
    }
    let n = poly::degree(&l.den);
    if l.delay == 0.0 {
        let c = poly::add(&l.den, &l.num);
        return poly::roots(&c).iter().filter(|p| p.re >= -1e-9 * p.norm()).count();
    }
    let f = |w: f64| {
        let s = C64::new(0.0, w);
        poly::eval(&l.den, s) + poly::eval(&l.num, s) * (-s * l.delay).exp()
    };
    let (lo, hi) = interesting_range(&[l]);
    // What is left of the open loop at very high frequencies. With 1 or more, the dead time leaves
    // endlessly many poles on the right. At least two of them are named.
    let left = match l.relative_degree() {
        1.. => 0.0,
        0 => (l.num[0] / l.den[0]).abs(),
        _ => f64::INFINITY,
    };
    if left >= 1.0 {
        return 2;
    }
    let mut top = hi * 10.0;
    // Far enough that the open loop is small and cannot turn the curve any more.
    let small = if left > 0.0 { (0.5 * (1.0 + left)).min(left + 0.1) } else { 0.02 };
    while l.at(top).norm() > small && top < hi * 1e9 {
        top *= 2.0;
    }
    let mut w = vec![0.0];
    // The delay turns the phase linearly, so the grid must be linear as well as logarithmic.
    w.extend(grid(&[l], lo / 1e3, top, 2000));
    let steps = ((top * l.delay / 0.5) as usize).min(20_000);
    w.extend((1..=steps).map(|i| top * i as f64 / steps as f64));
    w.sort_by(f64::total_cmp);

    fn turn(f: &impl Fn(f64) -> C64, a: f64, fa: C64, b: f64, fb: C64, depth: u32, budget: &mut u32) -> f64 {
        let d = (fb / fa).arg();
        // Not a number is not smaller either.
        if !(d.abs() >= 0.4) || depth == 0 || *budget == 0 {
            return if d.is_finite() { d } else { 0.0 };
        }
        *budget -= 1;
        let m = 0.5 * (a + b);
        let fm = f(m);
        turn(f, a, fa, m, fm, depth - 1, budget) + turn(f, m, fm, b, fb, depth - 1, budget)
    }
    let mut budget = 200_000;
    let mut total = 0.0;
    let mut previous = f(0.0);
    if previous.norm() == 0.0 {
        return 1;
    }
    for q in w.windows(2) {
        let next = f(q[1]);
        total += turn(&f, q[0], previous, q[1], next, 30, &mut budget);
        previous = next;
    }
    total += l.poles().iter().map(|p| angle_to_infinity(*p, top)).sum::<f64>();
    total -= (C64::new(1.0, 0.0) + l.at(top)).arg();
    let z = (n as f64 - total / (PI / 2.0)) / 2.0;
    z.round().max(0.0) as usize
}

/// Lines of constant closed loop gain and phase for the Nichols chart.
pub fn nichols_grid() -> Vec<(f64, Vec<(f64, f64)>)> {
    [6.0, 3.0, 1.0, 0.5, -1.0, -3.0, -6.0, -12.0, -20.0]
        .iter()
        .map(|level| {
            let m = from_db(*level);
            let line = (1..360)
                .filter_map(|i| {
                    let t = C64::from_polar(m, (i as f64).to_radians());
                    let l = t / (C64::new(1.0, 0.0) - t);
                    let phase = l.arg().to_degrees();
                    let phase = if phase > 0.0 { phase - 360.0 } else { phase };
                    l.norm().is_finite().then_some((phase, db(l.norm())))
                })
                .collect();
            (*level, line)
        })
        .collect()
}

pub fn hz(w: f64) -> f64 {
    w / TAU
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn textbook_margins() {
        // 1/(s(s+1)(s+2)): the limit is reached at gain 6 and √2 rad/s.
        let m = margins(&parse("1/(s(s+1)(s+2))").unwrap());
        let g = m.gain_up.unwrap();
        assert!((from_db(g.db) - 6.0).abs() < 1e-6 && (g.w - 2f64.sqrt()).abs() < 1e-6);
        assert!((m.phase.unwrap().deg - 53.41).abs() < 0.01);
        assert!(m.stable);
        assert!(!margins(&parse("6.01/(s(s+1)(s+2))").unwrap()).stable);
        assert!(margins(&parse("5.99/(s(s+1)(s+2))").unwrap()).stable);
    }

    #[test]
    fn dead_time_limit_is_exact() {
        // k e^(-s)/s is stable for k < π/2.
        for (k, unstable) in [(1.5, 0), (1.57, 0), (1.572, 2), (7.7, 2), (7.9, 4), (14.2, 6)] {
            let l = parse(&format!("{k} exp(-s)/s")).unwrap();
            assert_eq!(unstable_closed_loop_poles(&l), unstable, "gain {k}");
        }
    }

    #[test]
    fn unstable_plant_needs_a_minimum_gain() {
        let m = margins(&parse("3/(s-1)").unwrap());
        assert!(m.stable);
        let m = margins(&parse("0.9 exp(-0.01s)/(s-1)").unwrap());
        assert_eq!(m.unstable_poles, 1);
        let m = margins(&parse("20 (s+1)/((s-1)(s+5)) exp(-0.02s)").unwrap());
        assert!(m.stable, "{m:?}");
    }

    #[test]
    fn a_minimum_gain_at_standstill_is_found() {
        for (text, factor) in [("3/(s-1)", 1.0 / 3.0), ("40(0.2s+1)/((s-4)(s+4))", 0.4)] {
            let l = parse(text).unwrap();
            let g = margins(&l).gain_down.unwrap();
            assert!((from_db(g.db) - factor).abs() < 1e-9, "{text}: {g:?}");
            assert_eq!(unstable_closed_loop_poles(&l.scaled(factor * 1.001)), 0);
            assert!(unstable_closed_loop_poles(&l.scaled(factor * 0.999)) > 0);
        }
    }

    #[test]
    fn crossovers_far_from_every_corner_are_found() {
        for (text, deg, w) in [("1000/(s^2+0.01s)", 0.0181, 31.62), ("1e5/s", 90.0, 1e5), ("50/(s(s+500))", 89.99, 0.1), ("1e-6/s", 90.0, 1e-6)] {
            let m = margins(&parse(text).unwrap());
            let p = m.phase.unwrap();
            assert!((p.deg - deg).abs() < 0.01 && (p.w / w - 1.0).abs() < 1e-3, "{text}: {p:?}");
        }
        let m = margins(&parse("7577/(s^2+0.067s)").unwrap());
        assert!((m.ms / 1293.0 - 1.0).abs() < 0.02, "{}", m.ms);
    }

    /// A derivative without a filter leaves a loop that never gets small.
    #[test]
    fn loops_that_stay_large_get_an_answer_in_time() {
        let start = std::time::Instant::now();
        for (kd, stable) in [(0.4, true), (0.9, true), (0.999, true), (1.0, false), (1.5, false)] {
            let l = parse(&format!("({kd}s+1)/(s+1) exp(-0.001s)")).unwrap();
            assert_eq!(margins(&l).stable, stable, "{kd}");
        }
        for broken in [f64::NAN, f64::INFINITY] {
            assert!(!margins(&Tf::with_delay(&[1.0, broken], &[1.0, 1.0], 0.1)).stable);
        }
        assert!(start.elapsed().as_secs_f64() < 3.0);
    }

    #[test]
    fn the_critical_gain_is_the_lowest_one() {
        for (text, ku) in [("200exp(-0.05s)/(0.1s+1)", 0.01903), ("20exp(-s)/(10s+1)", 0.8175)] {
            let g = parse(text).unwrap();
            let (k, _) = critical_gain(&g).unwrap();
            assert!((k / ku - 1.0).abs() < 1e-3, "{text}: {k}");
            assert_eq!(unstable_closed_loop_poles(&g.scaled(k * 0.999)), 0);
            assert_eq!(unstable_closed_loop_poles(&g.scaled(k * 1.001)), 2);
        }
    }

    #[test]
    fn bandwidth_ends_where_the_output_stops_to_follow() {
        let m = margins(&parse("1/s + 0.2s/(s^2+0.02s+100)").unwrap());
        assert!((0.9..1.1).contains(&m.bandwidth.unwrap()), "{:?}", m.bandwidth);
    }

    #[test]
    fn an_undamped_resonance_turns_the_phase_down() {
        for a in [1.0, 3.0] {
            let g = Tf::new(&[1.0], &poly::mul(&[1.0, a], &[1.0, 0.0, 4.0]));
            let deg = g.response().phase(100.0).to_degrees();
            assert!((-271.0..-268.0).contains(&deg), "{a}: {deg}");
        }
    }

    #[test]
    fn delay_margin_is_the_real_limit() {
        let l = parse("4/(s(s+2))").unwrap();
        let d = margins(&l).delay.unwrap();
        let with = |d: f64| Tf::with_delay(&l.num, &l.den, d);
        assert_eq!(unstable_closed_loop_poles(&with(d * 0.999)), 0);
        assert_eq!(unstable_closed_loop_poles(&with(d * 1.001)), 2);
    }
}
