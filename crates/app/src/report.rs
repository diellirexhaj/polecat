//! A report as one HTML file with drawn charts: for lab reports, theses and colleagues.

use crate::plot::{bounds, pad, tick_text};
use crate::state::State;
use polecat_core::codegen::Language;
use polecat_core::freq::Point;
use polecat_core::ident::{Origin, Record};
use polecat_core::tf::{poly_text, tidy_digits};
use std::fmt::Write;

const BLUE: &str = "#257de0";
const ORANGE: &str = "#f47230";
const INK: &str = "#5f6c76";

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

struct Svg {
    out: String,
    x: [f64; 2],
    y: [f64; 2],
    log: bool,
}

const W: f64 = 640.0;
const H: f64 = 260.0;
const L: f64 = 56.0;
const T: f64 = 12.0;
const B: f64 = 34.0;

impl Svg {
    fn new(x: [f64; 2], y: [f64; 2], log: bool, x_name: &str, title: &str) -> Svg {
        let mut s = Svg { out: String::new(), x, y, log };
        let _ = write!(s.out, "<svg viewBox=\"0 0 {W} {H}\" role=\"img\" aria-label=\"{}\"><g font-family=\"ui-monospace,Consolas,monospace\" font-size=\"11\" fill=\"{INK}\">", escape(title));
        let step = nice((y[1] - y[0]) / 6.0);
        let mut k = (y[0] / step).ceil();
        while k * step <= y[1] {
            let p = s.py(k * step);
            let _ = write!(s.out, "<path d=\"M{L} {p:.1}H{}\" stroke=\"#e3e7ea\"/><text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>", W - 8.0, L - 6.0, p + 4.0, tick_text(k * step, step));
            k += 1.0;
        }
        let mut upright = |v: f64, t: String| {
            let p = s.px(v);
            let _ = write!(s.out, "<path d=\"M{p:.1} {T}V{}\" stroke=\"#e3e7ea\"/><text x=\"{p:.1}\" y=\"{}\" text-anchor=\"middle\">{t}</text>", H - B, H - B + 15.0);
        };
        if log {
            for e in x[0].log10().ceil() as i32..=x[1].log10().floor() as i32 {
                upright(10f64.powi(e), tidy_digits(10f64.powi(e), 3));
            }
        } else {
            let step = nice((x[1] - x[0]) / 8.0);
            let mut k = (x[0] / step).ceil();
            while k * step <= x[1] * (1.0 + 1e-12) {
                upright(k * step, tick_text(k * step, step));
                k += 1.0;
            }
        }
        let _ = write!(s.out, "<text x=\"{}\" y=\"{}\" text-anchor=\"end\" font-family=\"system-ui,sans-serif\">{}</text></g>", W - 8.0, H - 4.0, escape(x_name));
        s
    }

    fn px(&self, x: f64) -> f64 {
        let t = if self.log { (x / self.x[0]).ln() / (self.x[1] / self.x[0]).ln() } else { (x - self.x[0]) / (self.x[1] - self.x[0]) };
        L + t * (W - 8.0 - L)
    }
    fn py(&self, y: f64) -> f64 {
        let t = (y - self.y[0]) / (self.y[1] - self.y[0]);
        H - B - t * (H - B - T)
    }

    fn line(&mut self, points: impl Iterator<Item = (f64, f64)>, color: &str, width: f64, dashed: bool) {
        let mut d = String::new();
        let mut last = (f64::NAN, f64::NAN);
        for (x, y) in points {
            let (a, b) = (self.px(x), self.py(y).clamp(-500.0, 1000.0));
            if !(a.is_finite() && b.is_finite()) || a < L - 1.0 || a > W {
                last = (f64::NAN, f64::NAN);
                continue;
            }
            if (a - last.0).abs() < 0.25 && (b - last.1).abs() < 0.25 {
                continue;
            }
            let _ = write!(d, "{}{a:.1} {b:.1}", if last.0.is_nan() { "M" } else { "L" });
            last = (a, b);
        }
        let dash = if dashed { " stroke-dasharray=\"6 4\"" } else { "" };
        let _ = write!(self.out, "<path d=\"{d}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width}\" stroke-linejoin=\"round\"{dash} clip-path=\"url(#area)\"/>");
    }

    fn end(mut self) -> String {
        self.out += "</svg>";
        self.out
    }
}

fn nice(raw: f64) -> f64 {
    let e = 10f64.powf(raw.abs().max(1e-300).log10().floor());
    let m = raw / e;
    e * if m <= 1.0 { 1.0 } else if m <= 2.0 { 2.0 } else if m <= 5.0 { 5.0 } else { 10.0 }
}

