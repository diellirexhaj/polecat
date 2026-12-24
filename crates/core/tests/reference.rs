//! Compares the engine with python-control and SciPy. `tools/reference.py` makes the numbers.

use nalgebra::{DMatrix, DVector};
use serde_json::Value;
use polecat_core::controller::{Controller, sections_of};
use polecat_core::freq::{from_db, margins, unstable_closed_loop_poles};
use polecat_core::sim::{Scenario, simulate_ideal};
use polecat_core::{C64, Tf, ss};

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
}

fn reference() -> Value {
    serde_json::from_str(include_str!("reference.json")).unwrap()
}

#[test]
fn margins_agree() {
    for v in reference()["loops"].as_array().unwrap() {
        let g = Tf::with_delay(&numbers(&v["num"]), &numbers(&v["den"]), v["delay"].as_f64().unwrap());
        let m = margins(&g);
        if let Some(p) = v["pm"].as_array() {
            let (deg, w) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
            let got = m.phase.unwrap();
            assert!((got.deg - deg).abs() < 1e-5 && (got.w / w - 1.0).abs() < 1e-7, "{g}: {got:?} against {deg} at {w}");
        }
        match (v["gm"].as_array(), m.gain_up) {
            (Some(p), Some(got)) => {
                let (want, w) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
                assert!((got.db - want).abs() < 1e-5 && (got.w / w - 1.0).abs() < 1e-6, "{g}: {got:?} against {want}");
            }
            (None, None) => {}
            // The reference leaves out the limit at standstill. It is one: a closed pole passes zero there.
            (None, Some(got)) if got.w == 0.0 => {
                let unstable = |k: f64| unstable_closed_loop_poles(&g.scaled(from_db(got.db) * k));
                assert_ne!(unstable(0.9999), unstable(1.0001), "{g}: {got:?}");
            }
            other => panic!("{g}: {other:?}"),
        }
        let ms = v["ms"].as_f64().unwrap();
        assert!((m.ms / ms - 1.0).abs() < 1e-4, "{g}: {} against {ms}", m.ms);
        if let Some(poles) = v["closed_poles"].as_array() {
            let got = g.closed_loop(0).poles();
            assert_eq!(m.stable, poles.iter().all(|p| p[0].as_f64().unwrap() < 0.0), "{g}");
            for p in poles {
                let p = C64::new(p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
                assert!(got.iter().any(|q| (p - q).norm() < 1e-6 * p.norm()), "{g}: {p} is missing in {got:?}");
            }
        }
    }
}

#[test]
fn step_responses_agree() {
    for v in reference()["steps"].as_array().unwrap() {
        let g = Tf::new(&numbers(&v["num"]), &numbers(&v["den"]));
        let (t, y) = (numbers(&v["t"]), numbers(&v["y"]));
        let s = Scenario { duration: *t.last().unwrap(), ..Default::default() };
        let got = simulate_ideal(&g, &Controller::default(), &s).unwrap();
        for (t, y) in t.iter().zip(&y) {
            let i = got.t.partition_point(|x| x < t).clamp(1, got.len() - 1);
            let f = (t - got.t[i - 1]) / (got.t[i] - got.t[i - 1]);
            let mine = got.y[i - 1] + f * (got.y[i] - got.y[i - 1]);
            assert!((mine - y).abs() < 1e-4, "{g} at {t}: {mine} against {y}");
        }
    }
}

#[test]
fn optimal_gains_agree() {
    for v in reference()["lqr"].as_array().unwrap() {
        let matrix = |v: &Value| {
            let rows: Vec<Vec<f64>> = v.as_array().unwrap().iter().map(numbers).collect();
            DMatrix::from_fn(rows.len(), rows.len(), |i, j| rows[i][j])
        };
        let k = ss::lqr(&matrix(&v["a"]), &DVector::from_vec(numbers(&v["b"])), &matrix(&v["q"]), v["r"].as_f64().unwrap()).unwrap();
        for (a, b) in k.iter().zip(numbers(&v["k"])) {
            assert!((a - b).abs() < 1e-7 * (1.0 + b.abs()), "{k} against {b}");
        }
    }
}

#[test]
fn digital_filters_agree() {
    for v in reference()["sampled"].as_array().unwrap() {
        let g = Tf::new(&numbers(&v["num"]), &numbers(&v["den"]));
        let s = sections_of(&g, v["ts"].as_f64().unwrap(), None).unwrap()[0];
        let (mut b, mut a) = (numbers(&v["b"]), numbers(&v["a"]));
        b.resize(3, 0.0);
        a.resize(3, 0.0);
        for (x, y) in [s.b0, s.b1, s.b2, s.a1, s.a2].iter().zip([b[0], b[1], b[2], a[1], a[2]]) {
            assert!((x - y).abs() < 1e-12, "{g}: {s:?} against {b:?} {a:?}");
        }
    }
}
