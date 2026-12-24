//! Time simulation of the whole loop: once as the textbook sees it, once with everything a real machine
//! adds, like limits, sampling, a coarse encoder, noise, stiction and play.

use crate::controller::{AntiWindup, Controller, Digital, Limits};
use crate::plants::{Machine, Ode};
use crate::ss::{Sampled, Ss};
use crate::tf::Tf;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Small random generator (SplitMix64), the same on every computer.
#[derive(Clone, Debug)]
pub struct Rng(pub u64);

impl Rng {
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// -1 … 1
    pub fn both(&mut self) -> f64 {
        2.0 * self.unit() - 1.0
    }

    pub fn normal(&mut self) -> f64 {
        let r = (-2.0 * (1.0 - self.unit()).ln()).sqrt();
        r * (std::f64::consts::TAU * self.unit()).cos()
    }
}

/// What the real machine has and the formula has not. Zero switches a part off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reality {
    /// Sample time of the controller in seconds.
    pub sample: f64,
    /// Time between measuring and moving, as a part of the sample time.
    pub compute: f64,
    /// Random variation of the sample time, as a part of it.
    pub jitter: f64,
    pub limits_on: bool,
    pub u_min: f64,
    pub u_max: f64,
    /// Fastest change of the actuator per second.
    pub slew: f64,
    /// Input below which nothing moves, as a motor with stiction.
    pub dead_zone: f64,
    /// Smallest step of the sensor.
    pub resolution: f64,
    /// Standard deviation of the noise of the sensor.
    pub noise: f64,
    /// Play in the gears, in units of the output.
    pub backlash: f64,
    pub anti_windup: AntiWindup,
    /// Use the real equations of the machine when there are some.
    pub nonlinear: bool,
    pub seed: u64,
}

impl Default for Reality {
    fn default() -> Self {
        Reality {
            sample: 0.001,
            compute: 0.5,
            jitter: 0.0,
            limits_on: true,
            u_min: -10.0,
            u_max: 10.0,
            slew: 0.0,
            dead_zone: 0.0,
            resolution: 0.0,
            noise: 0.0,
            backlash: 0.0,
            anti_windup: AntiWindup::Hold,
            nonlinear: true,
            seed: 1,
        }
    }
}

