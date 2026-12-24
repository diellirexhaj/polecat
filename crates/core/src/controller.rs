//! The controller, once as a transfer function for the plots and once as the exact arithmetic that runs
//! on the chip. Simulation, exported code and firmware all follow [`Digital::step`].

use crate::poly;
use crate::tf::Tf;
use num_complex::Complex64 as C64;
use serde::{Deserialize, Serialize};

/// PID in parallel form: `kp + ki/s + kd·s/(tf·s + 1)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pid {
    pub kp: f64,
    pub ki: f64,
    pub kd: f64,
    /// Time constant of the filter on the derivative, in seconds.
    pub tf: f64,
    /// How much of the reference the proportional part sees, 0 to 1.
    pub b: f64,
    /// The same for the derivative part. 0 avoids a kick when the reference jumps.
    pub c: f64,
}

impl Default for Pid {
    fn default() -> Self {
        Pid { kp: 1.0, ki: 0.0, kd: 0.0, tf: 0.0, b: 1.0, c: 0.0 }
    }
}

impl Pid {
    pub fn new(kp: f64, ki: f64, kd: f64, tf: f64) -> Self {
        Pid { kp, ki, kd, tf, ..Default::default() }
    }

    pub fn is_finite(&self) -> bool {
        [self.kp, self.ki, self.kd, self.tf, self.b, self.c].iter().all(|x| x.is_finite())
    }

    fn weighted(&self, b: f64, c: f64) -> Tf {
        // Over the common denominator s (tf s + 1), without the parts that are not used.
        let filter = if self.kd != 0.0 && self.tf > 0.0 { vec![self.tf, 1.0] } else { vec![1.0] };
        let mut num = poly::mul(&[b * self.kp, self.ki], &filter);
        if self.kd != 0.0 {
            num = poly::add(&num, &[c * self.kd, 0.0, 0.0]);
        }
        let den = poly::mul(&[1.0, 0.0], &filter);
        if self.ki == 0.0 {
            // Every term has a factor s that cancels.
            num.pop();
            return Tf::new(&num, &filter);
        }
        Tf::new(&num, &den)
    }

    /// From the error to the output.
    pub fn transfer(&self) -> Tf {
        self.weighted(1.0, 1.0)
    }

    /// From the reference to the output, with the weights.
    pub fn reference_transfer(&self) -> Tf {
        self.weighted(self.b, self.c)
    }

    /// Integral time of the standard form `kp (1 + 1/(ti s) + td s)`.
    pub fn ti(&self) -> f64 {
        if self.ki == 0.0 { f64::INFINITY } else { self.kp / self.ki }
    }

    pub fn td(&self) -> f64 {
        if self.kp == 0.0 { 0.0 } else { self.kd / self.kp }
    }

    pub fn name(&self) -> &'static str {
        match (self.kp != 0.0, self.ki != 0.0, self.kd != 0.0) {
            (true, true, true) => "PID",
            (true, true, false) => "PI",
            (true, false, true) => "PD",
            (true, false, false) => "P",
            (false, true, false) => "I",
            (false, true, true) => "ID",
            (false, false, true) => "D",
            (false, false, false) => "off",
        }
    }
}

/// Elements for loop shaping. Frequencies are in rad/s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    /// Adds up to `deg` of phase around `w`, with gain 1 at `w`.
    Lead { w: f64, deg: f64 },
    /// Raises the gain below `w` by `ratio`.
    Lag { w: f64, ratio: f64 },
    /// Takes `depth_db` out of a narrow band, against a resonance.
    Notch { w: f64, depth_db: f64, width: f64 },
    /// Butterworth, first or second order.
    Lowpass { w: f64, order: u8 },
    /// Anything else, for example the result of an LQG design.
    Custom { num: Vec<f64>, den: Vec<f64>, label: String },
}

impl Kind {
    pub fn name(&self) -> &str {
        match self {
            Kind::Lead { .. } => "Lead",
            Kind::Lag { .. } => "Lag",
            Kind::Notch { .. } => "Notch",
            Kind::Lowpass { .. } => "Low-pass",
            Kind::Custom { label, .. } => label,
        }
    }

