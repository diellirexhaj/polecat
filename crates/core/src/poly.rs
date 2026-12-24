//! Polynomials with real coefficients, highest power first: `[1, 2, 3]` is `s² + 2s + 3`.

use num_complex::Complex64 as C64;

/// Removes leading zeros. The zero polynomial becomes `[0]`.
pub fn trim(p: &[f64]) -> Vec<f64> {
    let largest = p.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
    if largest == 0.0 {
        return vec![0.0];
    }
    let first = p.iter().position(|c| *c != 0.0).unwrap_or(p.len() - 1);
    p[first..].to_vec()
}

pub fn degree(p: &[f64]) -> usize {
    trim(p).len() - 1
}

pub fn is_zero(p: &[f64]) -> bool {
    p.iter().all(|c| *c == 0.0)
}

pub fn mul(a: &[f64], b: &[f64]) -> Vec<f64> {
    if a.is_empty() || b.is_empty() {
        return vec![0.0];
    }
    let mut out = vec![0.0; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            out[i + j] += x * y;
        }
    }
    out
}

pub fn add(a: &[f64], b: &[f64]) -> Vec<f64> {
    let n = a.len().max(b.len());
    let mut out = vec![0.0; n];
    for (i, x) in a.iter().enumerate() {
        out[n - a.len() + i] += x;
    }
    for (i, x) in b.iter().enumerate() {
        out[n - b.len() + i] += x;
    }
    out
}

pub fn scale(p: &[f64], k: f64) -> Vec<f64> {
    p.iter().map(|c| c * k).collect()
}

pub fn powi(p: &[f64], n: u32) -> Vec<f64> {
    (0..n).fold(vec![1.0], |acc, _| mul(&acc, p))
}

pub fn eval(p: &[f64], s: C64) -> C64 {
    p.iter().fold(C64::new(0.0, 0.0), |acc, c| acc * s + c)
}

pub fn eval_real(p: &[f64], x: f64) -> f64 {
    p.iter().fold(0.0, |acc, c| acc * x + c)
}

pub fn derivative(p: &[f64]) -> Vec<f64> {
    let n = p.len();
    if n <= 1 {
        return vec![0.0];
    }
    p[..n - 1].iter().enumerate().map(|(i, c)| c * (n - 1 - i) as f64).collect()
}

/// The real polynomial with leading coefficient 1 that has these roots. Complex roots have to come in
/// conjugate pairs; what is left of the imaginary part by rounding is dropped.
pub fn from_roots(roots: &[C64]) -> Vec<f64> {
    let mut p = vec![C64::new(1.0, 0.0)];
    for r in roots {
        let mut next = vec![C64::new(0.0, 0.0); p.len() + 1];
        for (i, c) in p.iter().enumerate() {
            next[i] += c;
            next[i + 1] -= c * r;
        }
        p = next;
    }
    p.iter().map(|c| c.re).collect()
}

/// All roots, conjugate pairs exact and next to each other.
pub fn roots(p: &[f64]) -> Vec<C64> {
    let p = trim(p);
    let mut at_zero = 0;
    let mut q = p.clone();
    while q.len() > 1 && *q.last().unwrap() == 0.0 {
        q.pop();
        at_zero += 1;
    }
    let mut out = vec![C64::new(0.0, 0.0); at_zero];
    if q.len() > 1 {
        let start = starting_points(&q);
        let found = refine(&q, start);
        out.extend(pair_conjugates(found));
    }
    out
}

fn starting_points(p: &[f64]) -> Vec<C64> {
    let n = p.len() - 1;
    if n == 1 {
        return vec![C64::new(-p[1] / p[0], 0.0)];
    }
    if n == 2 {
        return quadratic(p[0], p[1], p[2]).to_vec();
    }
    // Upper convex hull of log|c_i|: gives the radii at which the roots lie, also when they are spread
    // over many decades (Bini 1996).
    let logs: Vec<(f64, f64)> = (0..=n)
        .filter(|i| p[n - i] != 0.0)
        .map(|i| (i as f64, p[n - i].abs().ln()))
        .collect();
    let mut hull: Vec<(f64, f64)> = Vec::new();
    for pt in logs {
        while hull.len() >= 2 {
            let (a, b) = (hull[hull.len() - 2], hull[hull.len() - 1]);
            if (b.0 - a.0) * (pt.1 - a.1) - (b.1 - a.1) * (pt.0 - a.0) >= 0.0 {
                hull.pop();
            } else {
                break;
            }
        }
        hull.push(pt);
    }
    let mut out = Vec::with_capacity(n);
    for (k, w) in hull.windows(2).enumerate() {
        let count = (w[1].0 - w[0].0) as usize;
        let radius = ((w[0].1 - w[1].1) / count as f64).exp();
        for j in 0..count {
            let angle = std::f64::consts::TAU * j as f64 / count as f64 + 0.7 + 0.4 * k as f64;
            out.push(C64::from_polar(radius, angle));
        }
    }
    out
}

fn quadratic(a: f64, b: f64, c: f64) -> [C64; 2] {
    let disc = b * b - 4.0 * a * c;
    if disc >= 0.0 {
        // The form that does not subtract two nearly equal numbers.
        let q = -0.5 * (b + disc.sqrt().copysign(b));
        if q == 0.0 {
            return [C64::new(0.0, 0.0); 2];
        }
        [C64::new(q / a, 0.0), C64::new(c / q, 0.0)]
    } else {
        let re = -b / (2.0 * a);
        let im = (-disc).sqrt() / (2.0 * a.abs());
        [C64::new(re, im), C64::new(re, -im)]
    }
}

