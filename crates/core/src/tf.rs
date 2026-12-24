//! Continuous transfer functions with an optional dead time: `num(s) / den(s) · e^(-delay·s)`.

use crate::poly;
use num_complex::Complex64 as C64;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tf {
    pub num: Vec<f64>,
    pub den: Vec<f64>,
    #[serde(default)]
    pub delay: f64,
}

impl Tf {
    pub fn new(num: &[f64], den: &[f64]) -> Self {
        Self::with_delay(num, den, 0.0)
    }

    pub fn with_delay(num: &[f64], den: &[f64], delay: f64) -> Self {
        Tf { num: poly::trim(num), den: poly::trim(den), delay }
    }

    pub fn gain(k: f64) -> Self {
        Tf::new(&[k], &[1.0])
    }

    pub fn zpk(zeros: &[C64], poles: &[C64], k: f64) -> Self {
        Tf::new(&poly::scale(&poly::from_roots(zeros), k), &poly::from_roots(poles))
    }

    /// `true` when all numbers are finite and the denominator is not zero.
    pub fn is_valid(&self) -> bool {
        let finite = |p: &[f64]| !p.is_empty() && p.iter().all(|c| c.is_finite());
        finite(&self.num) && finite(&self.den) && !poly::is_zero(&self.den) && self.delay >= 0.0 && self.delay.is_finite()
    }

    pub fn is_zero(&self) -> bool {
        poly::is_zero(&self.num)
    }

    /// Poles minus zeros. Negative for something that cannot be built, like a pure derivative.
    pub fn relative_degree(&self) -> i32 {
        poly::degree(&self.den) as i32 - poly::degree(&self.num) as i32
    }

    pub fn order(&self) -> usize {
        poly::degree(&self.den)
    }

    pub fn poles(&self) -> Vec<C64> {
        poly::roots(&self.den)
    }

    pub fn zeros(&self) -> Vec<C64> {
        if self.is_zero() { vec![] } else { poly::roots(&self.num) }
    }

    /// Number of poles at the origin, after cancelling zeros there.
    pub fn integrators(&self) -> i32 {
        let trailing = |p: &[f64]| p.iter().rev().take_while(|c| **c == 0.0).count() as i32;
        trailing(&self.den) - if self.is_zero() { 0 } else { trailing(&self.num) }
    }

    pub fn dc_gain(&self) -> f64 {
        match self.integrators() {
            n if n > 0 => f64::INFINITY,
            n if n < 0 => 0.0,
            _ => {
                let last = |p: &[f64]| p.iter().rev().find(|c| **c != 0.0).copied().unwrap_or(0.0);
                last(&self.num) / last(&self.den)
            }
        }
    }

    pub fn eval(&self, s: C64) -> C64 {
        let v = poly::eval(&self.num, s) / poly::eval(&self.den, s);
        if self.delay > 0.0 { v * (-s * self.delay).exp() } else { v }
    }

    pub fn at(&self, w: f64) -> C64 {
        self.eval(C64::new(0.0, w))
    }

    pub fn series(&self, o: &Tf) -> Tf {
        Tf::with_delay(&poly::mul(&self.num, &o.num), &poly::mul(&self.den, &o.den), self.delay + o.delay)
    }

    pub fn scaled(&self, k: f64) -> Tf {
        Tf::with_delay(&poly::scale(&self.num, k), &self.den, self.delay)
    }

    /// Sum of two transfer functions. Only possible when the dead times agree.
    pub fn parallel(&self, o: &Tf) -> Option<Tf> {
        if self.is_zero() {
            return Some(o.clone());
        }
        if o.is_zero() {
            return Some(self.clone());
        }
        if (self.delay - o.delay).abs() > 1e-12 * self.delay.max(o.delay) {
            return None;
        }
        if self.den == o.den {
            return Some(Tf::with_delay(&poly::add(&self.num, &o.num), &self.den, self.delay));
        }
        let num = poly::add(&poly::mul(&self.num, &o.den), &poly::mul(&o.num, &self.den));
        Some(Tf::with_delay(&num, &poly::mul(&self.den, &o.den), self.delay))
    }

    pub fn inverse(&self) -> Tf {
        Tf::new(&self.den, &self.num)
    }

