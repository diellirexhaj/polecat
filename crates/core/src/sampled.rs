//! The loop as the chip really closes it: the machine between two samples is exact, and the controller is
//! the recipe that runs. The curves with an added dead time are close to this as long as the chip is fast.

use crate::controller::Recipe;
use crate::ss::{Sampled, Ss};
use crate::tf::Tf;
use nalgebra::linalg::{Schur, balancing};
use nalgebra::{DMatrix, DVector};
use num_complex::Complex64 as C64;

/// Larger loops take too long. They have a long dead time, and then the chip is fast compared with it.
const LARGEST: usize = 60;

pub struct SampledLoop<'a> {
    recipe: &'a Recipe,
    order: usize,
    /// The machine from a sample to the moment when a new value reaches it, and from there on.
    early: Sampled,
    late: Sampled,
    /// Whole samples of dead time.
    whole: usize,
}

impl<'a> SampledLoop<'a> {
    /// `compute` is the part of a sample that passes until the actuator gets its value.
    pub fn new(plant: &Tf, recipe: &'a Recipe, compute: f64) -> Option<SampledLoop<'a>> {
        let ts = recipe.ts;
        let samples = plant.delay / ts + compute.clamp(0.0, 1.0);
        let whole = (samples * (1.0 + 1e-12)).floor();
        let first = (samples - whole).max(0.0) * ts;
        let ss = Ss::from_tf(plant)?;
        let l = SampledLoop { recipe, order: ss.order(), early: ss.sampled(first), late: ss.sampled(ts - first), whole: whole.min(1e6) as usize };
        (l.states() <= LARGEST).then_some(l)
    }

    fn states(&self) -> usize {
        self.order + self.whole + 1 + 3 + 2 * self.recipe.sections.len()
    }

    /// One sample without a reference: machine, values on their way, measurement and memory of the controller.
    fn step(&mut self, state: &mut [f64]) {
        let k = self.recipe;
        let (x, rest) = state.split_at_mut(self.order);
        let (line, rest) = rest.split_at_mut(self.whole + 1);
        let (pid, filters) = rest.split_at_mut(3);
        let [before, integral, d] = pid else { return };
        self.early.x.copy_from_slice(x);
        let y = self.early.output(0.0);
        // A sum that nothing enters or leaves would be a pole at 1 that does not exist.
        *integral = if k.ki_half == 0.0 { 0.0 } else { *integral - k.ki_half * (y + *before) };
        *d = k.d_keep * *d - k.d_gain * (y - *before);
        *before = y;
        let mut v = *integral + *d - k.kp * y;
        for (q, s) in k.sections.iter().zip(filters.chunks_mut(2)) {
            let out = q.b0 * v + s[0];
            s[0] = q.b1 * v - q.a1 * out + s[1];
            s[1] = q.b2 * v - q.a2 * out;
            v = out;
        }
        self.early.advance(line[0]);
        self.late.x.copy_from_slice(&self.early.x);
        line.rotate_left(1);
        line[self.whole] = k.gain * v;
        self.late.advance(line[0]);
        x.copy_from_slice(&self.late.x);
    }

    /// Poles of the closed loop in the z plane. Inside of the unit circle means stable.
    pub fn poles(&mut self) -> Option<Vec<C64>> {
        let n = self.states();
        let mut m = DMatrix::zeros(n, n);
        for j in 0..n {
            let mut state = vec![0.0; n];
            state[j] = 1.0;
            self.step(&mut state);
            m.set_column(j, &DVector::from_vec(state));
        }
        if !m.iter().all(|v| v.is_finite()) {
            return None;
        }
        balancing::balance_parlett_reinsch(&mut m);
        Some(Schur::try_new(m, f64::EPSILON, 10_000)?.complex_eigenvalues().iter().copied().collect())
    }

    /// The open loop at a frequency below half of the sampling rate.
    pub fn open(&self, w: f64) -> Option<C64> {
        let n = self.order;
        let z = C64::from_polar(1.0, w * self.recipe.ts);
        let square = |s: &Sampled| DMatrix::from_row_slice(n, n, s.a()).map(|v| C64::new(v, 0.0));
        let column = |s: &Sampled| DVector::from_row_slice(s.b()).map(|v| C64::new(v, 0.0));
        let (late, early) = (square(&self.late), square(&self.early));
        let input = &late * column(&self.early) / z + column(&self.late);
        let x = (DMatrix::from_diagonal_element(n, n, z) - late * early).lu().solve(&input)?;
        let y: C64 = x.iter().zip(self.late.c()).map(|(x, c)| x * c).sum();
        Some(y / z.powu(self.whole as u32) * self.recipe.at(w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::{Controller, Limits, Pid};
    use crate::parse::parse;
    use crate::sim::{Reality, Scenario, simulate};

    fn radius(g: &Tf, c: &Controller, ts: f64, compute: f64) -> f64 {
        let k = c.digital(ts, Limits::NONE).unwrap();
        SampledLoop::new(g, &k, compute).unwrap().poles().unwrap().iter().map(|z| z.norm()).fold(0.0, f64::max)
    }

    #[test]
    fn a_first_order_loop_follows_the_formula() {
        // x' = -x + u with u = -k x, held for T: z = e^-T - k (1 - e^-T)
        let g = parse("1/(s+1)").unwrap();
        for (k, ts) in [(1.0, 0.1), (5.0, 0.3), (30.0, 0.1)] {
            let e = f64::exp(-ts);
            let want = (e - k * (1.0 - e)).abs();
            assert!((radius(&g, &Controller::from_pid(Pid::new(k, 0.0, 0.0, 0.0)), ts, 0.0) - want).abs() < 1e-12);
        }
    }

    #[test]
    fn the_verdict_agrees_with_the_simulation() {
        let mut rng = crate::sim::Rng(11);
        let mut seen = [0, 0];
        for _ in 0..300 {
            let mut r = |a: f64, b: f64| a * (b / a).powf(rng.unit());
            let (t1, t2, dead) = (r(0.05, 2.0), r(0.01, 1.0), r(0.001, 0.5));
            let g = Tf::with_delay(&[1.0], &crate::poly::mul(&[t1, 1.0], &[t2, 1.0]), dead);
            let c = Controller::from_pid(Pid::new(r(0.2, 30.0), r(0.1, 30.0), r(0.001, 1.0), r(0.001, 0.1)));
            let (ts, compute) = (r(0.02, 0.4), r(0.01, 1.0));
            let size = radius(&g, &c, ts, compute);
            if (size - 1.0).abs() < 0.02 {
                continue;
            }
            // The simulator works in tenths of a sample.
            let compute = (compute * 10.0).round() / 10.0;
            if (radius(&g, &c, ts, compute) - 1.0).abs() < 0.02 {
                continue;
            }
            let size = radius(&g, &c, ts, compute);
            let real = Reality { sample: ts, compute, limits_on: false, ..Default::default() };
            let t = simulate(&g, None, &c, &real, &Scenario { duration: 800.0 * ts, ..Default::default() }).unwrap();
            let far = |a: usize, b: usize| t.y[a.min(t.len() - 1)..b.min(t.len())].iter().fold(0.0_f64, |m, y| m.max((y - 1.0).abs()));
            let grows = t.diverged || far(700, 800) > far(300, 400) + 1e-9;
            assert_eq!(grows, size > 1.0, "{size} {g} {:?} {ts} {compute}", c.pid);
            seen[usize::from(grows)] += 1;
        }
        assert!(seen[0] > 50 && seen[1] > 50, "{seen:?}");
    }

    #[test]
    fn the_open_loop_is_close_to_the_drawn_one_when_the_chip_is_fast() {
        let g = parse("20 exp(-0.013s)/((s+1)(s+7))").unwrap();
        let c = Controller::from_pid(Pid::new(3.0, 2.0, 0.4, 0.02));
        let k = c.digital(1e-3, Limits::NONE).unwrap();
        let l = SampledLoop::new(&g, &k, 0.4).unwrap();
        let mut drawn = c.transfer().series(&g);
        drawn.delay += 0.9e-3;
        for w in [0.1, 1.0, 10.0, 60.0] {
            let (a, b) = (l.open(w).unwrap(), drawn.at(w));
            assert!((a - b).norm() < 1e-3 * b.norm(), "{w}: {a} {b}");
        }
    }
}
