//! State space models with one input and one output, and the matrix equations for optimal control.

use crate::poly;
use crate::tf::Tf;
use nalgebra::{DMatrix, DVector};
use num_complex::Complex64 as C64;

/// `x' = A x + B u`, `y = C x + D u`. A dead time is not part of it.
#[derive(Clone, Debug)]
pub struct Ss {
    pub a: DMatrix<f64>,
    pub b: DVector<f64>,
    pub c: DVector<f64>,
    pub d: f64,
}

impl Ss {
    /// Controllable canonical form with the states scaled to similar size. `None` when there are more
    /// zeros than poles. The dead time is ignored.
    pub fn from_tf(g: &Tf) -> Option<Ss> {
        let den = poly::trim(&g.den);
        let num = poly::trim(&g.num);
        let n = den.len() - 1;
        if num.len() > den.len() {
            return None;
        }
        let a0 = den[0];
        let den: Vec<f64> = den.iter().map(|c| c / a0).collect();
        let mut full = vec![0.0; n + 1 - num.len()];
        full.extend(num.iter().map(|c| c / a0));
        let d = full[0];
        // Time scale: about the size of the poles.
        let alpha = (1..=n)
            .filter(|k| den[*k] != 0.0)
            .map(|k| den[k].abs().powf(1.0 / k as f64))
            .fold(0.0_f64, f64::max);
        let alpha = if alpha > 0.0 { alpha } else { 1.0 };
        let mut a = DMatrix::zeros(n, n);
        let mut b = DVector::zeros(n);
        let mut c = DVector::zeros(n);
        for i in 0..n {
            if i + 1 < n {
                a[(i, i + 1)] = alpha;
            }
            let k = n - i;
            let shrink = alpha.powi(k as i32 - 1);
            a[(n - 1, i)] = -den[k] / shrink;
            c[i] = (full[k] - d * den[k]) / shrink;
        }
        if n > 0 {
            b[n - 1] = 1.0;
        }
        Some(Ss { a, b, c, d })
    }

    pub fn order(&self) -> usize {
        self.a.nrows()
    }

    /// Back to a transfer function (Faddeev and LeVerrier).
    pub fn to_tf(&self) -> Tf {
        let n = self.order();
        let mut den = vec![1.0];
        let mut num = vec![self.d];
        let mut m = DMatrix::<f64>::identity(n, n);
        for k in 1..=n {
            let am = &self.a * &m;
            let coeff = -am.trace() / k as f64;
            num.push((self.c.transpose() * &m * &self.b)[(0, 0)] + self.d * coeff);
            den.push(coeff);
            m = am + DMatrix::identity(n, n) * coeff;
        }
        Tf::new(&num, &den)
    }

    /// Exact for an input that is held between the samples.
    pub fn sampled(&self, h: f64) -> Sampled {
        let n = self.order();
        let mut m = DMatrix::zeros(n + 1, n + 1);
        m.view_mut((0, 0), (n, n)).copy_from(&(&self.a * h));
        m.view_mut((0, n), (n, 1)).copy_from(&(&self.b * h));
        let e = expm(&m);
        let mut a = Vec::with_capacity(n * n);
        for i in 0..n {
            for j in 0..n {
                a.push(e[(i, j)]);
            }
        }
        Sampled {
            n,
            a,
            b: (0..n).map(|i| e[(i, n)]).collect(),
            c: self.c.iter().copied().collect(),
            d: self.d,
            scratch: vec![0.0; n],
            x: vec![0.0; n],
        }
    }
}

/// A sampled model together with its state, made for long simulations.
#[derive(Clone, Debug)]
pub struct Sampled {
    n: usize,
    a: Vec<f64>,
    b: Vec<f64>,
    c: Vec<f64>,
    d: f64,
    scratch: Vec<f64>,
    pub x: Vec<f64>,
}

impl Sampled {
    /// The matrix, row by row.
    pub fn a(&self) -> &[f64] {
        &self.a
    }

    pub fn b(&self) -> &[f64] {
        &self.b
    }

    pub fn c(&self) -> &[f64] {
        &self.c
    }

    pub fn output(&self, u: f64) -> f64 {
        self.x.iter().zip(&self.c).map(|(x, c)| x * c).sum::<f64>() + self.d * u
    }