impl Reality {
    pub fn limits(&self) -> Limits {
        if self.limits_on {
            Limits { min: self.u_min, max: self.u_max, anti_windup: self.anti_windup }
        } else {
            Limits::NONE
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    Step,
    Square,
    Ramp,
    Sine,
    /// There with limited speed and acceleration, and back.
    Trapezoid,
    /// Like the trapezoid, with a soft start and stop.
    SCurve,
    /// Only the disturbance, the reference stays at zero.
    Hold,
}

impl Shape {
    pub const ALL: [Shape; 7] =
        [Shape::Step, Shape::Square, Shape::Ramp, Shape::Sine, Shape::Trapezoid, Shape::SCurve, Shape::Hold];

    pub fn name(self) -> &'static str {
        match self {
            Shape::Step => "Step",
            Shape::Square => "Square wave",
            Shape::Ramp => "Ramp",
            Shape::Sine => "Sine",
            Shape::Trapezoid => "Move, trapezoid",
            Shape::SCurve => "Move, S-curve",
            Shape::Hold => "Hold still",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub shape: Shape,
    pub size: f64,
    pub duration: f64,
    /// Step of the load at the input of the machine, in units of the actuator.
    pub load: f64,
    /// When the load comes, as a part of the duration.
    pub load_at: f64,
    /// Length of one period or of one move, as a part of the duration.
    pub period: f64,
}

impl Default for Scenario {
    fn default() -> Self {
        Scenario { shape: Shape::Step, size: 1.0, duration: 1.0, load: 0.0, load_at: 0.6, period: 0.4 }
    }
}

impl Scenario {
    pub fn reference(&self, t: f64) -> f64 {
        let period = (self.period * self.duration).max(1e-12);
        let a = self.size;
        match self.shape {
            Shape::Step => a,
            Shape::Hold => 0.0,
            Shape::Square => if (t / period).fract() < 0.5 { a } else { 0.0 },
            Shape::Ramp => a * (t / period).min(1.0),
            Shape::Sine => a * (std::f64::consts::TAU * t / period).sin(),
            // Thirds: speeding up, constant speed, slowing down.
            Shape::Trapezoid => a * mv(t / period, |x| {
                let v = 1.5;
                if x < 1.0 / 3.0 {
                    1.5 * v * x * x
                } else if x < 2.0 / 3.0 {
                    v * (x - 1.0 / 6.0)
                } else {
                    1.0 - 1.5 * v * (1.0 - x) * (1.0 - x)
                }
            }),
            // Polynomial with zero speed, acceleration and jerk at both ends.
            Shape::SCurve => a * mv(t / period, |x| x.powi(4) * (35.0 - 84.0 * x + 70.0 * x * x - 20.0 * x.powi(3))),
        }
    }

    pub fn load_time(&self) -> f64 {
        self.load_at * self.duration
    }

    pub fn load(&self, t: f64) -> f64 {
        if self.load != 0.0 && t >= self.load_time() { self.load } else { 0.0 }
    }
}

fn mv(x: f64, profile: impl Fn(f64) -> f64) -> f64 {
    if x < 1.0 {
        profile(x)
    } else if x < 1.25 {
        1.0
    } else if x < 2.25 {
        1.0 - profile(x - 1.25)
    } else {
        0.0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub t: Vec<f64>,
    pub r: Vec<f64>,
    pub y: Vec<f64>,
    pub u: Vec<f64>,
    /// `true` when the loop ran away and the simulation stopped.
    pub diverged: bool,
}

impl Trace {
    pub fn with_capacity(n: usize) -> Self {
        let v = || Vec::with_capacity(n);
        Trace { t: v(), r: v(), y: v(), u: v(), diverged: false }
    }

    pub fn push(&mut self, t: f64, r: f64, y: f64, u: f64) {
        self.t.push(t);
        self.r.push(r);
        self.y.push(y);
        self.u.push(u);
    }

    pub fn len(&self) -> usize {
        self.t.len()
    }

    pub fn is_empty(&self) -> bool {
        self.t.is_empty()
    }
}

/// A machine that moves in small steps of time.
pub enum Body {
    /// `line` holds what is still on its way through the dead time; `part` is the rest below one step.
    Linear { model: Sampled, line: VecDeque<f64>, part: f64, last: f64 },
    Real { ode: Ode, params: Vec<f64>, x: Vec<f64>, h: f64, work: [Vec<f64>; 5] },
}

impl Body {
    pub fn linear(g: &Tf, h: f64) -> Result<Body, String> {
        let ss = Ss::from_tf(g).ok_or("The machine has more zeros than poles, so it cannot be simulated.")?;
        let steps = g.delay / h * (1.0 + 1e-12);
        if steps > 5e6 {
            return Err("The dead time is far too long for this sample time.".into());
        }
        let whole = steps.floor();
        let line = VecDeque::from(vec![0.0; whole as usize]);
        Ok(Body::Linear { model: ss.sampled(h), line, part: (steps - whole).max(0.0), last: 0.0 })
    }

    pub fn real(machine: &Machine, params: &[f64], h: f64) -> Option<Body> {
        let ode = machine.ode()?;
        let v = || vec![0.0; ode.states];
        Some(Body::Real { ode, params: params.to_vec(), x: v(), h, work: [v(), v(), v(), v(), v()] })
    }

    pub fn output(&self) -> f64 {
        match self {
            Body::Linear { model, .. } => model.output(0.0),
            Body::Real { ode, params, x, .. } => (ode.output)(params, x),
        }
    }

    pub fn advance(&mut self, u: f64) {
        match self {
            Body::Linear { model, line, part, last } => {
                line.push_back(u);
                let u = line.pop_front().unwrap();
                model.advance((1.0 - *part) * u + *part * *last);
                *last = u;
            }
            Body::Real { ode, params, x, h, work } => {
                let [k1, k2, k3, k4, tmp] = work;
                let shifted = |tmp: &mut Vec<f64>, x: &[f64], k: &[f64], a: f64| {
                    for i in 0..x.len() {
                        tmp[i] = x[i] + a * k[i];
                    }
                };
                (ode.rate)(params, x, u, k1);
                shifted(tmp, x, k1, *h / 2.0);
                (ode.rate)(params, tmp, u, k2);
                shifted(tmp, x, k2, *h / 2.0);
                (ode.rate)(params, tmp, u, k3);
                shifted(tmp, x, k3, *h);
                (ode.rate)(params, tmp, u, k4);
                for i in 0..x.len() {
                    x[i] += *h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]);
                }
            }
        }
    }
}

/// The machine behind its imperfect actuator and sensor, seen from the controller.
pub struct Rig {
    body: Body,
    h: f64,
    steps: usize,
    delay_steps: usize,
    reality: Reality,
    u_now: f64,
    u_next: f64,
    slewed: f64,
    played: f64,
    rng: Rng,
}

impl Rig {
    pub fn new(plant: &Tf, machine: Option<(&Machine, &[f64])>, reality: &Reality) -> Result<Rig, String> {
        let ts = reality.sample;
        if !(ts > 0.0 && ts.is_finite()) {
            return Err("The sample time has to be larger than zero.".into());
        }
        // Small enough for the fastest pole of the machine and for the delay of the computer.
        let fastest = plant.poles().iter().map(|p| p.norm()).fold(0.0, f64::max);
        let real = machine.filter(|(m, _)| reality.nonlinear && m.ode().is_some());
        let mut steps = 10.0_f64;
        if plant.delay > 0.0 {
            steps = steps.max(ts / plant.delay * 20.0).min(2000.0);
        }
        if real.is_some() {
            steps = steps.max(ts * fastest * 8.0).min(50_000.0);
        }
        let steps = steps as usize;
        let h = ts / steps as f64;
        let body = match real {
            Some((m, v)) => Body::real(m, v, h).unwrap(),
            None => Body::linear(plant, h)?,
        };
        Ok(Rig {
            body,
            h,
            steps,
            delay_steps: (reality.compute.clamp(0.0, 1.0) * steps as f64).round() as usize,
            reality: *reality,
            u_now: 0.0,
            u_next: 0.0,
            slewed: 0.0,
            played: 0.0,
            rng: Rng(reality.seed),
        })
    }

    /// What the sensor says.
    pub fn measure(&mut self) -> f64 {
        let r = &self.reality;
        let mut y = self.played;
        if r.noise > 0.0 {
            y += r.noise * self.rng.normal();
        }
        if r.resolution > 0.0 {
            y = (y / r.resolution).round() * r.resolution;
        }
        y
    }

    /// Where the machine really is.
    pub fn position(&self) -> f64 {
        self.played
    }

    /// Runs one sample with the new command `u` and a load on top.
    pub fn run(&mut self, u: f64, load: f64) {
        let r = self.reality;
        self.u_next = if r.limits_on { u.max(r.u_min).min(r.u_max) } else { u };
        let mut steps = self.steps;
        if r.jitter > 0.0 {
            steps = ((steps as f64) * (1.0 + r.jitter * self.rng.both())).round().max(1.0) as usize;
        }
        for i in 0..steps {
            if i == self.delay_steps.min(steps - 1) {
                self.u_now = self.u_next;
            }
            self.slewed = if r.slew > 0.0 {
                let most = r.slew * self.h;
                self.slewed + (self.u_now - self.slewed).clamp(-most, most)
            } else {
                self.u_now
            };
            let total = self.slewed + load;
            let acts = if r.dead_zone > 0.0 { total.signum() * (total.abs() - r.dead_zone).max(0.0) } else { total };
            self.body.advance(acts);
            let y = self.body.output();
            let half = r.backlash / 2.0;
            self.played = if half > 0.0 { self.played.max(y - half).min(y + half) } else { y };
        }
    }

    pub fn actuator(&self) -> f64 {
        self.u_now
    }
}

const FAR: f64 = 1e9;

/// The loop with sampled controller and all flaws of `reality`.
pub fn simulate(
    plant: &Tf,
    machine: Option<(&Machine, &[f64])>,
    controller: &Controller,
    reality: &Reality,
    scenario: &Scenario,
) -> Result<Trace, String> {
    let mut rig = Rig::new(plant, machine, reality)?;
    let mut c = Digital::new(controller.digital(reality.sample, reality.limits())?);
    let n = (scenario.duration / reality.sample).round().clamp(1.0, 400_000.0) as usize;
    let far = FAR * (scenario.size.abs() + scenario.load.abs() + 1e-6);
    let mut out = Trace::with_capacity(n + 1);
    for i in 0..=n {
        let t = i as f64 * reality.sample;
        let r = scenario.reference(t);
        let y = rig.measure();
        let u = c.step(r, y);
        out.push(t, r, rig.position(), u);
        if !(y.abs() < far) {
            out.diverged = true;
            break;
        }
        rig.run(u, scenario.load(t));
    }
    Ok(out)
}

/// The loop as the textbook sees it: continuous, linear, without limits.
pub fn simulate_ideal(plant: &Tf, controller: &Controller, scenario: &Scenario) -> Result<Trace, String> {
    let c = controller.transfer();
    if c.relative_degree() < 0 && plant.relative_degree() + c.relative_degree() < 0 {
        return Err("The controller has more zeros than poles. Give the derivative a filter.".into());
    }
    let l = c.series(plant);
    let fastest = l.closed_loop(2).poles().iter().map(|p| p.norm()).filter(|w| w.is_finite()).fold(0.0, f64::max);
    let need = scenario.duration * fastest * 12.0;
    if need > 60_000.0 {
        if let Some(t) = simulate_fast(plant, controller, scenario) {
            return Ok(t);
        }
        if need > 360_000.0 {
            return Err("This loop is far too fast to follow it for so long. Choose a shorter time.".into());
        }
    }
    let n = need.clamp(4000.0, 60_000.0);
    let h = scenario.duration / n;
    let mut body = Body::linear(plant, h)?;
    let mut k = Digital::new(controller.digital(h, Limits::NONE)?);
    let far = FAR * (scenario.size.abs() + scenario.load.abs() + 1e-6);
    let mut before = None;
    let mut out = Trace::with_capacity(n as usize + 1);
    for i in 0..=n as usize {
        let t = i as f64 * h;
        let r = scenario.reference(t);
        let y = body.output();
        let u = k.step(r, y);
        out.push(t, r, y, u);
        if !(y.abs() < far) {
            out.diverged = true;
            break;
        }
        // Holding a value for one step is half a step of delay. Looking ahead by as much removes it.
        body.advance(u + 0.5 * (u - before.unwrap_or(u)) + scenario.load(t));
        before = Some(u);
    }
    Ok(out)
}

/// The same for loops that are over in a tiny part of the time: the closed loop as a whole, exact at every
/// point however far they lie apart. Only the dead time is approximated.
fn simulate_fast(plant: &Tf, controller: &Controller, scenario: &Scenario) -> Option<Trace> {
    let (c, cr, g) = (controller.transfer(), controller.reference_transfer(), plant.pade(4));
    if c.den != cr.den {
        return None;
    }
    let mul = crate::poly::mul;
    let den = crate::poly::add(&mul(&c.den, &g.den), &mul(&c.num, &g.num));
    let h = scenario.duration / 4000.0;
    let part = |a: &[f64], b: &[f64]| Some(Ss::from_tf(&Tf::new(&mul(a, b), &den))?.sampled(h));
    let (mut y_r, mut y_d) = (part(&cr.num, &g.num)?, part(&g.num, &c.den)?);
    let (mut u_r, mut u_d) = (part(&cr.num, &g.den)?, part(&c.num, &g.num)?);
    let keep = if controller.reference_filter > 0.0 { (-h / controller.reference_filter).exp() } else { 0.0 };
    let f = &controller.feedforward;
    let far = FAR * (scenario.size.abs() + scenario.load.abs() + 1e-6);
    let (mut r0, mut r1, mut r2) = (0.0, 0.0, 0.0);
    let mut out = Trace::with_capacity(4001);
    for i in 0..=4000 {
        let t = i as f64 * h;
        let r = scenario.reference(t);
        r0 = keep * r0 + (1.0 - keep) * r;
        let ahead = f.reference * r0 + f.velocity * (r0 - r1) / h + f.acceleration * (r0 - 2.0 * r1 + r2) / (h * h);
        (r2, r1) = (r1, r0);
        let d = ahead + scenario.load(t);
        let y = y_r.output(r0) + y_d.output(d);
        out.push(t, r, y, ahead + u_r.output(r0) - u_d.output(d));
        if !(y.abs() < far) {
            out.diverged = true;
            break;
        }
        for (s, x) in [(&mut y_r, r0), (&mut y_d, d), (&mut u_r, r0), (&mut u_d, d)] {
            s.advance(x);
        }
    }
    Some(out)
}

/// Response of a transfer function alone to a unit step.
pub fn step_response(g: &Tf, duration: f64, n: usize) -> Result<Trace, String> {
    let h = duration / n as f64;
    let mut body = Body::linear(g, h)?;
    let feedthrough = if g.relative_degree() == 0 && g.delay == 0.0 { g.num[0] / g.den[0] } else { 0.0 };
    let mut out = Trace::with_capacity(n + 1);
    for i in 0..=n {
        out.push(i as f64 * h, 1.0, body.output() + feedthrough, 1.0);
        body.advance(1.0);
    }
    Ok(out)
}

/// Numbers that describe a response to a step of the reference, and to the load that follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StepInfo {
    /// From 10 % to 90 % of the end value.
    pub rise: Option<f64>,
    /// Until it stays within 2 % of the end value.
    pub settling: Option<f64>,
    /// Where it ends, as a part of the step. 1 when it is still moving then.
    pub end: f64,
    /// How far it goes beyond that, in percent of it.
    pub overshoot: f64,
    /// What remains at the end, percent of the step.
    pub error: f64,
    /// Integral of the absolute error.
    pub iae: f64,
    pub u_peak: f64,
    pub u_rms: f64,
    /// Largest deviation after the load came.
    pub load_peak: Option<f64>,
    /// Time until the deviation is back within 2 % of the step.
    pub load_recovery: Option<f64>,
}

pub fn step_info(trace: &Trace, scenario: &Scenario) -> Option<StepInfo> {
    let n = trace.len();
    if trace.diverged || n < 10 || scenario.shape != Shape::Step || scenario.size == 0.0 {
        return None;
    }
    let size = scenario.size;
    let split = if scenario.load != 0.0 {
        trace.t.partition_point(|t| *t < scenario.load_time()).clamp(5, n)
    } else {
        n
    };
    let y: Vec<f64> = trace.y.iter().map(|y| y / size).collect();
    let first = &y[..split];
    // A loop without integral does not end at the target. Everything is measured against where it ends,
    // as in the textbooks, as long as it has come to rest there and that is clearly another place.
    let late = &first[first.len() - (first.len() / 10).max(1)..];
    let (lo, hi) = late.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| (a.min(*y), b.max(*y)));
    let middle = late.iter().sum::<f64>() / late.len() as f64;
    let end = if hi - lo < 0.01 && middle > 0.05 && (middle - 1.0).abs() > 0.02 { middle } else { 1.0 };
    let cross = |level: f64| first.iter().position(|y| *y >= level * end);
    let rise = match (cross(0.1), cross(0.9)) {
        (Some(a), Some(b)) => Some(trace.t[b] - trace.t[a]),
        _ => None,
    };
    let settled = |part: &[f64], from: usize| -> Option<f64> {
        let last_out = part.iter().rposition(|y| (y - end).abs() > 0.02 * end);
        match last_out {
            None => Some(0.0),
            Some(i) if i + 1 < part.len() => Some(trace.t[from + i + 1] - trace.t[from]),
            _ => None,
        }
    };
    let dt = |i: usize| if i + 1 < n { trace.t[i + 1] - trace.t[i] } else { 0.0 };
    let peak = first.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let tail = &first[first.len() - (first.len() / 50).max(1)..];
    let after = &y[split..];
    let total = trace.t[n - 1] - trace.t[0];
    Some(StepInfo {
        rise,
        settling: settled(first, 0),
        end,
        overshoot: ((peak / end - 1.0) * 100.0).max(0.0),
        error: (1.0 - tail.iter().sum::<f64>() / tail.len() as f64) * 100.0,
        iae: (0..n).map(|i| (trace.r[i] - trace.y[i]).abs() * dt(i)).sum(),
        u_peak: trace.u.iter().fold(0.0_f64, |m, u| m.max(u.abs())),
        u_rms: ((0..n).map(|i| trace.u[i] * trace.u[i] * dt(i)).sum::<f64>() / total).sqrt(),
        load_peak: (!after.is_empty()).then(|| after.iter().map(|y| ((y - end) * size).abs()).fold(0.0, f64::max)),
        load_recovery: (!after.is_empty()).then(|| settled(after, split)).flatten(),
    })
}

