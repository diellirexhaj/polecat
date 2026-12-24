//! Looks at a design like an experienced colleague: says in plain words what is wrong and offers a repair.

use crate::controller::{AntiWindup, Block, Controller, Kind};
use crate::freq::{Margins, db};
use crate::project::Project;
use crate::sim::{Shape, StepInfo, Trace};
use crate::tf::{Tf, tidy_digits};
use num_complex::Complex64 as C64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Bad,
    Warning,
    Note,
    Good,
}

/// A repair that one click can apply.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    Tune,
    TuneWithIntegral,
    CalmDown,
    ProtectIntegral,
    SampleTime(f64),
    DerivativeFilter(f64),
    AddNotch { w: f64, depth_db: f64, width: f64 },
    SmoothReference(f64),
}

impl Fix {
    pub fn label(&self) -> String {
        match self {
            Fix::Tune => "Tune it for me".into(),
            Fix::TuneWithIntegral => "Tune with integral".into(),
            Fix::CalmDown => "Tune calmer".into(),
            Fix::ProtectIntegral => "Protect the integral".into(),
            Fix::SampleTime(t) => format!("Sample every {}", duration(*t)),
            Fix::DerivativeFilter(_) => "Add a filter".into(),
            Fix::AddNotch { .. } => "Add a notch".into(),
            Fix::SmoothReference(_) => "Smooth the reference".into(),
        }
    }

