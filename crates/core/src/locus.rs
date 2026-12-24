//! Root locus: where the closed loop poles go when the gain of the loop changes.

use crate::poly;
use crate::tf::Tf;
use num_complex::Complex64 as C64;

#[derive(Clone, Copy, Debug)]
pub struct LocusPoint {
    pub gain: f64,
    pub s: C64,
}

#[derive(Clone, Debug, Default)]
pub struct Locus {
    pub branches: Vec<Vec<LocusPoint>>,
    pub poles: Vec<C64>,
    pub zeros: Vec<C64>,
    /// Where branches meet, with the gain at that point.
    pub breakaway: Vec<LocusPoint>,
    /// Centre and angles (radians) of the straight lines the branches follow to infinity.
    pub asymptotes: Option<(f64, Vec<f64>)>,
    /// Size of the part of the plane where the interesting things are.
    pub extent: f64,
}

/// `l` is the open loop at gain 1. A dead time is approximated with the given Padé order.
pub fn locus(l: &Tf, pade_order: usize) -> Locus {
    let l = l.pade(pade_order);
    let (poles, zeros) = (l.poles(), l.zeros());
    if poles.is_empty() || l.is_zero() {
        return Locus { extent: 1.0, ..Default::default() };
    }
    let now = closed_poles(&l, 1.0);
    let mut sizes: Vec<f64> = poles.iter().chain(&zeros).chain(&now).map(|r| r.norm()).filter(|r| *r > 0.0).collect();
    sizes.sort_by(f64::total_cmp);
    // One very fast pole must not shrink everything else to a dot.
    let middle = sizes.get(sizes.len() / 2).copied().unwrap_or(1.0);
    let extent = sizes.iter().copied().filter(|r| *r <= 12.0 * middle).fold(0.0, f64::max).max(1e-9) * 1.5;

    // Range of gains that moves the poles through this area.
    let (mut lo, mut hi) = (f64::INFINITY, 0.0_f64);
    for i in 0..48 {
        for r in [0.02, 0.1, 0.4, 1.0, 2.5, 6.0] {
            let s = C64::from_polar(extent * r, std::f64::consts::TAU * (i as f64 + 0.5) / 48.0);
            let k = (poly::eval(&l.den, s) / poly::eval(&l.num, s)).norm();
            if k.is_finite() && k > 0.0 {
                lo = lo.min(k);
                hi = hi.max(k);
            }
        }
    }
    if hi == 0.0 {
        return Locus { extent, poles, zeros, ..Default::default() };
    }
    let (lo, hi) = (lo.min(1.0) * 1e-3, hi.max(1.0) * 10.0);

    let mut gains = vec![0.0];
    gains.extend(crate::freq::log_space(lo, hi, 260));
    gains.push(1.0);
    gains.sort_by(f64::total_cmp);
    let mut rows: Vec<(f64, Vec<C64>)> = vec![(0.0, poles.clone())];
    for q in gains.windows(2) {
        extend(&l, &mut rows, q[1], extent, 10);
    }
    let branches = (0..rows[0].1.len())
        .map(|b| rows.iter().filter_map(|(k, r)| r.get(b).map(|s| LocusPoint { gain: *k, s: *s })).collect())
        .collect();

    let excess = poles.len() as i32 - zeros.len() as i32;
    let sign = l.num[0] / l.den[0];
    let asymptotes = (excess > 0).then(|| {
        let sum = |v: &[C64]| v.iter().map(|r| r.re).sum::<f64>();
        let centre = (sum(&poles) - sum(&zeros)) / excess as f64;
        let turn = if sign > 0.0 { 1.0 } else { 0.0 };
        let angles = (0..excess).map(|k| std::f64::consts::PI * (2.0 * k as f64 + turn) / excess as f64).collect();
        (centre, angles)
    });

    // d/ds (den/num) = 0
    let meet = poly::add(
        &poly::mul(&poly::derivative(&l.den), &l.num),
        &poly::scale(&poly::mul(&l.den, &poly::derivative(&l.num)), -1.0),
    );
    let breakaway = poly::roots(&meet)
        .into_iter()
        .filter_map(|s| {
            let k = -poly::eval(&l.den, s) / poly::eval(&l.num, s);
            (k.re > 0.0 && k.im.abs() < 1e-6 * k.re && k.re.is_finite()).then_some(LocusPoint { gain: k.re, s })
        })
        .collect();
    Locus { branches, poles, zeros, breakaway, asymptotes, extent }
}

pub fn closed_poles(l: &Tf, gain: f64) -> Vec<C64> {
    poly::roots(&poly::add(&l.den, &poly::scale(&l.num, gain)))
}