    pub fn transfer(&self) -> Tf {
        match self {
            Kind::Lead { w, deg } => {
                let s = deg.clamp(-85.0, 85.0).to_radians().sin();
                let a = ((1.0 + s) / (1.0 - s)).sqrt();
                Tf::new(&[a / w, 1.0], &[1.0 / w, a])
            }
            Kind::Lag { w, ratio } => Tf::new(&[1.0, *w], &[1.0, w / ratio.max(1e-6)]),
            Kind::Notch { w, depth_db, width } => {
                let inner = width * 10f64.powf(-depth_db / 20.0);
                Tf::new(&[1.0, 2.0 * inner * w, w * w], &[1.0, 2.0 * width * w, w * w])
            }
            Kind::Lowpass { w, order: 1 } => Tf::new(&[*w], &[1.0, *w]),
            Kind::Lowpass { w, .. } => Tf::new(&[w * w], &[1.0, std::f64::consts::SQRT_2 * w, w * w]),
            Kind::Custom { num, den, .. } => Tf::new(num, den),
        }
    }

    /// Frequency that has to stay exact when the block is turned into a digital filter.
    fn warp(&self) -> Option<f64> {
        match self {
            Kind::Lead { w, .. } | Kind::Lag { w, .. } | Kind::Notch { w, .. } | Kind::Lowpass { w, .. } => Some(*w),
            Kind::Custom { .. } => None,
        }
    }

    /// Where the block acts, for its handle in the Bode plot.
    pub fn frequency(&self) -> Option<f64> {
        self.warp()
    }

