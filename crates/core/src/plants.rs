//! A library of machines with physical numbers, so that nobody has to start from a formula.
//!
//! Every machine has a linear model for the design. Those that are clearly not linear also have their
//! real equations, which the simulator uses to show where the linear design stops being true.

use crate::tf::Tf;

pub struct Param {
    pub key: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
    pub value: f64,
    pub min: f64,
    pub max: f64,
}

const fn p(key: &'static str, name: &'static str, unit: &'static str, value: f64, min: f64, max: f64) -> Param {
    Param { key, name, unit, value, min, max }
}

pub struct Machine {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub about: &'static str,
    pub input: &'static str,
    pub input_unit: &'static str,
    pub output: &'static str,
    pub output_unit: &'static str,
    pub params: &'static [Param],
    /// A sensible step of the reference and what the actuator can give, for a first simulation.
    pub step: f64,
    pub limit: f64,
    pub duration: f64,
    model: fn(&[f64]) -> Tf,
    ode: Option<Ode>,
}

#[derive(Clone, Copy)]
pub struct Ode {
    pub states: usize,
    /// Derivatives in deviations from the working point.
    pub rate: fn(&[f64], &[f64], f64, &mut [f64]),
    pub output: fn(&[f64], &[f64]) -> f64,
}

impl Machine {
    pub fn defaults(&self) -> Vec<f64> {
        self.params.iter().map(|p| p.value).collect()
    }

    pub fn tf(&self, values: &[f64]) -> Tf {
        (self.model)(values)
    }

    pub fn ode(&self) -> Option<Ode> {
        self.ode
    }
}

pub fn find(id: &str) -> Option<&'static Machine> {
    MACHINES.iter().find(|m| m.id == id)
}

const G: f64 = 9.81;

/// A lag that is shorter than this is none. Following it would take endlessly many steps.
const QUICK: f64 = 1e-4;

fn short(lag: f64) -> f64 {
    if lag < QUICK { 0.0 } else { lag }
}

/// What comes out of a first order lag with state `x`, and how fast the state moves.
fn lagged(lag: f64, x: f64, u: f64) -> (f64, f64) {
    if lag < QUICK { (u, 0.0) } else { (x, (u - x) / lag) }
}