/// Adds the poles for gain `k`, with more points in between where they move fast.
fn extend(l: &Tf, rows: &mut Vec<(f64, Vec<C64>)>, k: f64, extent: f64, depth: u32) {
    let (k0, last) = rows.last().unwrap().clone();
    let next = matched(&last, closed_poles(l, k));
    let far = last
        .iter()
        .zip(&next)
        .filter(|(a, _)| a.norm() < 4.0 * extent)
        .map(|(a, b)| (a - b).norm())
        .fold(0.0, f64::max);
    if far > 0.02 * extent && depth > 0 {
        extend(l, rows, if k0 > 0.0 { (k0 * k).sqrt() } else { 0.5 * k }, extent, depth - 1);
        extend(l, rows, k, extent, depth - 1);
    } else {
        rows.push((k, next));
    }
}

/// Sorts `new` so that every root comes after the one it moved from.
fn matched(old: &[C64], mut new: Vec<C64>) -> Vec<C64> {
    let mut out = vec![C64::new(f64::NAN, f64::NAN); old.len()];
    let mut open: Vec<usize> = (0..old.len()).collect();
    while !open.is_empty() && !new.is_empty() {
        let mut best = (0, 0, f64::INFINITY);
        for (a, i) in open.iter().enumerate() {
            for (b, z) in new.iter().enumerate() {
                let d = (old[*i] - z).norm_sqr();
                if d < best.2 || best.2.is_infinite() {
                    best = (a, b, d);
                }
            }
        }
        out[open.swap_remove(best.0)] = new.swap_remove(best.1);
    }
    out
}

/// The gain that brings a closed loop pole as close as possible to `target`: what happens when somebody
/// drags a pole along its branch.
pub fn gain_near(l: &Tf, locus: &Locus, target: C64) -> Option<f64> {
    let mut best: Option<(f64, f64, f64, f64)> = None;
    for b in &locus.branches {
        for q in b.windows(2) {
            let d = q[1].s - q[0].s;
            let len = d.norm_sqr();
            let t = if len > 0.0 { (((target - q[0].s) * d.conj()).re / len).clamp(0.0, 1.0) } else { 0.0 };
            let distance = (q[0].s + d * t - target).norm();
            if distance.is_finite() && best.is_none_or(|b| distance < b.0) {
                best = Some((distance, q[0].gain + (q[1].gain - q[0].gain) * t, q[0].gain, q[1].gain));
            }
        }
    }
    let (_, start, lo, hi) = best?;
    let distance = |k: f64| closed_poles(l, k).iter().map(|p| (p - target).norm()).fold(f64::INFINITY, f64::min);
    let (mut a, mut b) = (lo, hi);
    for _ in 0..40 {
        let (m1, m2) = (a + 0.382 * (b - a), a + 0.618 * (b - a));
        if distance(m1) < distance(m2) { b = m2 } else { a = m1 }
    }
    let k = 0.5 * (a + b);
    let k = if distance(k) <= distance(start) { k } else { start };
    (k > 0.0).then_some(k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn known_locus() {
        let l = parse("1/(s(s+2))").unwrap();
        let r = locus(&l, 0);
        assert_eq!(r.branches.len(), 2);
        assert!((r.breakaway[0].s.re + 1.0).abs() < 1e-9 && (r.breakaway[0].gain - 1.0).abs() < 1e-9);
        assert_eq!(r.asymptotes.as_ref().unwrap().0, -1.0);
        for p in r.branches.iter().flatten() {
            let e = poly::eval(&[1.0, 2.0, p.gain], p.s).norm();
            assert!(e < 1e-6 * (1.0 + p.gain), "{p:?}");
        }
    }

    #[test]
    fn branches_do_not_jump() {
        for t in ["(s+3)/(s(s+1)(s^2+4s+16))", "(s^2+2s+20)/(s^2(s+12)(s+30))", "5 exp(-0.2s)/(s(s+4))"] {
            let r = locus(&parse(t).unwrap(), 3);
            for b in &r.branches {
                for q in b.windows(2).filter(|q| q[0].s.norm() < 3.0 * r.extent) {
                    assert!((q[0].s - q[1].s).norm() < 0.35 * r.extent, "{t}: {:?}", q);
                }
            }
        }
    }

    #[test]
    fn dragging_a_pole_gives_its_gain() {
        let l = parse("1/(s(s+2))").unwrap();
        let r = locus(&l, 0);
        let k = gain_near(&l, &r, C64::new(-1.0, 2.0)).unwrap();
        assert!((k - 5.0).abs() < 1e-3, "{k}");
    }
}