    /// Changes that need no search. Tuning is left to the caller.
    pub fn apply(&self, p: &mut Project) -> bool {
        match self {
            Fix::ProtectIntegral => p.reality.anti_windup = AntiWindup::Hold,
            Fix::SampleTime(t) => p.reality.sample = *t,
            Fix::DerivativeFilter(t) => p.controller.pid.tf = *t,
            Fix::AddNotch { w, depth_db, width } => {
                p.controller.blocks.push(Block { on: true, kind: Kind::Notch { w: *w, depth_db: *depth_db, width: *width } });
            }
            Fix::SmoothReference(t) => p.controller.reference_filter = *t,
            Fix::Tune | Fix::TuneWithIntegral | Fix::CalmDown => return false,
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub level: Level,
    pub title: String,
    pub text: String,
    pub fix: Option<Fix>,
}

pub fn duration(t: f64) -> String {
    let a = t.abs();
    if a == 0.0 {
        "0 s".into()
    } else if a < 0.9995e-3 {
        format!("{} µs", tidy_digits(t * 1e6, 3))
    } else if a < 0.9995 {
        format!("{} ms", tidy_digits(t * 1e3, 3))
    } else if a < 600.0 {
        format!("{} s", tidy_digits(t, 3))
    } else {
        format!("{} min", tidy_digits(t / 60.0, 3))
    }
}

/// A part of the actuator's range that one step of the sensor may move. Tuning stays well below.
const NERVOUS: f64 = 1.6 * crate::project::CALM;

pub struct Case<'a> {
    pub project: &'a Project,
    pub plant: &'a Tf,
    /// Margins of the loop as drawn, and with the delay of the chip.
    pub ideal: &'a Margins,
    pub chip: &'a Margins,
    pub real: Option<&'a Trace>,
    pub ideal_info: Option<&'a StepInfo>,
    pub real_info: Option<&'a StepInfo>,
}

pub fn review(case: &Case) -> Vec<Finding> {
    let p = case.project;
    let c = &p.controller;
    let r = &p.reality;
    let mut out: Vec<Finding> = Vec::new();
    let mut say = |level, title: &str, text: String, fix: Option<Fix>| {
        out.push(Finding { level, title: title.into(), text, fix });
    };
    let unit = p.source.signals();

    if !case.ideal.stable {
        let n = case.ideal.unstable_poles;
        say(
            Level::Bad,
            "The loop is unstable",
            format!(
                "{} of the closed loop {} in the right half plane, so every small push grows. On a real machine this means shaking or running into the end stop.",
                if n == 1 { "One pole".into() } else { format!("{n} poles") },
                if n == 1 { "lies" } else { "lie" }
            ),
            Some(Fix::Tune),
        );
    } else if !case.chip.stable {
        say(
            Level::Bad,
            "Too slow a computer for this controller",
            format!(
                "On paper the loop is stable, but sampling every {} adds {} of delay, and that is too much.",
                duration(r.sample),
                duration(r.sample * (0.5 + r.compute))
            ),
            Some(better_sample(case).map_or(Fix::CalmDown, Fix::SampleTime)),
        );
    } else {
        let ms = case.chip.ms;
        let pm = case.chip.phase.map(|p| p.deg);
        let margin = pm.map_or(String::new(), |d| format!(" and the phase margin is {d:.0}°"));
        if ms > 2.05 {
            say(
                Level::Warning,
                "The loop is fragile",
                format!("The sensitivity peak is {ms:.2}{margin}. Above 2, a small change of the machine is enough to make it swing."),
                Some(Fix::CalmDown),
            );
        } else if ms > 1.75 {
            say(Level::Note, "The loop is sharp", format!("The sensitivity peak is {ms:.2}{margin}. Fine when the model is good."), None);
        } else {
            say(Level::Good, "Robust", format!("The sensitivity peak is {ms:.2}{margin}. The loop forgives an imperfect model."), None);
        }
        if let (Some(i), Some(w)) = (case.ideal.phase, case.ideal.crossover()) {
            let lost = (w * r.sample * (0.5 + r.compute)).to_degrees();
            if lost > 14.0 {
                say(
                    Level::Warning,
                    "Sampling costs a lot of stability",
                    format!("Of {:.0}° phase margin, {lost:.0}° are lost because the chip only looks every {}.", i.deg, duration(r.sample)),
                    better_sample(case).map(Fix::SampleTime),
                );
            }
        }
    }

    // A pole in the right half plane that the controller tries to cancel.
    let ct = c.transfer();
    let near = |a: C64, b: C64| (a - b).norm() < 0.05 * a.norm().max(1e-9);
    let hidden = case.plant.poles().iter().filter(|x| x.re > 0.0).any(|x| ct.zeros().iter().any(|z| near(*x, *z)))
        || case.plant.zeros().iter().filter(|x| x.re > 0.0).any(|x| ct.poles().iter().any(|q| near(*x, *q)));
    if hidden {
        say(
            Level::Bad,
            "A cancelled instability",
            "The controller cancels a root in the right half plane. The plots look fine, but inside something grows until it breaks.".into(),
            Some(Fix::Tune),
        );
    }

    if let Some((w, height)) = loud_resonance(case.plant, c) {
        say(
            Level::Warning,
            "A resonance can wake up",
            if height < 0.0 {
                format!("At {} rad/s the machine rings, and the loop is only {:.0} dB below the critical level there.", tidy_digits(w, 3), -height)
            } else {
                format!("At {} rad/s the machine rings, and the loop is {height:.0} dB above the critical level there. Only its phase holds it, and that changes quickly.", tidy_digits(w, 3))
            },
            Some(Fix::AddNotch { w, depth_db: (height + 14.0).clamp(10.0, 30.0), width: 0.5 }),
        );
    }

    if c.pid_on && c.pid.kd != 0.0 && c.pid.tf <= 0.0 {
        say(
            Level::Warning,
            "Derivative without a filter",
            "It multiplies every bit of sensor noise. A filter ten times faster than the derivative time hardly costs anything.".into(),
            Some(Fix::DerivativeFilter((c.pid.td() / 10.0).abs().max(r.sample))),
        );
    }

    let range = r.u_max - r.u_min;
    if r.limits_on
        && range > 0.0
        && let Ok(recipe) = c.digital(r.sample, r.limits())
    {
        {
            // What one count of the sensor, or the noise, does to the actuator.
            let kick = (recipe.gain * (recipe.kp.abs() + recipe.d_gain.abs())
                * recipe.sections.iter().map(|s| s.b0.abs()).product::<f64>()).abs();
            let grain = kick * r.resolution;
            let hiss = kick * r.noise;
            if grain > NERVOUS * range {
                say(
                    Level::Warning,
                    "The sensor is too coarse",
                    format!(
                        "One step of the sensor moves the actuator by {} {}, {:.0} % of its range. A real machine will rattle and get warm.",
                        tidy_digits(grain, 3), unit.input_unit, 100.0 * grain / range
                    ),
                    slower_derivative(c).or(Some(Fix::Tune)),
                );
            } else if hiss > NERVOUS * range {
                say(
                    Level::Warning,
                    "Noise reaches the actuator",
                    format!("The controller turns the noise of the sensor into {:.0} % of the range of the actuator. That means heat and wear.", 100.0 * hiss / range),
                    slower_derivative(c),
                );
            }
        }
    }

    if let Some(t) = case.real {
        if t.diverged && case.chip.stable {
            say(
                Level::Bad,
                "Works on paper only",
                "With the limits of the real machine the loop runs away. The actuator is too weak for this step, or the machine leaves the area where the linear model is true.".into(),
                Some(Fix::CalmDown),
            );
        } else if r.limits_on && !t.is_empty() {
            let edge = 1e-9 * range.abs();
            let at_limit = t.u.iter().filter(|u| **u >= r.u_max - edge || **u <= r.u_min + edge).count() as f64 / t.len() as f64;
            if c.has_integral() && r.anti_windup == AntiWindup::Off && at_limit > 0.01 {
                say(
                    Level::Warning,
                    "The integral winds up",
                    format!("The actuator is at its limit {:.0} % of the time and the integral keeps growing meanwhile. That is where the overshoot comes from.", at_limit * 100.0),
                    Some(Fix::ProtectIntegral),
                );
            } else if at_limit > 0.35 {
                say(
                    Level::Note,
                    "The actuator is the bottleneck",
                    format!("It works at its limit {:.0} % of the time. More gain will not make the machine faster, only a stronger actuator will.", at_limit * 100.0),
                    None,
                );
            }
        }
        if let (Some(a), false) = (restless(t, p.scenario.shape), t.diverged) {
            let cause = if r.dead_zone > 0.0 && c.has_integral() {
                "Stiction together with the integral makes it creep back and forth."
            } else if r.backlash > 0.0 {
                "The play in the gears makes it jump from one side to the other."
            } else {
                "It does not come to rest."
            };
            if a > 0.03 {
                say(
                    Level::Warning,
                    "It keeps hunting",
                    format!("{cause} The swing at the end is {:.1} % of the step.", a * 100.0),
                    Some(Fix::CalmDown),
                );
            }
        }
    }
    if c.unprotected_integral() && r.limits_on {
        say(
            Level::Note,
            "One integral has no protection",
            "The integral inside a block, like that of an LQG design, does not know the limits of the actuator. Check large steps in the simulation.".into(),
            None,
        );
    }

    if let Some(i) = case.real_info.or(case.ideal_info) {
        if case.chip.stable && i.error.abs() > 2.0 && !c.has_integral() {
            say(
                Level::Note,
                "It does not quite arrive",
                format!("{:.1} % of the step are missing at the end. An integral part removes that.", i.error),
                Some(Fix::TuneWithIntegral),
            );
        }
        if case.chip.stable && i.overshoot > 15.0 {
            let calm = case.chip.ms < 1.75;
            let tau = case.chip.bandwidth.map_or(0.0, |w| 1.5 / w);
            say(
                Level::Note,
                "Large overshoot",
                format!("It shoots {:.0} % past the target. {}", i.overshoot, if calm { "The loop itself is calm, so a softer reference is enough." } else { "A calmer loop swings less." }),
                if calm && tau > 0.0 && c.reference_filter == 0.0 { Some(Fix::SmoothReference(tau)) } else { Some(Fix::CalmDown) },
            );
        }
    }
    out.sort_by_key(|f| f.level);
    out
}

fn slower_derivative(c: &Controller) -> Option<Fix> {
    (c.pid_on && c.pid.kd != 0.0 && c.pid.tf < 0.45 * c.pid.td()).then_some(Fix::DerivativeFilter(c.pid.tf * 2.5))
}

/// Sample time at which the chip costs only about 5° of phase.
fn better_sample(case: &Case) -> Option<f64> {
    let r = &case.project.reality;
    let w = case.ideal.crossover()?;
    let want = 5f64.to_radians() / (w * (0.5 + r.compute));
    let e = 10f64.powf(want.log10().floor());
    let nice = [5.0, 2.0, 1.0].into_iter().map(|m| m * e).find(|t| *t <= want * 1.0001)?;
    (nice < 0.9 * r.sample).then_some(nice)
}

/// Lightly damped poles above the crossover where the loop comes close to 0 dB.
fn loud_resonance(plant: &Tf, c: &Controller) -> Option<(f64, f64)> {
    let l = c.transfer().series(plant);
    let crossover = crate::freq::margins(&l).crossover()?;
    plant
        .poles()
        .iter()
        .filter(|p| p.im > 0.0 && -p.re < 0.12 * p.norm() && p.norm() > 1.4 * crossover)
        .map(|p| (p.im, db(l.at(p.im).norm())))
        .filter(|(_, h)| *h > -7.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Size of the swing in the last part, relative to the step.
fn restless(t: &Trace, shape: Shape) -> Option<f64> {
    let n = t.len();
    if shape != Shape::Step || n < 50 {
        return None;
    }
    let tail = &t.y[n - n / 8..];
    let mean = tail.iter().sum::<f64>() / tail.len() as f64;
    // A slow drift towards the target is no swing: count how often it crosses its mean.
    let crossings = tail.windows(2).filter(|q| (q[0] > mean) != (q[1] > mean)).count();
    let (lo, hi) = tail.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), y| (a.min(*y), b.max(*y)));
    let size = t.r[n - 1].abs().max(1e-300);
    (crossings >= 2).then_some((hi - lo) / size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Pid;
    use crate::freq::margins;
    use crate::project::Source;
    use crate::sim::step_info;

    fn findings(p: &Project) -> Vec<Finding> {
        let g = p.source.tf().unwrap();
        let c = p.controller.transfer();
        let (ideal, chip) = (margins(&c.series(&g)), p.chip_margins(&g, &p.controller));
        let real = p.real(&g).unwrap();
        let info = step_info(&real, &p.scenario);
        review(&Case {
            project: p,
            plant: &g,
            ideal: &ideal,
            chip: &chip,
            real: Some(&real),
            ideal_info: None,
            real_info: info.as_ref(),
        })
    }

    fn has(f: &[Finding], title: &str) -> bool {
        f.iter().any(|f| f.title == title)
    }

    fn plain(text: &str, pid: Pid) -> Project {
        let mut p = Project::for_plant(Source::Formula { text: text.into() }, "test").unwrap();
        p.controller.pid = pid;
        p
    }

    #[test]
    fn sees_the_typical_mistakes() {
        let p = plain("1/(s(s+1)(s+2))", Pid::new(8.0, 0.0, 0.0, 0.0));
        assert!(has(&findings(&p), "The loop is unstable"));

        let mut p = plain("1/(s+1)", Pid::new(20.0, 0.0, 0.0, 0.0));
        p.reality.sample = 0.2;
        assert!(has(&findings(&p), "Too slow a computer for this controller"));

        let p = plain("1/(s-1)", Pid::new(3.0, 0.0, 0.0, 0.0));
        assert!(!has(&findings(&p), "A cancelled instability"));
        let mut p = plain("1/((s-1)(s+3))", Pid::new(1.0, 0.0, 0.0, 0.0));
        p.controller.blocks.push(Block { on: true, kind: Kind::Custom { num: vec![1.0, -1.0], den: vec![1.0, 5.0], label: "x".into() } });
        assert!(has(&findings(&p), "A cancelled instability"));

        let p = plain("1/(s+1)", Pid::new(2.0, 0.0, 0.0, 0.0));
        assert!(has(&findings(&p), "It does not quite arrive"));
        let p = plain("1/(s(s+1))", Pid::new(2.0, 0.0, 1.0, 0.0));
        assert!(has(&findings(&p), "Derivative without a filter"));
    }

    #[test]
    fn windup_repair_works() {
        let mut p = plain("1/(s(s+1))", Pid::new(2.0, 0.8, 2.0, 0.05));
        p.reality.anti_windup = AntiWindup::Off;
        (p.reality.u_min, p.reality.u_max) = (-0.5, 0.5);
        p.scenario.size = 5.0;
        p.scenario.duration = 60.0;
        p.scenario.load = 0.0;
        let f = findings(&p);
        let fix = f.iter().find(|f| f.title == "The integral winds up").unwrap().fix.clone().unwrap();
        assert!(fix.apply(&mut p));
        assert!(!has(&findings(&p), "The integral winds up"));
    }

    #[test]
    fn notch_repair_quiets_the_resonance() {
        let mut p = Project::for_machine("flexible-shaft");
        p.controller.pid = Pid::new(0.18, 3.0, 0.0, 0.0);
        let g = p.source.tf().unwrap();
        let before = loud_resonance(&g, &p.controller);
        let (w, h) = before.expect("the shaft should ring");
        Fix::AddNotch { w, depth_db: 25.0, width: 0.5 }.apply(&mut p);
        let after = db(p.controller.transfer().series(&g).at(w).norm());
        assert!(after < h - 20.0);
    }
}