pub static MACHINES: &[Machine] = &[
    Machine {
        id: "dc-speed",
        name: "DC motor, speed",
        group: "Motors and drives",
        about: "Voltage in, speed out. The classic first control problem: fans, pumps, wheels, spindles.",
        input: "Voltage",
        input_unit: "V",
        output: "Speed",
        output_unit: "rad/s",
        params: &[
            p("R", "Resistance", "Ω", 2.0, 0.01, 100.0),
            p("L", "Inductance", "mH", 1.5, 0.0, 1000.0),
            p("K", "Motor constant", "mNm/A", 45.0, 0.1, 5000.0),
            p("J", "Inertia with load", "g·cm²", 1200.0, 0.1, 1e8),
            p("b", "Friction", "µNm·s/rad", 40.0, 0.0, 1e6),
        ],
        step: 100.0,
        limit: 24.0,
        duration: 0.6,
        model: |v| {
            let (r, l, k, j, b) = motor(v);
            Tf::new(&[k], &[l * j, l * b + r * j, r * b + k * k])
        },
        ode: None,
    },
    Machine {
        id: "dc-position",
        name: "DC gear motor, position",
        group: "Motors and drives",
        about: "Voltage in, angle of the output shaft out. Robot joints, pan and tilt heads, steering.",
        input: "Voltage",
        input_unit: "V",
        output: "Angle",
        output_unit: "rad",
        params: &[
            p("R", "Resistance", "Ω", 3.5, 0.01, 100.0),
            p("L", "Inductance", "mH", 1.2, 0.0, 1000.0),
            p("K", "Motor constant", "mNm/A", 18.0, 0.1, 5000.0),
            p("J", "Inertia", "g·cm²", 45.0, 0.1, 1e8),
            p("b", "Friction", "µNm·s/rad", 5.0, 0.0, 1e6),
            p("N", "Gear ratio", ": 1", 30.0, 1.0, 2000.0),
        ],
        step: 1.0,
        limit: 12.0,
        duration: 0.8,
        model: |v| {
            let (r, l, k, j, b) = motor(v);
            Tf::new(&[k / v[5]], &[l * j, l * b + r * j, r * b + k * k, 0.0])
        },
        ode: None,
    },
    Machine {
        id: "belt-axis",
        name: "Belt axis with elastic belt",
        group: "Motors and drives",
        about: "Motor force in, position of the carriage out. The belt is a spring, so the axis rings. 3D printers, plotters, pick and place.",
        input: "Force",
        input_unit: "N",
        output: "Position",
        output_unit: "mm",
        params: &[
            p("m1", "Motor side mass", "kg", 0.35, 0.001, 1000.0),
            p("m2", "Carriage mass", "kg", 0.6, 0.001, 1000.0),
            p("k", "Belt stiffness", "N/mm", 22.0, 0.01, 1e5),
            p("d", "Belt damping", "N·s/m", 6.0, 0.0, 1e5),
            p("c", "Guide friction", "N·s/m", 9.0, 0.0, 1e5),
        ],
        step: 20.0,
        limit: 60.0,
        duration: 0.6,
        model: |v| {
            let (m1, m2, k, d, c) = (v[0], v[1], v[2] * 1e3, v[3], v[4]);
            // Sensor on the carriage, friction on both sides in proportion to the mass.
            let (c1, c2) = (c * m1 / (m1 + m2), c * m2 / (m1 + m2));
            two_mass(m1, m2, c1, c2, d, k, 1e3, true)
        },
        ode: None,
    },
    Machine {
        id: "flexible-shaft",
        name: "Drive with a flexible shaft",
        group: "Motors and drives",
        about: "Motor torque in, motor speed out, with a load behind a springy shaft. Shows why notch filters exist.",
        input: "Torque",
        input_unit: "Nm",
        output: "Motor speed",
        output_unit: "rad/s",
        params: &[
            p("J1", "Motor inertia", "g·m²", 2.0, 1e-3, 1e6),
            p("J2", "Load inertia", "g·m²", 6.0, 1e-3, 1e6),
            p("k", "Shaft stiffness", "Nm/rad", 180.0, 1e-3, 1e8),
            p("d", "Shaft damping", "Nm·s/rad", 0.02, 0.0, 1e4),
            p("c", "Friction", "Nm·s/rad", 0.01, 0.0, 1e4),
        ],
        step: 50.0,
        limit: 8.0,
        duration: 0.4,
        model: |v| {
            let (j1, j2, k, d, c) = (v[0] * 1e-3, v[1] * 1e-3, v[2], v[3], v[4]);
            // Speed of side 1: (J2 s² + (d + c/2) s + k) / …
            let c2 = c / 2.0;
            let den = two_mass_den(j1, j2, c2, c2, d, k);
            Tf::new(&[j2, d + c2, k], &den)
        },
        ode: None,
    },
    Machine {
        id: "mass-spring",
        name: "Mass, spring, damper",
        group: "Mechanics",
        about: "Force in, position out. The model behind suspensions, scales, buildings and sensors.",
        input: "Force",
        input_unit: "N",
        output: "Position",
        output_unit: "mm",
        params: &[
            p("m", "Mass", "kg", 1.0, 1e-6, 1e6),
            p("k", "Stiffness", "N/mm", 0.4, 1e-6, 1e6),
            p("c", "Damping", "N·s/m", 4.0, 0.0, 1e6),
        ],
        step: 10.0,
        limit: 25.0,
        duration: 3.0,
        model: |v| Tf::new(&[1e3], &[v[0], v[2], v[1] * 1e3]),
        ode: None,
    },
    Machine {
        id: "pendulum-up",
        name: "Upright pendulum",
        group: "Mechanics",
        about: "Torque at the pivot in, angle from the vertical out. Falls over without control, like a balancing robot.",
        input: "Torque",
        input_unit: "Nm",
        output: "Angle",
        output_unit: "°",
        params: &[
            p("m", "Mass", "kg", 0.5, 1e-3, 1e3),
            p("l", "Length to the mass", "m", 0.4, 0.01, 50.0),
            p("b", "Friction", "Nm·s/rad", 0.02, 0.0, 100.0),
            p("tm", "Delay of the motor", "ms", 15.0, 0.0, 1000.0),
        ],
        step: 10.0,
        limit: 4.0,
        duration: 2.5,
        model: |v| {
            let (m, l, b, tm) = (v[0], v[1], v[2], v[3] * 1e-3);
            let den = crate::poly::mul(&[m * l * l, b, -m * G * l], &[short(tm), 1.0]);
            Tf::new(&[1f64.to_degrees()], &den)
        },
        ode: Some(Ode {
            states: 3,
            rate: |v, x, u, dx| {
                let (m, l, b) = (v[0], v[1], v[2]);
                let (torque, moves) = lagged(v[3] * 1e-3, x[2], u);
                dx[0] = x[1];
                dx[1] = (m * G * l * x[0].sin() - b * x[1] + torque) / (m * l * l);
                dx[2] = moves;
            },
            output: |_, x| x[0].to_degrees(),
        }),
    },
    Machine {
        id: "arm",
        name: "Arm against gravity",
        group: "Mechanics",
        about: "Torque in, angle from hanging down out. The same arm behaves differently at every angle.",
        input: "Torque",
        input_unit: "Nm",
        output: "Angle",
        output_unit: "°",
        params: &[
            p("m", "Mass at the end", "kg", 0.8, 1e-3, 1e4),
            p("l", "Length", "m", 0.35, 0.01, 50.0),
            p("b", "Friction", "Nm·s/rad", 0.15, 0.0, 1e3),
        ],
        step: 45.0,
        limit: 5.0,
        duration: 4.0,
        model: |v| Tf::new(&[1f64.to_degrees()], &[v[0] * v[1] * v[1], v[2], v[0] * G * v[1]]),
        ode: Some(Ode {
            states: 2,
            rate: |v, x, u, dx| {
                let (m, l, b) = (v[0], v[1], v[2]);
                dx[0] = x[1];
                dx[1] = (u - m * G * l * x[0].sin() - b * x[1]) / (m * l * l);
            },
            output: |_, x| x[0].to_degrees(),
        }),
    },
    Machine {
        id: "ball-beam",
        name: "Ball on a beam",
        group: "Mechanics",
        about: "Angle of the beam in, position of the ball out. Two integrators in a row: it never settles by itself.",
        input: "Beam angle",
        input_unit: "°",
        output: "Position",
        output_unit: "cm",
        params: &[
            p("tm", "Servo lag", "ms", 40.0, 0.0, 5000.0),
            p("f", "Rolling factor", "", 0.714, 0.1, 1.0),
        ],
        step: 10.0,
        limit: 15.0,
        duration: 6.0,
        model: |v| Tf::new(&[v[1] * G * 100.0 * 1f64.to_radians()], &[short(v[0] * 1e-3), 1.0, 0.0, 0.0]),
        ode: Some(Ode {
            states: 3,
            rate: |v, x, u, dx| {
                let (angle, moves) = lagged(v[0] * 1e-3, x[2], u);
                dx[0] = x[1];
                dx[1] = v[1] * G * 100.0 * angle.to_radians().sin();
                dx[2] = moves;
            },
            output: |_, x| x[0],
        }),
    },
    Machine {
        id: "maglev",
        name: "Magnetic levitation",
        group: "Mechanics",
        about: "Change of the coil current in, position of the floating ball out. Unstable, fast and far from linear.",
        input: "Current",
        input_unit: "A",
        output: "Position",
        output_unit: "mm",
        params: &[
            p("m", "Mass of the ball", "g", 50.0, 0.1, 1e4),
            p("z", "Working gap", "mm", 10.0, 0.5, 200.0),
            p("i", "Working current", "A", 1.2, 0.01, 200.0),
        ],
        step: 1.0,
        limit: 1.0,
        duration: 0.6,
        // Force = c (i/z)², in balance at the working point; the output counts upwards.
        model: |v| {
            let (z, i) = (v[1] * 1e-3, v[2]);
            Tf::new(&[2.0 * G / i * 1e3], &[1.0, 0.0, -2.0 * G / z])
        },
        ode: Some(Ode {
            states: 2,
            rate: |v, x, u, dx| {
                let (z0, i0) = (v[1] * 1e-3, v[2]);
                let gap = (z0 - x[0]).max(z0 * 0.02);
                let i = (i0 + u).max(0.0);
                dx[0] = x[1];
                dx[1] = G * ((i / i0) * (z0 / gap)).powi(2) - G;
            },
            output: |_, x| x[0] * 1e3,
        }),
    },
    Machine {
        id: "drone-height",
        name: "Drone, height",
        group: "Vehicles",
        about: "Extra thrust in, height out. The motors need a moment to speed up, and that is what makes it hard.",
        input: "Thrust",
        input_unit: "N",
        output: "Height",
        output_unit: "m",
        params: &[
            p("m", "Mass", "kg", 1.2, 0.01, 1000.0),
            p("tm", "Motor lag", "ms", 60.0, 0.0, 5000.0),
            p("c", "Air drag", "N·s/m", 0.3, 0.0, 1000.0),
        ],
        step: 1.0,
        limit: 8.0,
        duration: 5.0,
        model: |v| Tf::new(&[1.0], &crate::poly::mul(&[v[0], v[2], 0.0], &[v[1] * 1e-3, 1.0])),
        ode: None,
    },
    Machine {
        id: "drone-roll",
        name: "Drone, roll angle",
        group: "Vehicles",
        about: "Torque in, roll angle out. The inner loop of every flight controller.",
        input: "Torque",
        input_unit: "mNm",
        output: "Roll",
        output_unit: "°",
        params: &[
            p("J", "Inertia", "g·m²", 12.0, 1e-3, 1e6),
            p("tm", "Motor lag", "ms", 35.0, 0.0, 1000.0),
            p("d", "Damping by the air", "mNm·s/rad", 5.0, 0.0, 1e5),
        ],
        step: 20.0,
        limit: 900.0,
        duration: 1.5,
        model: |v| Tf::new(&[1f64.to_degrees()], &crate::poly::mul(&[v[0], v[2], 0.0], &[v[1] * 1e-3, 1.0])),
        ode: None,
    },
    Machine {
        id: "cruise",
        name: "Car, cruise control",
        group: "Vehicles",
        about: "Drive force in, speed out. Drag grows with the square of the speed, and hills are the disturbance.",
        input: "Force",
        input_unit: "kN",
        output: "Speed",
        output_unit: "km/h",
        params: &[
            p("m", "Mass", "kg", 1500.0, 1.0, 1e5),
            p("cda", "Drag area", "m²", 0.65, 0.01, 50.0),
            p("v0", "Working speed", "km/h", 90.0, 1.0, 400.0),
            p("te", "Engine lag", "s", 0.4, 0.0, 20.0),
        ],
        step: 20.0,
        limit: 3.0,
        duration: 40.0,
        model: |v| {
            let v0 = v[2] / 3.6;
            let slope = 1.2 * v[1] * v0;
            Tf::new(&[3600.0], &crate::poly::mul(&[v[0], slope], &[short(v[3]), 1.0]))
        },
        ode: Some(Ode {
            states: 2,
            rate: |v, x, u, dx| {
                let v0 = v[2] / 3.6;
                let k = 0.6 * v[1];
                let (force, moves) = lagged(v[3], x[1], u);
                dx[0] = (force * 1e3 - k * ((v0 + x[0]) * (v0 + x[0]).abs() - v0 * v0)) / v[0];
                dx[1] = moves;
            },
            output: |_, x| x[0] * 3.6,
        }),
    },
    Machine {
        id: "hotend",
        name: "Heater of a 3D printer",
        group: "Heat and liquids",
        about: "Heater power in, temperature above the room out. Slow, with dead time between heater and sensor.",
        input: "Power",
        input_unit: "%",
        output: "Temperature",
        output_unit: "°C",
        params: &[
            p("K", "Heating gain", "°C/%", 3.6, 0.001, 1000.0),
            p("T", "Time constant", "s", 140.0, 0.01, 1e6),
            p("L", "Dead time", "s", 4.0, 0.0, 1e5),
        ],
        step: 180.0,
        limit: 100.0,
        duration: 400.0,
        model: |v| Tf::with_delay(&[v[0]], &[v[1], 1.0], v[2]),
        ode: None,
    },
    Machine {
        id: "tank",
        name: "Water tank, level",
        group: "Heat and liquids",
        about: "Inflow in, level out. The outflow follows the root of the level, so the tank gets slower when it is full.",
        input: "Inflow",
        input_unit: "l/min",
        output: "Level",
        output_unit: "cm",
        params: &[
            p("A", "Area of the tank", "cm²", 400.0, 0.1, 1e7),
            p("h", "Working level", "cm", 30.0, 0.1, 1e4),
            p("q", "Working flow", "l/min", 6.0, 0.001, 1e6),
        ],
        step: 10.0,
        limit: 6.0,
        duration: 500.0,
        model: |v| {
            let q = 1000.0 / 60.0;
            Tf::new(&[q], &[v[0], v[2] * q / (2.0 * v[1])])
        },
        ode: Some(Ode {
            states: 1,
            rate: |v, x, u, dx| {
                let q = 1000.0 / 60.0;
                let level = ((v[1] + x[0]) / v[1]).max(0.0);
                dx[0] = q * (u + v[2] - v[2] * level.sqrt()) / v[0];
            },
            output: |_, x| x[0],
        }),
    },
    Machine {
        id: "buck",
        name: "Step-down converter",
        group: "Electronics",
        about: "Duty cycle in, output voltage out. A resonance at a few kilohertz, so everything happens in microseconds.",
        input: "Duty cycle",
        input_unit: "%",
        output: "Voltage",
        output_unit: "V",
        params: &[
            p("Vin", "Input voltage", "V", 12.0, 0.1, 1e4),
            p("L", "Inductor", "µH", 47.0, 0.001, 1e6),
            p("C", "Capacitor", "µF", 100.0, 0.001, 1e6),
            p("R", "Load", "Ω", 5.0, 0.001, 1e6),
        ],
        step: 1.0,
        limit: 50.0,
        duration: 0.002,
        model: |v| {
            let (l, c) = (v[1] * 1e-6, v[2] * 1e-6);
            Tf::new(&[v[0] / 100.0], &[l * c, l / v[3], 1.0])
        },
        ode: None,
    },
];