    pub fn advance(&mut self, u: f64) {
        for i in 0..self.n {
            let row = &self.a[i * self.n..(i + 1) * self.n];
            self.scratch[i] = row.iter().zip(&self.x).map(|(a, x)| a * x).sum::<f64>() + self.b[i] * u;
        }
        std::mem::swap(&mut self.x, &mut self.scratch);
    }

    pub fn reset(&mut self) {
        self.x.fill(0.0);
    }
}

/// Matrix exponential: scaling, a Padé approximation, squaring.
pub fn expm(m: &DMatrix<f64>) -> DMatrix<f64> {
    let n = m.nrows();
    let norm = (0..n).map(|j| m.column(j).iter().map(|v| v.abs()).sum::<f64>()).fold(0.0, f64::max);
    let squarings = if norm > 0.25 { (norm / 0.25).log2().ceil().min(60.0) as i32 } else { 0 };
    let a = m / 2f64.powi(squarings);
    let q = 7;
    let id = DMatrix::<f64>::identity(n, n);
    let (mut num, mut den, mut power) = (id.clone(), id.clone(), id);
    let mut c = 1.0;
    for k in 1..=q {
        c *= (q + 1 - k) as f64 / (k as f64 * (2 * q + 1 - k) as f64);
        power = &a * power;
        num += &power * c;
        den += &power * if k % 2 == 0 { c } else { -c };
    }
    let mut e = den.lu().solve(&num).unwrap_or(num);
    for _ in 0..squarings {
        e = &e * &e;
    }
    e
}

/// Solves `A'P + PA - P B B' P / r + Q = 0` for the stabilising `P`, through the matrix sign function.
pub fn riccati(a: &DMatrix<f64>, b: &DVector<f64>, q: &DMatrix<f64>, r: f64) -> Result<DMatrix<f64>, String> {
    let n = a.nrows();
    let mut h = DMatrix::zeros(2 * n, 2 * n);
    h.view_mut((0, 0), (n, n)).copy_from(a);
    h.view_mut((0, n), (n, n)).copy_from(&(-(b * b.transpose()) / r));
    h.view_mut((n, 0), (n, n)).copy_from(&(-q));
    h.view_mut((n, n), (n, n)).copy_from(&(-a.transpose()));
    let fail = || "No solution: the weights leave a mode that cannot be controlled or seen.".to_string();
    let mut w = h;
    for _ in 0..100 {
        let lu = w.clone().lu();
        let det: f64 = lu.u().diagonal().iter().map(|d| d.abs().ln()).sum();
        let inv = lu.try_inverse().ok_or_else(fail)?;
        let c = (-det / (2 * n) as f64).exp();
        if !c.is_finite() {
            return Err(fail());
        }
        let next = (&w * c + inv / c) * 0.5;
        let change = (&next - &w).norm() / next.norm();
        w = next;
        if change < 1e-13 {
            break;
        }
    }
    // [W12; W22 + I] P = -[W11 + I; W21]
    let id = DMatrix::<f64>::identity(n, n);
    let mut left = DMatrix::zeros(2 * n, n);
    let mut right = DMatrix::zeros(2 * n, n);
    left.view_mut((0, 0), (n, n)).copy_from(&w.view((0, n), (n, n)));
    left.view_mut((n, 0), (n, n)).copy_from(&(w.view((n, n), (n, n)) + &id));
    right.view_mut((0, 0), (n, n)).copy_from(&(-(w.view((0, 0), (n, n)) + &id)));
    right.view_mut((n, 0), (n, n)).copy_from(&(-w.view((n, 0), (n, n))));
    let p = left.svd(true, true).solve(&right, 1e-14).map_err(|_| fail())?;
    let p = (&p + p.transpose()) * 0.5;
    let residual = a.transpose() * &p + &p * a - &p * b * b.transpose() * &p / r + q;
    let size = q.norm() + (a.transpose() * &p).norm();
    if !p.iter().all(|v| v.is_finite()) || residual.norm() > 1e-5 * size.max(1e-300) {
        return Err(fail());
    }
    Ok(p)
}

/// State feedback `u = -K x` that minimises the integral of `x'Qx + r u²`.
pub fn lqr(a: &DMatrix<f64>, b: &DVector<f64>, q: &DMatrix<f64>, r: f64) -> Result<DVector<f64>, String> {
    Ok(riccati(a, b, q, r)? * b / r)
}