fn key(items: &[(&str, &str)]) -> String {
    let mut s = String::from("<p class=key>");
    for (c, n) in items {
        let _ = write!(s, "<span><i style=\"background:{c}\"></i>{}</span>", escape(n));
    }
    s + "</p>"
}

pub fn html(s: &State) -> String {
    let sig = s.project.source.signals();
    let now = &s.a.now;
    let axis = |name: &str, unit: &str| if unit.is_empty() { name.to_string() } else { format!("{name} in {unit}") };
    let mut b = String::new();
    let _ = write!(b, "<h1>{}</h1>", escape(&s.project.name));
    if !s.project.notes.trim().is_empty() {
        for p in s.project.notes.split("\n\n") {
            let _ = write!(b, "<p>{}</p>", escape(p.trim()));
        }
    }

    b += "<h2>Machine</h2>";
    if let Some((m, v)) = s.project.source.library() {
        let _ = write!(b, "<p>{}. {}</p><table>", escape(m.name), escape(m.about));
        for (p, x) in m.params.iter().zip(v) {
            let _ = write!(b, "<tr><td>{}<td class=n>{} {}", escape(p.name), tidy_digits(*x, 5), escape(p.unit));
        }
        b += "</table>";
    }
    let g = &s.a.plant;
    let tail = if g.delay > 0.0 { format!(" · e<sup>−{} s</sup>", tidy_digits(g.delay, 4)) } else { String::new() };
    let _ = write!(b, "<div class=tf>G(s) = <span class=frac><span>{}</span><span>{}</span></span>{tail}</div>", escape(&poly_text(&g.num, "s")), escape(&poly_text(&g.den, "s")));
    let _ = write!(b, "<p>{}</p>", escape(&crate::panels::nature(s)));

    b += "<h2>Controller</h2><table>";
    let c = &s.project.controller;
    let mut row = |n: &str, v: String| {
        let _ = write!(b, "<tr><td>{}<td class=n>{}", escape(n), escape(&v));
    };
    if c.gain != 1.0 {
        row("Loop gain", tidy_digits(c.gain, 5));
    }
    if c.pid_on {
        row("Kp", tidy_digits(c.pid.kp, 5));
        row("Ki", tidy_digits(c.pid.ki, 5));
        row("Kd", tidy_digits(c.pid.kd, 5));
        row("Time constant of the derivative filter", polecat_core::advice::duration(c.pid.tf));
        row("Reference weight", tidy_digits(c.pid.b, 3));
    }
    for q in c.blocks.iter().filter(|q| q.on) {
        let t = q.kind.transfer();
        row(q.kind.name(), format!("({}) / ({})", poly_text(&t.num, "s"), poly_text(&t.den, "s")));
    }
    row("Sample time", polecat_core::advice::duration(s.project.reality.sample));
    if s.project.reality.limits_on {
        row("Limits of the actuator", format!("{} … {} {}", tidy_digits(s.project.reality.u_min, 4), tidy_digits(s.project.reality.u_max, 4), sig.input_unit));
    }
    b += "</table>";

    let _ = write!(b, "<h2>Answer to the test “{}”</h2>", escape(s.project.scenario.shape.name()));
    b += &key(&[(BLUE, "calculated"), (ORANGE, "on the chip"), (INK, "wanted")]);
    type Pick = fn(&polecat_core::sim::Trace) -> &Vec<f64>;
    let charts: [(&str, &str, Pick); 2] = [(&sig.output, &sig.output_unit, |t| &t.y), (&sig.input, &sig.input_unit, |t| &t.u)];
    for (i, (name, unit, pick)) in charts.into_iter().enumerate() {
        let mut all: Vec<f64> = vec![0.0];
        let (rl, rh) = bounds(now.ideal.iter().flat_map(|t| t.r.iter()));
        // The way from the rest to the target belongs to the picture.
        let (rl, rh) = (rl.min(0.0), rh.max(0.0));
        for t in now.ideal.iter().chain(&now.real) {
            let (lo, hi) = bounds(pick(t));
            all.extend([lo, hi]);
        }
        if i == 0 {
            // A runaway must not flatten the rest.
            let far = 3.0 * (rh - rl).max(1e-12);
            all.iter_mut().for_each(|x| *x = x.clamp(rl - far, rh + far));
            all.extend([rl, rh]);
        } else if let Some(t) = &now.real {
            // On paper an actuator may do anything. The real one sets the scale.
            let (lo, hi) = bounds(pick(t));
            let far = 1.5 * (hi - lo).max(1e-12);
            all.iter_mut().for_each(|x| *x = x.clamp(lo.min(0.0) - far, hi.max(0.0) + far));
        }
        let (lo, hi) = bounds(&all);
        let _ = write!(b, "<h3>{}</h3>", escape(&axis(name, unit)));
        let mut v = Svg::new([0.0, s.project.scenario.duration], pad(lo, hi, 0.06), false, "time in s", name);
        if i == 0
            && let Some(t) = &now.ideal
        {
            v.line(t.t.iter().copied().zip(t.r.iter().copied()), INK, 1.4, true);
        }
        if let Some(t) = &now.ideal {
            v.line(t.t.iter().copied().zip(pick(t).iter().copied()), BLUE, 2.0, false);
        }
        if let Some(t) = &now.real {
            v.line(t.t.iter().copied().zip(pick(t).iter().copied()), ORANGE, 2.0, false);
        }
        b += &v.end();
    }

    b += "<h2>Bode diagram of the open loop</h2>";
    b += &key(&[(BLUE, "calculated"), (ORANGE, "with the delay of the chip")]);
    let x = [s.a.w[0], s.a.w[s.a.w.len() - 1]];
    let parts: [(&str, fn(&Point) -> f64); 2] = [("Magnitude in dB", |p| p.mag_db), ("Phase in degrees", |p| p.phase)];
    for (name, f) in parts {
        let (lo, hi) = bounds(&now.points.iter().map(f).collect::<Vec<_>>());
        let y = if name.starts_with('M') { pad(lo.max(-80.0), hi.min(80.0), 0.05) } else { pad(lo.max(hi - 400.0), hi, 0.05) };
        let _ = write!(b, "<h3>{name}</h3>");
        let mut v = Svg::new(x, y, true, "frequency in rad/s", name);
        v.line(s.a.chip.iter().map(|p| (p.w, f(p))), ORANGE, 1.6, false);
        v.line(now.points.iter().map(|p| (p.w, f(p))), BLUE, 2.0, false);
        b += &v.end();
    }

    b += "<h2>Numbers</h2><table>";
    for (i, r) in crate::dock::numbers_for_report(s).iter().enumerate() {
        let tag = if i == 0 { "th" } else { "td" };
        let _ = write!(b, "<tr><{tag}>{}<{tag} class=n>{}<{tag} class=n>{}", escape(&r[0]), escape(&r[1]), escape(&r[2]));
    }
    b += "</table><h2>Assessment</h2><ul>";
    for f in &s.a.findings {
        let _ = write!(b, "<li><b>{}.</b> {}", escape(&f.title), escape(&f.text));
    }
    b += "</ul>";
    if let Ok(code) = s.code(Language::C) {
        let _ = write!(b, "<h2>Code</h2><pre>{}</pre>", escape(&code));
    }

    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>{}</title><style>\
        body{{font:15px/1.5 system-ui,sans-serif;color:#12181c;max-width:760px;margin:40px auto;padding:0 20px}}\
        h1{{font-size:28px;line-height:1.2}}h2{{font-size:19px;margin:36px 0 8px;border-top:1px solid #cdd4d9;padding-top:14px}}h3{{font-size:14px;margin:14px 0 2px}}\
        table{{border-collapse:collapse}}td,th{{padding:3px 22px 3px 0;border-bottom:1px solid #e9edf0;text-align:left;font-weight:400}}th{{color:#5f6c76}}\
        .n{{font-family:ui-monospace,Consolas,monospace;font-size:13px;text-align:right}}\
        .tf{{font-family:ui-monospace,Consolas,monospace;margin:14px 0;overflow-x:auto}}.frac{{display:inline-block;vertical-align:middle;text-align:center}}.frac span{{display:block;padding:2px 8px}}.frac span+span{{border-top:1px solid #12181c}}\
        .key span{{margin-right:18px;font-size:13px;color:#3f4b54}}.key i{{display:inline-block;width:14px;height:3px;margin-right:6px;vertical-align:middle}}\
        svg{{width:100%;height:auto;display:block}}pre{{font-size:12px;line-height:1.45;background:#f6f8f9;padding:14px;overflow-x:auto}}\
        footer{{margin:40px 0;color:#5f6c76;font-size:13px}}@media print{{pre{{white-space:pre-wrap}}h2{{break-after:avoid}}svg{{break-inside:avoid}}}}</style>\
        <svg width=0 height=0 style=\"position:absolute\"><clipPath id=area><rect x={L} y={T} width={} height={} /></clipPath></svg>{b}<footer>Made with Polecat {}</footer></html>",
        escape(&s.project.name),
        W - 8.0 - L,
        H - B - T,
        env!("CARGO_PKG_VERSION")
    )
}

/// The curves of a test as a table for a spreadsheet.
pub fn csv(s: &State) -> String {
    let mut out = String::from("time,reference,output calculated,input calculated,output on the chip,input on the chip\n");
    let (Some(a), b) = (&s.a.now.ideal, &s.a.now.real) else { return out };
    use crate::plot::sample_at;
    for i in 0..a.len() {
        let (t, r, y, u) = (a.t[i], a.r[i], a.y[i], a.u[i]);
        let real = |v: fn(&polecat_core::sim::Trace) -> &Vec<f64>| b.as_ref().and_then(|b| sample_at(&b.t, v(b), t)).map_or(String::new(), |x| format!("{x:.6e}"));
        let _ = writeln!(out, "{t:.6e},{r:.6e},{y:.6e},{u:.6e},{},{}", real(|b| &b.y), real(|b| &b.u));
    }
    out
}

/// A recording as a table that [`polecat_core::ident::read_table`] and every spreadsheet understands.
pub fn record_csv(r: &Record) -> String {
    let head = |name: &str, unit: &str| {
        let t = if unit.is_empty() { name.to_string() } else { format!("{name} ({unit})") };
        if t.contains([',', '"', '\n']) { format!("\"{}\"", t.replace('"', "\"\"")) } else { t }
    };
    let (u, y) = match &r.origin {
        Origin::File { input, input_unit, output, output_unit } => (head(input, input_unit), head(output, output_unit)),
        Origin::Machine(id) => polecat_core::plants::find(id).map_or(("input".into(), "output".into()), |m| (head(m.input, m.input_unit), head(m.output, m.output_unit))),
        Origin::Unknown => ("input".into(), "output".into()),
    };
    // Nine digits are more than any converter gives, and hide what binary numbers do to 0.3.
    let n = |x: f64| format!("{x:.8e}").parse::<f64>().unwrap_or(x);
    let closed = r.r.len() == r.len();
    let mut out = format!("time (s),{u},{y}{}\n", if closed { ",reference" } else { "" });
    for i in 0..r.len() {
        let _ = write!(out, "{},{},{}", n(i as f64 * r.dt), n(r.u[i]), n(r.y[i]));
        if closed {
            let _ = write!(out, ",{}", n(r.r[i]));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use polecat_core::plants::MACHINES;
    use polecat_core::project::Project;

    #[test]
    fn every_machine_gets_a_complete_report() {
        for m in MACHINES {
            let mut p = Project::for_machine(m.id);
            p.name = "<b>odd & name</b>".into();
            let s = State::new(p, Default::default());
            let h = html(&s);
            assert!(!h.contains("NaN") && !h.contains("<b>odd"), "{}", m.id);
            assert!(!h.contains("inf "), "{}", m.id);
            assert_eq!(h.matches("<svg").count(), h.matches("</svg>").count());
            assert_eq!(h.matches("<svg").count(), 5, "{}", m.id);
            // The answer of the machine really is in the picture, from the rest to the target.
            let first = h.split("aria-label").nth(1).unwrap();
            let line = first.split(BLUE).next().unwrap().rsplit("<path d=\"").next().unwrap();
            let ys: Vec<f64> = line.split(['M', 'L']).filter_map(|p| p.split_whitespace().nth(1)?.trim_end_matches('"').parse().ok()).collect();
            let (lo, hi) = bounds(&ys);
            let size = s.project.scenario.size;
            let (a, b) = s.a.now.ideal.as_ref().map_or((0.0, f64::INFINITY), |t| bounds(&t.y));
            if b > 3.9 * size || a < -2.9 * size {
                // Something that swings that far leaves the picture, and that is right.
                continue;
            }
            assert!(ys.len() > 15 && lo >= -1.0 && hi <= H - B + 1.0, "{}: {} points from {lo} to {hi}", m.id, ys.len());
            assert!(hi - lo > 0.3 * H, "{}: flat", m.id);
        }
    }

    #[test]
    fn the_table_can_be_read_back() {
        let s = State::new(Project::default(), Default::default());
        let t = polecat_core::ident::read_table(&csv(&s)).unwrap();
        assert_eq!(t.columns.len(), 6);
        assert_eq!(t.columns[0].len(), s.a.now.ideal.as_ref().unwrap().len());
    }
}
