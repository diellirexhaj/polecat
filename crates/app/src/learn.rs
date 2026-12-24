//! Lessons that watch what you do, and a small dictionary.

use crate::state::{Chart, State, Step};
use egui::Context;
use polecat_core::controller::{AntiWindup, Controller, Pid};
use polecat_core::project::{Project, Source};

pub struct Task {
    pub what: &'static str,
    pub why: &'static str,
    pub done: fn(&State) -> bool,
}

pub struct Lesson {
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub start: fn(&Context, &mut State),
    pub tasks: &'static [Task],
}

fn machine(s: &mut State, id: &str, pid: Pid, step: Step) {
    let mut p = Project::for_machine(id);
    p.controller = Controller { pid, ..Default::default() };
    p.scenario.load = 0.0;
    s.open(p, None, "Lesson");
    s.set.step = step;
    s.set.show_ideal = true;
    s.set.show_real = true;
    s.origin = crate::state::Origin::Library;
}

fn overshoot(s: &State) -> f64 {
    s.a.now.real_info.map_or(f64::INFINITY, |i| i.overshoot)
}

fn error(s: &State) -> f64 {
    s.a.now.real_info.map_or(f64::INFINITY, |i| i.error.abs())
}

fn settling(s: &State) -> f64 {
    s.a.now.real_info.and_then(|i| i.settling).unwrap_or(f64::INFINITY)
}

fn margin(s: &State) -> f64 {
    let m = &s.a.now.margins;
    if m.stable { m.phase.map_or(0.0, |p| p.deg) } else { 0.0 }
}