    /// Replaces the dead time by a Padé approximation of the given order.
    pub fn pade(&self, order: usize) -> Tf {
        if self.delay == 0.0 || order == 0 {
            return Tf::new(&self.num, &self.den);
        }
        let n = order;
        // c_k = (2n-k)! n! / ((2n)! k! (n-k)!)
        let mut c = vec![1.0; n + 1];
        for k in 1..=n {
            c[k] = c[k - 1] * (n + 1 - k) as f64 / (k as f64 * (2 * n + 1 - k) as f64);
        }
        let mut num = vec![0.0; n + 1];
        let mut den = vec![0.0; n + 1];
        for k in 0..=n {
            let v = c[k] * self.delay.powi(k as i32);
            den[n - k] = v;
            num[n - k] = if k % 2 == 0 { v } else { -v };
        }
        Tf::new(&poly::mul(&self.num, &num), &poly::mul(&self.den, &den))
    }

    /// `L / (1 + L)`. A dead time is approximated first.
    pub fn closed_loop(&self, pade_order: usize) -> Tf {
        let l = self.pade(pade_order);
        Tf::new(&l.num, &poly::add(&l.den, &l.num))
    }

    /// Cancels pole and zero pairs that lie within `tol` of each other, relative to their size.
    pub fn minreal(&self, tol: f64) -> Tf {
        let mut zeros = self.zeros();
        let mut poles = self.poles();
        let k = self.num.first().copied().unwrap_or(0.0) / self.den[0];
        let mut i = 0;
        let mut cancelled = false;
        while i < zeros.len() {
            let hit = poles.iter().position(|p| (p - zeros[i]).norm() <= tol * (1e-9 + p.norm().max(zeros[i].norm())));
            // Taking only one of a complex pair would leave complex coefficients behind.
            match hit {
                Some(j) if zeros[i].im == 0.0 && poles[j].im == 0.0 => {
                    zeros.remove(i);
                    poles.remove(j);
                    cancelled = true;
                }
                Some(j) if zeros[i].im != 0.0 && poles[j].im != 0.0 => {
                    let (z, p) = (zeros[i], poles[j]);
                    zeros.retain(|x| (x - z).norm() > 0.0 && (x - z.conj()).norm() > 0.0);
                    poles.retain(|x| (x - p).norm() > 0.0 && (x - p.conj()).norm() > 0.0);
                    cancelled = true;
                }
                _ => i += 1,
            }
        }
        if !cancelled {
            return self.clone();
        }
        let mut t = Tf::zpk(&zeros, &poles, k);
        t.delay = self.delay;
        t
    }

    /// Magnitude and continuous phase, prepared once and then cheap for many frequencies.
    pub fn response(&self) -> Response {
        let mut offset = 0.0;
        // Without damping, rounding decides on which side a root lies, and half a turn of phase with it.
        let clean = |roots: Vec<C64>| -> Vec<C64> {
            roots.into_iter().map(|r| if r.re.abs() < 1e-9 * r.norm() { C64::new(0.0, r.im) } else { r }).collect()
        };
        let zeros = clean(self.zeros());
        let poles = clean(self.poles());
        // A complex pair in the right half plane adds a full turn at zero frequency. It is taken out so
        // that the phase starts where one draws it by hand.
        offset -= TAU * zeros.iter().filter(|z| z.re > 0.0 && z.im > 0.0).count() as f64;
        offset += TAU * poles.iter().filter(|p| p.re > 0.0 && p.im > 0.0).count() as f64;
        let k = self.num.first().copied().unwrap_or(0.0) / self.den[0];
        if k < 0.0 {
            offset -= PI;
        }
        Response { tf: self.clone(), zeros, poles, offset }
    }
}

const TAU: f64 = 2.0 * PI;

/// See [`Tf::response`].
pub struct Response {
    tf: Tf,
    zeros: Vec<C64>,
    poles: Vec<C64>,
    offset: f64,
}

impl Response {
    pub fn value(&self, w: f64) -> C64 {
        self.tf.at(w)
    }

    /// Phase in radians without jumps: every pole and zero contributes its own angle, so the result
    /// does not depend on how closely the frequencies are spaced.
    pub fn phase(&self, w: f64) -> f64 {
        let z: f64 = self.zeros.iter().map(|r| root_angle(*r, w)).sum();
        let p: f64 = self.poles.iter().map(|r| root_angle(*r, w)).sum();
        self.offset + z - p - w * self.tf.delay
    }
}

/// Angle of `jw - r`, continuous in `w`.
fn root_angle(r: C64, w: f64) -> f64 {
    let (x, y) = (-r.re, w - r.im);
    if x > 0.0 {
        (y / x).atan()
    } else if x < 0.0 {
        PI + (y / x).atan()
    } else if y >= 0.0 {
        PI / 2.0
    } else {
        -PI / 2.0
    }
}