/// A time that shows the whole story of a loop, from its slowest and fastest parts.
pub fn natural_duration(plant: &Tf, controller: &Controller) -> f64 {
    let l = controller.transfer().series(plant);
    let poles = l.closed_loop(2).poles();
    let slowest = poles.iter().filter(|p| p.re < 0.0).map(|p| -p.re).fold(f64::INFINITY, f64::min);
    let crossover = crate::freq::margins(&l).crossover();
    let by_pole = if slowest.is_finite() { 6.0 / slowest } else { 10.0 };
    // A very slow pole next to a zero hardly shows, so do not wait for it forever.
    let t = match crossover {
        Some(w) => by_pole.clamp(8.0 / w, 60.0 / w),
        None => by_pole,
    };
    round_nicely(t * 2.0 + 4.0 * plant.delay)
}

/// Up to 1, 2, 5, 10 …
pub fn round_nicely(x: f64) -> f64 {
    if !(x > 0.0 && x.is_finite()) {
        return 1.0;
    }
    let base = 10f64.powf(x.log10().floor());
    let m = x / base;
    let m = [1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0].into_iter().find(|v| *v >= m - 1e-9).unwrap_or(10.0);
    m * base
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Pid;
    use crate::parse::parse;

    #[test]
    fn second_order_loop_follows_the_formula() {
        // wn = 2, zeta = 0.5
        let g = parse("4/(s(s+2))").unwrap();
        let s = Scenario { duration: 6.0, ..Default::default() };
        let t = simulate_ideal(&g, &Controller::from_pid(Pid::new(1.0, 0.0, 0.0, 0.0)), &s).unwrap();
        let wd = 2.0 * 0.75f64.sqrt();
        for i in (0..t.len()).step_by(97) {
            let x = t.t[i];
            let want = 1.0 - (-x).exp() * ((wd * x).cos() + (wd * x).sin() / 3f64.sqrt());
            assert!((t.y[i] - want).abs() < 1e-5, "{x}: {} {want}", t.y[i]);
        }
        let info = step_info(&t, &s).unwrap();
        assert!((info.overshoot - 16.30).abs() < 0.3, "{info:?}");
    }

    /// 4/(s+1)² with kp 1 ends at 0.8 and swings as wn = √5, zeta = 1/√5 says.
    #[test]
    fn overshoot_is_measured_from_where_it_ends() {
        let g = parse("4/(s+1)^2").unwrap();
        let s = Scenario { duration: 12.0, ..Default::default() };
        let i = step_info(&simulate_ideal(&g, &Controller::from_pid(Pid::new(1.0, 0.0, 0.0, 0.0)), &s).unwrap(), &s).unwrap();
        let want = 100.0 * (-std::f64::consts::PI / 2.0_f64).exp();
        assert!((i.overshoot - want).abs() < 0.1 && (i.end - 0.8).abs() < 1e-3 && (i.error - 20.0).abs() < 0.1, "{i:?}");
        assert!(i.settling.is_some());
    }

    #[test]
    fn a_loop_that_is_over_at_once_is_still_right() {
        let g = parse("1/(s+1)").unwrap();
        for (k, load) in [(1e3, 0.0), (1e4, 0.5), (1e6, 0.5)] {
            let s = Scenario { duration: 40.0, load, ..Default::default() };
            let t = simulate_ideal(&g, &Controller::from_pid(Pid::new(k, 0.0, 0.0, 0.0)), &s).unwrap();
            assert!(!t.diverged && (t.y.last().unwrap() - (k + load) / (k + 1.0)).abs() < 1e-9, "{k}");
            assert!((t.u.last().unwrap() + load - (k + load) / (k + 1.0)).abs() < 1e-6, "{k}: {}", t.u.last().unwrap());
        }
        // Both ways of calculating agree where both work.
        let c = Controller {
            reference_filter: 0.05,
            feedforward: crate::controller::Feedforward { reference: 0.3, ..Default::default() },
            ..Controller::from_pid(Pid { b: 0.6, ..Pid::new(3.0, 4.0, 0.2, 0.02) })
        };
        let s = Scenario { duration: 6.0, load: 0.4, ..Default::default() };
        let g = parse("2/((s+1)(0.1s+1))").unwrap();
        let (a, b) = (simulate_ideal(&g, &c, &s).unwrap(), simulate_fast(&g, &c, &s).unwrap());
        for i in (0..b.len()).step_by(37) {
            let j = a.t.partition_point(|t| *t < b.t[i] - 1e-9).min(a.len() - 1);
            assert!((a.y[j] - b.y[i]).abs() < 5e-3, "{}: {} {}", b.t[i], a.y[j], b.y[i]);
        }
    }

    #[test]
    fn a_loop_that_explodes_with_play_in_the_gears_is_no_crash() {
        let g = parse("1/((s-20000)(s+1))").unwrap();
        let r = Reality { sample: 0.1, backlash: 0.1, ..Default::default() };
        assert!(simulate(&g, None, &Controller::from_pid(Pid::new(1.0, 0.0, 0.0, 0.0)), &r, &Scenario::default()).unwrap().diverged);
    }

    /// The motor of three machines may be told to react at once.
    #[test]
    fn machines_without_a_lag_do_not_explode() {
        for (id, lag) in [("pendulum-up", 3), ("ball-beam", 0), ("cruise", 3)] {
            let m = crate::plants::find(id).unwrap();
            for value in [0.0, 1e-3] {
                let mut p = crate::project::Project::for_machine(id);
                let mut v = m.defaults();
                v[lag] = value;
                p.source = crate::project::Source::Library { id: id.into(), values: v };
                let g = p.source.tf().unwrap();
                p.controller.pid = crate::project::tune(&p, &g, &crate::tune::Wish::default()).unwrap();
                let t = p.real(&g).unwrap();
                let before = t.t.partition_point(|x| *x < p.scenario.load_time()) - 1;
                assert!(!t.diverged && (t.y[before] / p.scenario.size - 1.0).abs() < 0.05, "{id} {value}: {}", t.y[before]);
            }
        }
    }

    #[test]
    fn dead_time_shifts_the_response() {
        let t = step_response(&parse("2 exp(-0.5s)/(s+1)").unwrap(), 5.0, 5000).unwrap();
        assert!(t.y[499].abs() < 1e-9);
        assert!((t.y[1500] - 2.0 * (1.0 - (-1.0_f64).exp())).abs() < 1e-3);
    }

    #[test]
    fn a_perfect_reality_equals_the_ideal() {
        let g = parse("30/(s(s+5))").unwrap();
        let c = Controller::from_pid(Pid::new(1.0, 0.5, 0.1, 0.01));
        let s = Scenario { duration: 3.0, load: 0.5, ..Default::default() };
        let r = Reality { sample: 2e-4, compute: 0.0, limits_on: false, ..Default::default() };
        let (a, b) = (simulate_ideal(&g, &c, &s).unwrap(), simulate(&g, None, &c, &r, &s).unwrap());
        for i in (0..b.len()).step_by(500) {
            let j = a.t.partition_point(|t| *t < b.t[i] - 1e-9).min(a.len() - 1);
            assert!((a.y[j] - b.y[i]).abs() < 5e-3, "{} {}", a.y[j], b.y[i]);
        }
    }

    #[test]
    fn windup_costs_overshoot_and_protection_removes_it() {
        let g = parse("1/(s(s+1))").unwrap();
        let c = Controller::from_pid(Pid::new(2.0, 0.6, 2.0, 0.05));
        let s = Scenario { duration: 60.0, size: 10.0, ..Default::default() };
        let over = |a| {
            let r = Reality { sample: 0.01, u_min: -1.0, u_max: 1.0, anti_windup: a, ..Default::default() };
            step_info(&simulate(&g, None, &c, &r, &s).unwrap(), &s).unwrap().overshoot
        };
        let (off, hold, back) = (over(AntiWindup::Off), over(AntiWindup::Hold), over(AntiWindup::BackCalculation));
        assert!(off > 1.5 * hold && off > 1.5 * back, "{off} {hold} {back}");
    }

    #[test]
    fn profiles_are_smooth_and_arrive() {
        for shape in [Shape::Trapezoid, Shape::SCurve] {
            let s = Scenario { shape, size: 3.0, duration: 10.0, ..Default::default() };
            assert!((s.reference(4.0) - 3.0).abs() < 1e-9 && s.reference(9.5).abs() < 1e-9);
            for i in 0..1000 {
                let t = i as f64 * 0.01;
                assert!((s.reference(t + 0.01) - s.reference(t)).abs() < 0.03);
            }
        }
    }

    #[test]
    fn rng_is_normal() {
        let mut r = Rng(7);
        let v: Vec<f64> = (0..20_000).map(|_| r.normal()).collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64;
        assert!(mean.abs() < 0.03 && (var - 1.0).abs() < 0.04);
    }
}