pub static LESSONS: &[Lesson] = &[
    Lesson {
        id: "feedback",
        title: "What feedback does",
        about: "Turn a robot joint to an angle with nothing but one gain, then calm it down.",
        start: |_, s| {
            machine(s, "dc-position", Pid::new(0.8, 0.0, 0.0, 0.002), Step::Design);
            s.show_chart(Chart::Output);
        },
        tasks: &[
            Task {
                what: "Pull Kp to the right until the arm overshoots by more than 20 %.",
                why: "Kp pushes in proportion to the error. The joint arrives with too much speed and swings past the target.",
                done: |s| overshoot(s) > 20.0 && overshoot(s).is_finite(),
            },
            Task {
                what: "Leave Kp where it is. Add Kd until the overshoot is below 5 %.",
                why: "Kd reacts to the speed: it brakes before the target is reached. This is damping.",
                done: |s| overshoot(s) < 5.0 && s.project.controller.pid.kd > 0.0 && s.project.controller.pid.kp > 1.0,
            },
            Task {
                what: "Make it settle in less than 0.2 s, still with less than 5 % overshoot.",
                why: "More Kp makes it faster and more Kd keeps it calm. The two always grow together.",
                done: |s| settling(s) < 0.2 && overshoot(s) < 5.0,
            },
        ],
    },
    Lesson {
        id: "integral",
        title: "Why the integral exists",
        about: "A motor should hold its speed exactly. Kp alone cannot do it.",
        start: |_, s| {
            machine(s, "dc-speed", Pid::new(0.05, 0.0, 0.0, 0.0), Step::Design);
            s.show_chart(Chart::Output);
        },
        tasks: &[
            Task {
                what: "Raise Kp and watch the gap to the dashed line. Bring it below 15 %.",
                why: "With only Kp, the motor needs an error to get any voltage. The gap gets smaller but never disappears.",
                done: |s| error(s) < 15.0,
            },
            Task {
                what: "Now add Ki until the remaining error is below 0.5 %.",
                why: "The integral adds up the error over time. It only stops moving when the error is exactly zero.",
                done: |s| error(s) < 0.5 && s.project.controller.pid.ki > 0.0,
            },
            Task {
                what: "Bring the overshoot below 10 % without losing the accuracy.",
                why: "Too much integral keeps pushing after the target is reached. Less Ki or more Kp helps.",
                done: |s| overshoot(s) < 10.0 && error(s) < 0.5,
            },
        ],
    },
    Lesson {
        id: "bode",
        title: "Read a Bode diagram",
        about: "See on two curves how close a loop is to swinging, and move it with the pointer.",
        start: |_, s| {
            machine(s, "dc-position", Pid::new(4.0, 0.0, 0.0, 0.002), Step::Design);
            s.show_chart(Chart::Magnitude);
            s.show_chart(Chart::Phase);
            let g = s.grid();
            g.charts = [Chart::Magnitude, Chart::Output, Chart::Phase, Chart::Locus, Chart::Nyquist, Chart::Actuator];
            g.arrange = crate::state::Arrange::Four;
        },
        tasks: &[
            Task {
                what: "Grab the blue line in “Bode magnitude” and pull it up until the phase margin is below 35°.",
                why: "The gain now stays above 0 dB up to higher frequencies, where the machine reacts late. Little phase is left, and the answer swings.",
                done: |s| margin(s) < 35.0,
            },
            Task {
                what: "Pull it down again until the phase margin is above 65°.",
                why: "The loop crosses 0 dB earlier, where the machine still answers in time. Slower, but calm.",
                done: |s| margin(s) > 65.0,
            },
            Task {
                what: "Add the block “Lead” and raise the gain, until the loop crosses above 40 rad/s with more than 60° left.",
                why: "A lead lifts the phase where it is needed, so the loop can be fast and calm at the same time.",
                done: |s| margin(s) > 60.0 && s.a.now.margins.crossover().is_some_and(|w| w > 40.0) && s.project.controller.blocks.iter().any(|b| b.on),
            },
        ],
    },
    Lesson {
        id: "balance",
        title: "Balance something that falls",
        about: "An upright pendulum falls over without control. Find out how little it takes to keep it up.",
        start: |_, s| {
            machine(s, "pendulum-up", Pid::new(0.01, 0.0, 0.0, 0.002), Step::Design);
            s.show_chart(Chart::Locus);
            s.show_chart(Chart::Output);
            s.set.grids[1].charts = [Chart::Machine, Chart::Locus, Chart::Output, Chart::Actuator, Chart::Magnitude, Chart::Phase];
        },
        tasks: &[
            Task {
                what: "Raise Kp until the square in the red half of “Root locus” turns into a pair, one above and one below the line.",
                why: "Kp now pushes back harder than gravity pulls, so the pendulum does not simply fall any more. But every swing gets bigger: Kp alone cannot hold it.",
                done: |s| s.a.closed.iter().any(|p| p.re > 0.0 && p.im > 0.2 * p.norm()),
            },
            Task {
                what: "Add Kd until the loop is stable with a phase margin above 40°.",
                why: "Kd brakes every movement and takes the energy out of the swinging. The pair moves into the left half.",
                done: |s| margin(s) > 40.0,
            },
            Task {
                what: "Add a little Ki, so that it stands where it should: less than 1 % error.",
                why: "Gravity pulls all the time when the pendulum leans. The integral learns how much to push against it.",
                done: |s| error(s) < 1.0 && s.a.now.margins.stable,
            },
        ],
    },
    Lesson {
        id: "chip",
        title: "Break it on the chip",
        about: "A perfect design on paper can swing on a slow chip. See where the limit is.",
        start: |ctx, s| {
            machine(s, "dc-position", Pid::new(4.0, 0.0, 0.12, 0.002), Step::Reality);
            s.show_chart(Chart::Output);
            s.tune(ctx);
        },
        tasks: &[
            Task {
                what: "Raise the sample time until the orange line swings but the blue one stays calm.",
                why: "The chip looks and acts too rarely. Every look is old by the time it acts, and that costs phase.",
                done: |s| s.a.now.margins.stable && (!s.a.chip_margins.stable || s.a.chip_margins.phase.is_some_and(|p| p.deg < 30.0)),
            },
            Task {
                what: "Keep that sample time. Go to Design and tune again, or calm it by hand, until the phase margin on the chip is above 45°.",
                why: "The tuning knows about the chip and chooses a speed that it can follow.",
                done: |s| s.a.chip_margins.stable && s.a.chip_margins.phase.is_some_and(|p| p.deg > 45.0) && s.project.reality.sample > 0.004,
            },
        ],
    },
    Lesson {
        id: "windup",
        title: "Wind-up, and how to stop it",
        about: "The most common surprise in real controllers: the integral that piles up at the limit.",
        start: |_, s| {
            machine(s, "tank", Pid::new(2.0, 0.05, 0.0, 0.0), Step::Reality);
            s.show_chart(Chart::Output);
            s.show_chart(Chart::Actuator);
            s.set.grids[2].charts = [Chart::Output, Chart::Machine, Chart::Actuator, Chart::Nyquist, Chart::Sensitivity, Chart::Phase];
            s.project.reality.anti_windup = AntiWindup::Hold;
            s.project.reality.u_max = 20.0;
        },
        tasks: &[
            Task {
                what: "Set “At the limit the integral should” to “Pile up” and look at the overshoot.",
                why: "The valve is fully open and cannot do more, but the integral keeps growing. Afterwards it takes long to come down again.",
                done: |s| s.project.reality.anti_windup == AntiWindup::Off,
            },
            Task {
                what: "Make the highest inflow so small that the overshoot rises above 25 %.",
                why: "The longer the actuator sits at its limit, the more piles up.",
                done: |s| s.project.reality.anti_windup == AntiWindup::Off && overshoot(s) > 25.0,
            },
            Task {
                what: "Switch the protection back on, “Wait” or “Drain”.",
                why: "Now the integral stops when the actuator cannot do more. The generated code contains the same protection.",
                done: |s| s.project.reality.anti_windup != AntiWindup::Off,
            },
        ],
    },
    Lesson {
        id: "measure",
        title: "From a real machine to a controller",
        about: "The whole path, with a simulated board: measure, find the model, tune, load, compare.",
        start: |_, s| {
            machine(s, "dc-speed", Pid::new(0.05, 0.0, 0.0, 0.0), Step::Board);
            s.board.session = None;
            s.board.simulated = true;
            s.project.records.clear();
        },
        tasks: &[
            Task {
                what: "Press “Connect”.",
                why: "The simulated board speaks the same language as a real one with the Polecat sketch. Its machine differs a little from the model, like a real one.",
                done: |s| s.board.ready() || s.board.moving() || !s.project.records.is_empty(),
            },
            Task {
                what: "Press “Start the test”.",
                why: "The voltage jumps once and the speed is recorded. That is enough to find out how the motor works.",
                done: |s| !s.project.records.is_empty(),
            },
            Task {
                what: "Go to Machine, Measured, and press “Use this model”.",
                why: "Polecat tried six forms and recommends the simplest one that explains the recording.",
                done: |s| matches!(s.project.source, Source::Measured { .. }),
            },
            Task {
                what: "Back in Board, press “Load it and test”.",
                why: "The controller was tuned for the measured motor. Orange is the prediction, green is what the board measures.",
                done: |s| s.board.prediction.is_some() && s.project.records.len() > 1,
            },
        ],
    },
];