pub(crate) fn angle_to_infinity(r: C64, w: f64) -> f64 {
    PI / 2.0 - root_angle(r, w)
}

/// Writes a number the way a person would: no trailing zeros, powers of ten only when they help.
pub fn tidy(x: f64) -> String {
    tidy_digits(x, 5)
}

pub fn tidy_digits(x: f64, digits: usize) -> String {
    if x == 0.0 {
        return "0".into();
    }
    if !x.is_finite() {
        return if x.is_nan() { "–".into() } else if x > 0.0 { "∞".into() } else { "-∞".into() };
    }
    let e = x.abs().log10().floor() as i32;
    if !(-4..7).contains(&e) {
        let s = format!("{:.*e}", digits.saturating_sub(1), x);
        let (m, exp) = s.split_once('e').unwrap();
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        return format!("{m}e{exp}");
    }
    let places = (digits as i32 - 1 - e).max(0) as usize;
    let s = format!("{x:.places$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

pub fn poly_text(p: &[f64], var: &str) -> String {
    let n = p.len();
    let mut out = String::new();
    for (i, c) in p.iter().enumerate() {
        if *c == 0.0 {
            continue;
        }
        let power = n - 1 - i;
        let sign = if out.is_empty() { if *c < 0.0 { "-" } else { "" } } else if *c < 0.0 { " - " } else { " + " };
        out.push_str(sign);
        let a = c.abs();
        if power == 0 || (a - 1.0).abs() > 1e-12 {
            out.push_str(&tidy(a));
        }
        match power {
            0 => {}
            1 => out.push_str(var),
            2 => out.push_str(&format!("{var}²")),
            3 => out.push_str(&format!("{var}³")),
            _ => {
                out.push_str(var);
                out.extend(power.to_string().bytes().map(|c| crate::parse::RAISED[usize::from(c - b'0')]));
            }
        }
    }
    if out.is_empty() { "0".into() } else { out }
}

impl fmt::Display for Tf {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let num = poly_text(&self.num, "s");
        let den = poly_text(&self.den, "s");
        let group = |t: &str| if t.contains(" + ") || t.contains(" - ") { format!("({t})") } else { t.to_string() };
        if den == "1" {
            write!(f, "{num}")?;
        } else {
            write!(f, "{} / {}", group(&num), group(&den))?;
        }
        if self.delay > 0.0 {
            write!(f, " · e^(-{}s)", tidy(self.delay))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_is_continuous_and_matches_the_value() {
        let g = Tf::with_delay(&[-2.0, 6.0], &[1.0, 0.2, 4.0, 0.0], 0.3);
        let r = g.response();
        let mut last = r.phase(1e-3);
        for i in 1..4000 {
            let w = 1e-3 * 10f64.powf(i as f64 / 1000.0);
            let p = r.phase(w);
            assert!((p - last).abs() < 0.4, "jump at {w}");
            let d = (p - r.value(w).arg()).rem_euclid(TAU);
            assert!(!(1e-6..=TAU - 1e-6).contains(&d), "{d} at {w}");
            last = p;
        }
    }

    #[test]
    fn pade_keeps_the_delay_at_low_frequency() {
        let g = Tf::with_delay(&[1.0], &[1.0, 1.0], 0.5);
        let p = g.pade(3);
        assert!((g.at(1.0) - p.at(1.0)).norm() < 1e-7);
        assert_eq!(p.delay, 0.0);
    }

    #[test]
    fn minreal_cancels_real_and_complex_pairs() {
        let g = Tf::new(&poly::mul(&[1.0, 2.0], &[1.0, 2.0, 5.0]), &poly::mul(&[1.0, 2.0, 5.0], &poly::mul(&[1.0, 2.0], &[1.0, 7.0])));
        let m = g.minreal(1e-6);
        assert_eq!(m.order(), 1);
        assert!((m.dc_gain() - 1.0 / 7.0).abs() < 1e-9);
    }

    #[test]
    fn reads_like_handwriting() {
        assert_eq!(Tf::with_delay(&[10.0], &[1.0, 2.0, 0.0], 0.05).to_string(), "10 / (s² + 2s) · e^(-0.05s)");
        assert_eq!(tidy(0.000012345), "1.2345e-5");
        assert_eq!(tidy(1500.0), "1500");
    }
}