    pub fn set_frequency(&mut self, new: f64) {
        match self {
            Kind::Lead { w, .. } | Kind::Lag { w, .. } | Kind::Notch { w, .. } | Kind::Lowpass { w, .. } => *w = new,
            Kind::Custom { .. } => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub on: bool,
    pub kind: Kind,
}

/// Adds what is known in advance, so that the feedback only has to correct the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Feedforward {
    pub reference: f64,
    pub velocity: f64,
    pub acceleration: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Controller {
    /// Multiplies everything. This is the gain of the root locus.
    pub gain: f64,
    pub pid_on: bool,
    pub pid: Pid,
    pub blocks: Vec<Block>,
    pub feedforward: Feedforward,
    /// Time constant that smooths the reference, 0 for none.
    pub reference_filter: f64,
}

impl Default for Controller {
    fn default() -> Self {
        Controller {
            gain: 1.0,
            pid_on: true,
            pid: Pid::default(),
            blocks: vec![],
            feedforward: Feedforward::default(),
            reference_filter: 0.0,
        }
    }
}

impl Controller {
    pub fn from_pid(pid: Pid) -> Self {
        Controller { pid, ..Default::default() }
    }

    fn blocks_transfer(&self) -> Tf {
        let on = self.blocks.iter().filter(|b| b.on);
        on.fold(Tf::gain(self.gain), |acc, b| acc.series(&b.kind.transfer()))
    }

    /// From the error to the actuator.
    pub fn transfer(&self) -> Tf {
        let c = self.blocks_transfer();
        if self.pid_on { c.series(&self.pid.transfer()) } else { c }
    }

    /// The same at gain 1, for the root locus.
    pub fn transfer_unit(&self) -> Tf {
        Controller { gain: 1.0, ..self.clone() }.transfer()
    }

    /// From the reference to the actuator, with weights, but without feedforward and reference filter.
    pub fn reference_transfer(&self) -> Tf {
        let c = self.blocks_transfer();
        if self.pid_on { c.series(&self.pid.reference_transfer()) } else { c }
    }

    pub fn has_integral(&self) -> bool {
        self.transfer().integrators() > 0
    }

    /// An integrator outside of the PID part is not protected against windup.
    pub fn unprotected_integral(&self) -> bool {
        self.blocks.iter().any(|b| b.on && b.kind.transfer().integrators() > 0)
    }

    pub fn digital(&self, ts: f64, limits: Limits) -> Result<Recipe, String> {
        if !(ts > 0.0 && ts.is_finite()) {
            return Err("The sample time has to be larger than zero.".into());
        }
        let mut sections = Vec::new();
        for b in self.blocks.iter().filter(|b| b.on) {
            let g = b.kind.transfer();
            if !g.is_valid() {
                return Err(format!("The block \"{}\" has numbers that do not work.", b.kind.name()));
            }
            sections.extend(sections_of(&g, ts, b.kind.warp())?);
        }
        let pid = if self.pid_on { self.pid } else { Pid::default() };
        let blocks_dc = self.blocks_transfer().dc_gain();
        let blocks_dc = if blocks_dc.is_finite() && blocks_dc != 0.0 { blocks_dc } else { 1.0 };
        let back = match limits.anti_windup {
            // Without an integral there is nothing to lead back.
            AntiWindup::BackCalculation if pid.ki != 0.0 => {
                let ti = pid.ti().abs();
                let tt = if pid.kd != 0.0 && ti.is_finite() { (ti * pid.td().abs()).sqrt() } else { ti };
                let tt = if tt.is_finite() { tt.max(ts) } else { 1.0 };
                ts / tt / blocks_dc
            }
            _ => 0.0,
        };
        // Below half a sample the filter would swing from sample to sample instead of smoothing.
        let tf = pid.tf.max(ts / 2.0);
        Ok(Recipe {
            ts,
            gain: self.gain,
            kp: pid.kp,
            ki_half: pid.ki * ts / 2.0,
            d_keep: (2.0 * tf - ts) / (2.0 * tf + ts),
            d_gain: 2.0 * pid.kd / (2.0 * tf + ts),
            b: if self.pid_on { pid.b } else { 1.0 },
            c: pid.c,
            sections,
            u_min: limits.min,
            u_max: limits.max,
            hold: limits.anti_windup == AntiWindup::Hold,
            back,
            integral_sign: (pid.ki * blocks_dc).signum(),
            reference_keep: if self.reference_filter > 0.0 { (-ts / self.reference_filter).exp() } else { 0.0 },
            ff_reference: self.feedforward.reference,
            ff_velocity: self.feedforward.velocity / ts,
            ff_acceleration: self.feedforward.acceleration / (ts * ts),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AntiWindup {
    Off,
    /// Stops the integral while the actuator is at its limit and the error would push it further.
    Hold,
    /// Leads the integral back by the amount that was cut off.
    BackCalculation,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub min: f64,
    pub max: f64,
    pub anti_windup: AntiWindup,
}

impl Limits {
    pub const NONE: Limits = Limits { min: f64::NEG_INFINITY, max: f64::INFINITY, anti_windup: AntiWindup::Off };
}

/// `y = b0 x + b1 x₁ + b2 x₂ - a1 y₁ - a2 y₂`
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Section {
    pub fn at(&self, w: f64, ts: f64) -> C64 {
        let z1 = C64::from_polar(1.0, -w * ts);
        let z2 = z1 * z1;
        (z1 * self.b1 + z2 * self.b2 + self.b0) / (z1 * self.a1 + z2 * self.a2 + 1.0)
    }
}

/// Tustin's method, in pieces of at most second order so that rounding on a small chip does no harm.
pub fn sections_of(g: &Tf, ts: f64, warp: Option<f64>) -> Result<Vec<Section>, String> {
    if g.relative_degree() < 0 {
        return Err("A part of the controller has more zeros than poles, so it cannot be built. Add a filter.".into());
    }
    let k = match warp {
        Some(w) if w * ts < 3.0 => w / (w * ts / 2.0).tan(),
        _ => 2.0 / ts,
    };
    let quads = |roots: Vec<C64>| -> Vec<Vec<f64>> {
        // Complex pairs stay together, real roots are paired by size.
        let mut out: Vec<Vec<f64>> = Vec::new();
        let mut real: Vec<f64> = Vec::new();
        for r in roots {
            if r.im > 0.0 {
                out.push(vec![1.0, -2.0 * r.re, r.norm_sqr()]);
            } else if r.im == 0.0 {
                real.push(r.re);
            }
        }
        real.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
        for p in real.chunks(2) {
            out.push(if p.len() == 2 { vec![1.0, -p[0] - p[1], p[0] * p[1]] } else { vec![1.0, -p[0]] });
        }
        out.sort_by_key(|q| std::cmp::Reverse(q.len()));
        out
    };
    let mut nums = quads(g.zeros());
    let dens = quads(g.poles());
    if g.order() == 0 {
        let b0 = g.num[0] / g.den[0];
        return Ok(vec![Section { b0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }]);
    }
    let gain = g.num[0] / g.den[0];
    let mut out = Vec::new();
    // Never more zeros than poles, and at most one first order part each, so they always fit together.
    nums.resize(dens.len(), vec![1.0]);
    for (i, (n, d)) in nums.iter().zip(&dens).enumerate() {
        let first = if i == 0 { gain } else { 1.0 };
        out.push(bilinear(&poly::scale(n, first), d, k));
    }
    Ok(out)
}

fn bilinear(num: &[f64], den: &[f64], k: f64) -> Section {
    let pad = |p: &[f64]| {
        let mut v = [0.0; 3];
        v[3 - p.len()..].copy_from_slice(p);
        v
    };
    let map = |p: [f64; 3]| {
        let [a, b, c] = p;
        [a * k * k + b * k + c, 2.0 * (c - a * k * k), a * k * k - b * k + c]
    };
    if num.len() <= 2 && den.len() <= 2 {
        // First order stays first order.
        let p = |p: &[f64]| if p.len() == 2 { (p[0], p[1]) } else { (0.0, p[0]) };
        let ((n1, n0), (d1, d0)) = (p(num), p(den));
        let a0 = d1 * k + d0;
        return Section { b0: (n1 * k + n0) / a0, b1: (n0 - n1 * k) / a0, b2: 0.0, a1: (d0 - d1 * k) / a0, a2: 0.0 };
    }
    let (n, d) = (map(pad(num)), map(pad(den)));
    Section { b0: n[0] / d[0], b1: n[1] / d[0], b2: n[2] / d[0], a1: d[1] / d[0], a2: d[2] / d[0] }
}

/// All numbers the chip needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub ts: f64,
    pub gain: f64,
    pub kp: f64,
    /// `ki · ts / 2`
    pub ki_half: f64,
    pub d_keep: f64,
    pub d_gain: f64,
    pub b: f64,
    pub c: f64,
    pub sections: Vec<Section>,
    pub u_min: f64,
    pub u_max: f64,
    pub hold: bool,
    pub back: f64,
    pub integral_sign: f64,
    pub reference_keep: f64,
    pub ff_reference: f64,
    pub ff_velocity: f64,
    pub ff_acceleration: f64,
}

impl Recipe {
    /// Response from the error to the actuator, as the sampled controller really has it.
    pub fn at(&self, w: f64) -> C64 {
        let z1 = C64::from_polar(1.0, -w * self.ts);
        let one = C64::new(1.0, 0.0);
        let mut v = one * self.kp;
        if self.ki_half != 0.0 {
            v += (one + z1) * self.ki_half / (one - z1);
        }
        if self.d_gain != 0.0 {
            v += (one - z1) * self.d_gain / (one - z1 * self.d_keep);
        }
        self.sections.iter().fold(v * self.gain, |v, s| v * s.at(w, self.ts))
    }
}

/// A running controller.
#[derive(Clone, Debug)]
pub struct Digital {
    pub recipe: Recipe,
    r: f64,
    r1: f64,
    r2: f64,
    e1: f64,
    ed1: f64,
    pub integral: f64,
    d: f64,
    s: Vec<[f64; 2]>,
    /// The last sample led to a number that no actuator can use, and it got [`Recipe::calm`] instead.
    pub overflow: bool,
}

impl Recipe {
    /// What the actuator gets when the sensor is broken: nothing, or the closest allowed value.
    pub fn calm(&self) -> f64 {
        0.0_f64.max(self.u_min).min(self.u_max)
    }
}

impl Digital {
    pub fn new(recipe: Recipe) -> Self {
        let n = recipe.sections.len();
        Digital { recipe, r: 0.0, r1: 0.0, r2: 0.0, e1: 0.0, ed1: 0.0, integral: 0.0, d: 0.0, s: vec![[0.0; 2]; n], overflow: false }
    }

    /// Starts calmly at the measured value `y`, with output zero.
    pub fn reset(&mut self, y: f64) {
        let k = &self.recipe;
        self.r = y;
        self.r1 = y;
        self.r2 = y;
        self.e1 = 0.0;
        self.ed1 = (k.c - 1.0) * y;
        self.integral = k.kp * (1.0 - k.b) * y;
        self.d = 0.0;
        self.s.fill([0.0; 2]);
        self.overflow = false;
    }

    /// One sample: reference and measurement in, actuator out.
    pub fn step(&mut self, reference: f64, y: f64) -> f64 {
        let k = &self.recipe;
        // A broken sensor must not move anything, and must not spoil what the controller remembers.
        if !((reference - y).abs() < 1e30) {
            return k.calm();
        }
        self.r = k.reference_keep * self.r + (1.0 - k.reference_keep) * reference;
        let r = self.r;
        let e = r - y;
        let ed = k.c * r - y;
        self.d = k.d_keep * self.d + k.d_gain * (ed - self.ed1);
        let integral = self.integral + k.ki_half * (e + self.e1);
        let mut v = k.kp * (k.b * r - y) + integral + self.d;
        for (q, s) in k.sections.iter().zip(&mut self.s) {
            let out = q.b0 * v + s[0];
            s[0] = q.b1 * v - q.a1 * out + s[1];
            s[1] = q.b2 * v - q.a2 * out;
            v = out;
        }
        v = k.gain * v
            + k.ff_reference * r
            + k.ff_velocity * (r - self.r1)
            + k.ff_acceleration * (r - 2.0 * self.r1 + self.r2);
        self.overflow = !(v.abs() < 1e30);
        if self.overflow {
            return k.calm();
        }
        let u = v.max(k.u_min).min(k.u_max);
        let pushes = (v - u) * e * k.integral_sign > 0.0;
        if !(k.hold && pushes) {
            self.integral = integral + k.back * (u - v);
        }
        self.e1 = e;
        self.ed1 = ed;
        self.r2 = self.r1;
        self.r1 = r;
        u
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_derivative_without_filter_acts_once() {
        let c = Controller::from_pid(Pid::new(4.0, 0.0, 2.0, 0.0));
        let mut d = Digital::new(c.digital(0.01, Limits::NONE).unwrap());
        let u: Vec<f64> = [0.0, 0.001, 0.001, 0.001, 0.001].iter().map(|y| d.step(0.0, *y)).collect();
        for (a, b) in u.iter().zip([0.0, -0.204, -0.004, -0.004, -0.004]) {
            assert!((a - b).abs() < 1e-12, "{u:?}");
        }
    }

    #[test]
    fn back_calculation_leaves_a_controller_without_integral_alone() {
        let c = Controller::from_pid(Pid::new(4.0, 0.0, 0.0, 0.0));
        let limits = |anti_windup| Limits { min: -1.0, max: 1.0, anti_windup };
        let mut d = Digital::new(c.digital(0.01, limits(AntiWindup::BackCalculation)).unwrap());
        (0..50).for_each(|_| assert_eq!(d.step(10.0, 0.0), 1.0));
        assert!((d.step(10.0, 9.9) - 0.4).abs() < 1e-12);
    }

    #[test]
    fn numbers_that_are_none_move_nothing() {
        let c = Controller { gain: 1e300, ..Controller::from_pid(Pid::new(1e300, 0.0, 0.0, 0.0)) };
        let mut d = Digital::new(c.digital(0.01, Limits { min: 2.0, max: 5.0, anti_windup: AntiWindup::Hold }).unwrap());
        assert_eq!(d.step(1.0, 0.0), 2.0);
    }

    fn full() -> Controller {
        Controller {
            gain: 1.7,
            pid_on: true,
            pid: Pid { kp: 2.0, ki: 5.0, kd: 0.1, tf: 0.01, b: 1.0, c: 1.0 },
            blocks: vec![
                Block { on: true, kind: Kind::Lead { w: 20.0, deg: 35.0 } },
                Block { on: true, kind: Kind::Notch { w: 60.0, depth_db: 20.0, width: 0.4 } },
                Block { on: false, kind: Kind::Lag { w: 1.0, ratio: 10.0 } },
                Block { on: true, kind: Kind::Lowpass { w: 150.0, order: 2 } },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn digital_matches_continuous_at_low_frequency() {
        let c = full();
        let d = c.digital(1e-4, Limits::NONE).unwrap();
        for w in [0.5, 5.0, 20.0, 60.0, 200.0] {
            let (a, b) = (c.transfer().at(w), d.at(w));
            assert!((a - b).norm() < 2e-4 * a.norm().max(1.0), "{w}: {a} {b}");
        }
    }

    #[test]
    fn notch_stays_on_its_frequency_when_sampled_slowly() {
        let g = Kind::Notch { w: 60.0, depth_db: 30.0, width: 0.3 };
        let s = sections_of(&g.transfer(), 0.02, Some(60.0)).unwrap();
        assert!((crate::freq::db(s[0].at(60.0, 0.02).norm()) + 30.0).abs() < 1e-6);
    }

    #[test]
    fn stepping_gives_the_frequency_response() {
        let recipe = full().digital(0.002, Limits::NONE).unwrap();
        let mut d = Digital::new(recipe.clone());
        // The integral of a sine that starts at zero has a constant part, so compare two moments half a
        // period apart.
        let w = 2.0 * std::f64::consts::PI * 5.0;
        let n = 100;
        let out: Vec<f64> = (0..5000).map(|i| d.step((w * i as f64 * 0.002).sin(), 0.0)).collect();
        let amp = (0..n)
            .map(|i| (out[4000 + i] - out[4000 + i + n / 2]) / 2.0)
            .fold(0.0_f64, |m, v| m.max(v.abs()));
        assert!((amp / recipe.at(w).norm() - 1.0).abs() < 2e-3, "{amp} {}", recipe.at(w).norm());
    }

    #[test]
    fn starts_without_a_bump() {
        let recipe = full().digital(0.002, Limits::NONE).unwrap();
        let mut d = Digital::new(recipe);
        d.reset(12.0);
        for _ in 0..50 {
            assert!(d.step(12.0, 12.0).abs() < 1e-9);
        }
    }

    #[test]
    fn integral_stops_at_the_limit() {
        let limits = |a| Limits { min: -1.0, max: 1.0, anti_windup: a };
        let c = Controller::from_pid(Pid::new(1.0, 10.0, 0.0, 0.0));
        let grown = |a| {
            let mut d = Digital::new(c.digital(0.01, limits(a)).unwrap());
            for _ in 0..1000 {
                d.step(5.0, 0.0);
            }
            d.integral
        };
        assert!(grown(AntiWindup::Off) > 400.0);
        assert!(grown(AntiWindup::Hold).abs() < 1.0);
        assert!(grown(AntiWindup::BackCalculation).abs() < 5.0);
    }

    #[test]
    fn high_order_blocks_split() {
        let g = Tf::new(&[1.0, 3.0, 2.0], &[1.0, 12.0, 60.0, 300.0, 100.0]);
        let s = sections_of(&g, 0.001, None).unwrap();
        for w in [0.1, 3.0, 30.0] {
            let v = s.iter().fold(C64::new(1.0, 0.0), |v, q| v * q.at(w, 0.001));
            assert!((v - g.at(w)).norm() < 1e-3 * g.at(w).norm());
        }
    }
}