/// Word, short explanation.
pub static WORDS: &[(&str, &str)] = &[
    ("Actuator", "The part that acts on the machine: motor, valve, heater. Its input is what the controller sets."),
    ("Anti-windup", "Keeps the integral from piling up while the actuator is at its limit."),
    ("Backlash", "Play between gears. The output does not move until the play is used up."),
    ("Bandwidth", "Up to this frequency the loop follows the reference. Higher means faster."),
    ("Bode diagram", "Gain and phase of the loop over frequency, on two charts."),
    ("Closed loop", "Machine and controller together, with the measurement fed back."),
    ("Crossover", "The frequency where the gain of the loop is one (0 dB). Roughly how fast the loop is."),
    ("Damping ζ", "How quickly swinging dies out. 0 swings forever, 0.7 is a good compromise, 1 does not swing at all."),
    ("dB", "Decibel, a scale for gains: 0 dB is one, 20 dB is ten times, −20 dB is a tenth."),
    ("Dead time", "Time in which the machine shows no reaction at all. The hardest thing to control."),
    ("Derivative (Kd)", "Reacts to how fast the output changes. Damps, but makes noise louder."),
    ("Feedforward", "Gives the actuator what it will need anyway, without waiting for an error."),
    ("Gain margin", "How much more gain the loop takes before it gets unstable. 6 dB, a factor of two, is a usual minimum."),
    ("Integral (Ki)", "Adds up the error until it is gone. Removes what Kp leaves over."),
    ("Lag", "A block with more gain at low frequencies. Makes the remaining error smaller."),
    ("Lead", "A block that lifts the phase around one frequency. Gives damping."),
    ("LQG", "Optimal state feedback with an observer: calculates all gains from three wishes."),
    ("Ms", "Highest peak of the sensitivity. 1.2 to 2 is good. Its inverse is the smallest distance to the point −1."),
    ("Nichols chart", "Gain over phase in one picture. Changing the gain moves the curve straight up or down."),
    ("Notch", "Cuts out one frequency, usually a mechanical resonance."),
    ("Nyquist diagram", "The loop drawn as a curve in the plane. Its distance to −1 tells how robust the loop is."),
    ("Observer", "Calculates states that are not measured, for example speed from position."),
    ("Open loop", "The machine and the controller one after the other, without feedback."),
    ("Overshoot", "How far the output goes past the target, in percent of the step."),
    ("Phase margin", "How far the phase may still fall at the crossover before the loop gets unstable. 45° to 60° is a usual aim."),
    ("PID", "Controller out of three parts: the present error (P), the past (I) and a look ahead (D)."),
    ("Plant", "Another word for the machine that is controlled."),
    ("Pole", "Decides how something moves by itself. Left of zero it fades away, on the right it grows."),
    ("Proportional (Kp)", "Pushes in proportion to the error. The first gain to set."),
    ("Rise time", "Time from 10 % to 90 % of the step."),
    ("Root locus", "The paths of the closed loop poles when the gain changes."),
    ("Sample time", "The controller runs once in this time. Half of it acts like extra dead time."),
    ("Sensitivity", "How much of a disturbance is left with control. Below 0 dB the loop helps, above it makes things worse."),
    ("Settling time", "Time until the output stays within 2 % of the value where it ends."),
    ("Transfer function", "Output divided by input, written with s. The whole behaviour of a linear machine in one fraction."),
    ("Zero", "Makes some movements cancel out. A zero on the right side means: first the wrong way."),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Settings;

    fn play(id: &str, moves: &[fn(&mut State)]) {
        let ctx = Context::default();
        let l = LESSONS.iter().find(|l| l.id == id).unwrap();
        let mut s = State::new(Project::default(), Settings::default());
        (l.start)(&ctx, &mut s);
        while s.tuning.busy() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            s.refresh(&ctx);
        }
        s.refresh(&ctx);
        assert_eq!(moves.len(), l.tasks.len());
        for (i, (m, t)) in moves.iter().zip(l.tasks).enumerate() {
            assert!(!(t.done)(&s), "{id}: task {} is done before anybody did it", i + 1);
            m(&mut s);
            s.refresh(&ctx);
            assert!((t.done)(&s), "{id}: task {} cannot be done like this: {:?} margin {} crossover {:?}", i + 1, s.a.now.real_info, margin(&s), s.a.now.margins.crossover());
        }
    }

    #[test]
    fn lesson_feedback() {
        play("feedback", &[|s| s.project.controller.pid.kp = 20.0, |s| s.project.controller.pid.kd = 0.8, |s| (s.project.controller.pid.kp, s.project.controller.pid.kd) = (40.0, 0.9)]);
    }

    #[test]
    fn lesson_integral() {
        play("integral", &[|s| s.project.controller.pid.kp = 0.4, |s| s.project.controller.pid.ki = 60.0, |s| s.project.controller.pid.ki = 12.0]);
    }

    #[test]
    fn lesson_bode() {
        use polecat_core::controller::{Block, Kind};
        play(
            "bode",
            &[
                |s| s.project.controller.gain = 10.0,
                |s| s.project.controller.gain = 1.0,
                |s| {
                    s.project.controller.gain = 18.0;
                    let w = 60.0;
                    s.project.controller.blocks.push(Block { on: true, kind: Kind::Lead { w, deg: 40.0 } });
                },
            ],
        );
    }

    #[test]
    fn lesson_balance() {
        play("balance", &[|s| s.project.controller.pid.kp = 0.3, |s| (s.project.controller.pid.kp, s.project.controller.pid.kd) = (0.12, 0.016), |s| (s.project.controller.pid.kp, s.project.controller.pid.kd, s.project.controller.pid.ki) = (0.25, 0.035, 0.4)]);
    }

    #[test]
    fn lesson_chip() {
        play("chip", &[|s| s.project.reality.sample = 0.02, |s| (s.project.controller.pid.kp, s.project.controller.pid.kd, s.project.controller.pid.ki) = (1.0, 0.03, 0.0)]);
    }

    #[test]
    fn lesson_windup() {
        play("windup", &[|s| s.project.reality.anti_windup = AntiWindup::Off, |s| s.project.reality.u_max = 6.0, |s| s.project.reality.anti_windup = AntiWindup::BackCalculation]);
    }

    #[test]
    fn the_dictionary_is_sorted() {
        let mut w: Vec<String> = WORDS.iter().map(|w| w.0.to_lowercase()).collect();
        let was = w.clone();
        w.sort();
        assert_eq!(w, was);
    }
}