/// Aberth and Ehrlich's method: all roots at once, each one pushed away from the others.
fn refine(p: &[f64], mut z: Vec<C64>) -> Vec<C64> {
    let n = p.len() - 1;
    if n == 0 {
        return vec![];
    }
    if n == 1 {
        return vec![C64::new(-p[1] / p[0], 0.0)];
    }
    if n == 2 {
        return quadratic(p[0], p[1], p[2]).to_vec();
    }
    // Two starting points on top of each other would never separate.
    for i in 1..n {
        for j in 0..i {
            if (z[i] - z[j]).norm() <= 1e-12 * (z[i].norm() + 1e-300) {
                let nudge = 1e-7 * (z[i].norm() + 1e-12);
                z[i] += C64::new(nudge * (i as f64 + 1.0), nudge * 0.6 * (i as f64 + 2.0));
            }
        }
    }
    let dp = derivative(p);
    let reversed: Vec<f64> = p.iter().rev().copied().collect();
    let dreversed = derivative(&reversed);
    for _ in 0..120 {
        let mut largest = 0.0_f64;
        for i in 0..n {
            // Outside the unit circle the reversed polynomial avoids overflow.
            let newton = if z[i].norm() <= 1.0 {
                let d = eval(&dp, z[i]);
                let v = eval(p, z[i]);
                if v.norm() == 0.0 {
                    continue;
                }
                if d.norm() == 0.0 { C64::new(1e-6, 1e-6) } else { v / d }
            } else {
                let x = z[i].inv();
                let v = eval(&reversed, x);
                if v.norm() == 0.0 {
                    continue;
                }
                let d = eval(&dreversed, x);
                let denom = x * (n as f64) - x * x * d / v;
                if denom.norm() == 0.0 { C64::new(1e-6, 1e-6) } else { denom.inv() }
            };
            let push: C64 = (0..n)
                .filter(|j| *j != i)
                .map(|j| {
                    let d = z[i] - z[j];
                    if d.norm() == 0.0 { C64::new(0.0, 0.0) } else { d.inv() }
                })
                .sum();
            let step = newton / (C64::new(1.0, 0.0) - newton * push);
            if step.re.is_finite() && step.im.is_finite() {
                z[i] -= step;
                largest = largest.max(step.norm() / (z[i].norm() + 1e-300));
            }
        }
        if largest < 4e-16 * n as f64 {
            break;
        }
    }
    z
}

/// Rounds nearly real roots to real ones and makes conjugate pairs exact.
fn pair_conjugates(mut z: Vec<C64>) -> Vec<C64> {
    let mut out = Vec::with_capacity(z.len());
    z.sort_by(|a, b| b.im.abs().total_cmp(&a.im.abs()));
    while let Some(r) = (!z.is_empty()).then(|| z.remove(0)) {
        if r.im.abs() <= 1e-10 * r.norm() || z.is_empty() {
            out.push(C64::new(r.re, 0.0));
            continue;
        }
        let (j, distance) = z
            .iter()
            .enumerate()
            .map(|(j, o)| (j, (o.conj() - r).norm()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        if distance > 1e-3 * r.norm() && r.im.abs() < 1e-4 * r.norm() {
            out.push(C64::new(r.re, 0.0));
            continue;
        }
        let partner = z.remove(j);
        let mean = (r + partner.conj()) * 0.5;
        let up = C64::new(mean.re, mean.im.abs());
        out.push(up);
        out.push(up.conj());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut v: Vec<C64>) -> Vec<C64> {
        v.sort_by(|a, b| a.re.total_cmp(&b.re).then(a.im.total_cmp(&b.im)));
        v
    }

    #[test]
    fn finds_known_roots() {
        let want = vec![
            C64::new(-1000.0, 0.0),
            C64::new(-3.0, 4.0),
            C64::new(-3.0, -4.0),
            C64::new(-0.01, 0.0),
            C64::new(2.0, 0.0),
        ];
        let got = sorted(roots(&from_roots(&want)));
        for (g, w) in got.iter().zip(sorted(want)) {
            assert!((g - w).norm() < 1e-9 * w.norm().max(1e-3), "{g} against {w}");
        }
    }

    #[test]
    fn zero_roots_are_exact() {
        let r = roots(&[1.0, 5.0, 0.0, 0.0]);
        assert_eq!(r.iter().filter(|z| z.norm() == 0.0).count(), 2);
        assert!((r[2].re + 5.0).abs() < 1e-14);
    }

    #[test]
    fn repeated_roots_stay_close() {
        let r = roots(&powi(&[1.0, 1.0], 3));
        assert!(r.iter().all(|z| (z + 1.0).norm() < 2e-5), "{r:?}");
    }

    #[test]
    fn wide_spread_of_sizes() {
        let want: Vec<C64> = [1e-4, 1e-2, 1.0, 1e3, 1e6].iter().map(|x| C64::new(-x, 0.0)).collect();
        let got = sorted(roots(&from_roots(&want)));
        for (g, w) in got.iter().zip(sorted(want)) {
            assert!((g - w).norm() < 1e-8 * w.norm(), "{g} against {w}");
        }
    }
}
