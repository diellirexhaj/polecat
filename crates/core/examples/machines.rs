//! Tunes every machine of the library and prints how it does in the simulated reality.

use polecat_core::freq::margins;
use polecat_core::plants::MACHINES;
use polecat_core::project::{Project, tune};
use polecat_core::sim::step_info;
use polecat_core::tune::Wish;
use std::time::Instant;

fn main() {
    println!("{:<15}{:>9}{:>9}{:>9}{:>8}{:>8}{:>8}{:>6}{:>10}", "machine", "rise", "settling", "over %", "error %", "Ms", "PM °", "b", "tuned in");
    for m in MACHINES {
        let mut p = Project::for_machine(m.id);
        let g = p.source.tf().unwrap();
        let start = Instant::now();
        p.controller.pid = match tune(&p, &g, &Wish::default()) {
            Ok(pid) => pid,
            Err(e) => {
                println!("{:<15}{e}", m.id);
                continue;
            }
        };
        let took = start.elapsed();
        let i = step_info(&p.real(&g).unwrap(), &p.scenario).unwrap_or_default();
        let k = margins(&p.controller.transfer().series(&p.plant_with_chip(&g)));
        let time = |t: Option<f64>| t.map_or("–".into(), polecat_core::advice::duration);
        println!(
            "{:<15}{:>9}{:>9}{:>9.1}{:>8.1}{:>8.2}{:>8.0}{:>6}{:>7} ms",
            m.id, time(i.rise), time(i.settling), i.overshoot, i.error, k.ms,
            k.phase.map_or(f64::NAN, |p| p.deg), p.controller.pid.b, took.as_millis()
        );
    }
}