/// Datasheet units into SI units.
fn motor(v: &[f64]) -> (f64, f64, f64, f64, f64) {
    (v[0], v[1] * 1e-3, v[2] * 1e-3, v[3] * 1e-7, v[4] * 1e-6)
}

/// Determinant of a two mass system, divided by one `s`.
fn two_mass_den(m1: f64, m2: f64, c1: f64, c2: f64, d: f64, k: f64) -> Vec<f64> {
    vec![
        m1 * m2,
        m1 * (c2 + d) + m2 * (c1 + d),
        (m1 + m2) * k + (c1 + d) * (c2 + d) - d * d,
        (c1 + c2) * k,
    ]
}

#[allow(clippy::too_many_arguments)]
fn two_mass(m1: f64, m2: f64, c1: f64, c2: f64, d: f64, k: f64, unit: f64, position: bool) -> Tf {
    let mut den = two_mass_den(m1, m2, c1, c2, d, k);
    if position {
        den.push(0.0);
    }
    Tf::new(&[d * unit, k * unit], &den)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_machine_works_with_its_defaults() {
        for m in MACHINES {
            let g = m.tf(&m.defaults());
            assert!(g.is_valid() && g.relative_degree() > 0, "{}: {g}", m.id);
            assert!(m.params.iter().all(|p| p.min <= p.value && p.value <= p.max), "{}", m.id);
        }
    }

    /// The linear model has to be the tangent of the real equations at the working point.
    #[test]
    fn equations_agree_with_the_linear_models() {
        for m in MACHINES {
            let Some(ode) = m.ode() else { continue };
            let v = m.defaults();
            let g = m.tf(&v);
            let n = ode.states;
            let rate = |x: &[f64], u: f64| {
                let mut dx = vec![0.0; n];
                (ode.rate)(&v, x, u, &mut dx);
                dx
            };
            assert!(rate(&vec![0.0; n], 0.0).iter().all(|d| d.abs() < 1e-9), "{} is not at rest", m.id);
            let h = 1e-6;
            let mut a = nalgebra::DMatrix::zeros(n, n);
            for j in 0..n {
                let mut x = vec![0.0; n];
                x[j] = h;
                let up = rate(&x, 0.0);
                x[j] = -h;
                let down = rate(&x, 0.0);
                for i in 0..n {
                    a[(i, j)] = (up[i] - down[i]) / (2.0 * h);
                }
            }
            let (up, down) = (rate(&vec![0.0; n], h), rate(&vec![0.0; n], -h));
            let b = nalgebra::DVector::from_iterator(n, (0..n).map(|i| (up[i] - down[i]) / (2.0 * h)));
            let c = nalgebra::DVector::from_iterator(
                n,
                (0..n).map(|j| {
                    let mut x = vec![0.0; n];
                    x[j] = h;
                    (ode.output)(&v, &x) / h
                }),
            );
            let lin = crate::ss::Ss { a, b, c, d: 0.0 }.to_tf();
            for w in [0.1, 2.0, 30.0] {
                let (x, y) = (g.at(w), lin.at(w));
                assert!((x - y).norm() < 1e-4 * x.norm(), "{} at {w}: {x} {y}", m.id);
            }
        }
    }

    #[test]
    fn every_number_has_its_own_short_name() {
        for m in MACHINES {
            for (i, a) in m.params.iter().enumerate() {
                assert!(a.name.chars().count() <= 19, "{}: {}", m.id, a.name);
                assert!(m.params[..i].iter().all(|b| b.name != a.name), "{}: {} twice", m.id, a.name);
            }
        }
    }
}