/// Steady state Kalman gain for process noise that enters like `w` and a measurement noise `v`.
pub fn kalman(a: &DMatrix<f64>, c: &DVector<f64>, w: &DMatrix<f64>, v: f64) -> Result<DVector<f64>, String> {
    lqr(&a.transpose(), c, w, v)
}

/// State feedback that puts the closed loop poles at the given places (Ackermann).
pub fn place(a: &DMatrix<f64>, b: &DVector<f64>, poles: &[C64]) -> Result<DVector<f64>, String> {
    let n = a.nrows();
    if poles.len() != n {
        return Err(format!("This system needs {n} poles."));
    }
    let mut ctrl = DMatrix::zeros(n, n);
    let mut col = b.clone();
    for j in 0..n {
        ctrl.set_column(j, &col);
        col = a * col;
    }
    let mut phi = DMatrix::zeros(n, n);
    for c in poly::from_roots(poles) {
        phi = phi * a + DMatrix::identity(n, n) * c;
    }
    let mut last = DVector::zeros(n);
    last[n - 1] = 1.0;
    let row = ctrl.transpose().lu().solve(&last).ok_or("This system cannot be controlled from its input.")?;
    Ok(phi.transpose() * row)
}

pub fn eigenvalues(a: &DMatrix<f64>) -> Vec<C64> {
    let n = a.nrows();
    let c = DVector::zeros(n);
    poly::roots(&Ss { a: a.clone(), b: DVector::zeros(n), c, d: 0.0 }.to_tf_den())
}

impl Ss {
    fn to_tf_den(&self) -> Vec<f64> {
        let n = self.order();
        let mut den = vec![1.0];
        let mut m = DMatrix::<f64>::identity(n, n);
        for k in 1..=n {
            let am = &self.a * &m;
            let coeff = -am.trace() / k as f64;
            den.push(coeff);
            m = am + DMatrix::identity(n, n) * coeff;
        }
        den
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_function_and_back() {
        let g = Tf::new(&[3.0, 200.0, 5.0], &[2.0, 50.0, 4000.0, 900.0]);
        let back = Ss::from_tf(&g).unwrap().to_tf();
        for w in [0.01, 1.0, 40.0, 1e3] {
            assert!((g.at(w) - back.at(w)).norm() < 1e-10 * g.at(w).norm());
        }
    }

    #[test]
    fn sampled_first_order_is_exact() {
        let mut s = Ss::from_tf(&Tf::new(&[2.0], &[0.5, 1.0])).unwrap().sampled(0.1);
        for _ in 0..7 {
            s.advance(1.0);
        }
        assert!((s.output(1.0) - 2.0 * (1.0 - (-1.4_f64).exp())).abs() < 1e-14);
    }

    #[test]
    fn stiff_exponential() {
        let m = DMatrix::from_row_slice(2, 2, &[-1000.0, 0.0, 1.0, -0.5]);
        let e = expm(&m);
        assert!((e[(1, 1)] - (-0.5_f64).exp()).abs() < 1e-12);
        assert!(e[(0, 0)].abs() < 1e-12);
    }

    #[test]
    fn double_integrator_has_a_known_answer() {
        // Q = I, r = 1 gives K = [1, √3].
        let a = DMatrix::from_row_slice(2, 2, &[0.0, 1.0, 0.0, 0.0]);
        let b = DVector::from_vec(vec![0.0, 1.0]);
        let k = lqr(&a, &b, &DMatrix::identity(2, 2), 1.0).unwrap();
        assert!((k[0] - 1.0).abs() < 1e-10 && (k[1] - 3f64.sqrt()).abs() < 1e-10, "{k}");
    }

    #[test]
    fn placed_poles_are_where_they_should_be() {
        let g = Ss::from_tf(&Tf::new(&[1.0], &[1.0, 3.0, -4.0, 1.0])).unwrap();
        let want = [C64::new(-2.0, 3.0), C64::new(-2.0, -3.0), C64::new(-5.0, 0.0)];
        let k = place(&g.a, &g.b, &want).unwrap();
        let got = eigenvalues(&(&g.a - &g.b * k.transpose()));
        for w in want {
            assert!(got.iter().any(|g| (g - w).norm() < 1e-6), "{got:?}");
        }
    }
}
