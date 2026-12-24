//! The panel on the left: machine, design and reality.

use crate::charts::complex;
use crate::kit::{self, Icon, Row, choice, explain, fact, icon, main_button, note, problem, quiet, section, show_number, switch};
use crate::state::{Chart, Origin, State, Step, Tab};
use crate::theme::{Role, medium, mono, pal, text};
use crate::work::feedforward_of;
use egui::{Align2, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use polecat_core::Tf;
use polecat_core::advice::duration;
use polecat_core::controller::{AntiWindup, Block, Kind};
use polecat_core::ident::{self, Record, name_and_unit};
use polecat_core::parse::parse;
use polecat_core::plants::MACHINES;
use polecat_core::project::Source;
use polecat_core::sim::Shape;
use polecat_core::tf::{poly_text, tidy_digits};
use polecat_core::tune::{Form, Goal, Lqg, lqg};

pub fn show(ui: &mut Ui, s: &mut State) {
    match s.set.step {
        Step::Machine => machine(ui, s),
        Step::Design => design(ui, s),
        Step::Reality => reality(ui, s),
        Step::Board => crate::board::panel(ui, s),
        Step::Code => crate::code::panel(ui, s),
    }
    ui.add_space(20.0);
}

// ---- Machine ----

fn machine(ui: &mut Ui, s: &mut State) {
    ui.add_space(8.0);
    choice(
        ui,
        &mut s.origin,
        &[
            (Origin::Library, "Library", "Fifteen machines with real numbers that you can change."),
            (Origin::Formula, "Formula", "Type the transfer function, for example from a lecture or a data sheet."),
            (Origin::Measured, "Measured", "Let Polecat find the model from a recording of the real machine."),
        ],
    );
    match s.origin {
        Origin::Library => library(ui, s),
        Origin::Formula => formula(ui, s),
        Origin::Measured => measured(ui, s),
    }
    if let Some(t) = &s.trouble {
        ui.add_space(6.0);
        problem(ui, t);
    }
    section(ui, "What it is");
    fraction(ui, &s.a.plant);
    ui.add_space(4.0);
    note(ui, &nature(s));
    ui.add_space(2.0);
    let g = &s.a.plant;
    let list = |v: Vec<polecat_core::C64>| -> String {
        let mut out: Vec<String> = vec![];
        for q in v.iter().filter(|q| q.im > -1e-9 * q.norm()) {
            out.push(complex(*q));
        }
        if out.is_empty() { "none".into() } else { out.join(",  ") }
    };
    fact(ui, "Poles", &list(g.poles()), "The poles decide how the machine moves by itself. All of them left of zero means stable.");
    fact(ui, "Zeros", &list(g.zeros()), "A zero on the right side means the machine first goes the wrong way.");
    let dc = g.dc_gain();
    fact(ui, "Gain at rest", &if dc.is_finite() { show_number(dc) } else { "∞, it integrates".into() }, "How far the output goes for one unit of input, once everything has settled.");
    if g.delay > 0.0 {
        fact(ui, "Dead time", &duration(g.delay), "Time in which nothing happens at all. The hardest thing to control.");
    }
    ui.add_space(8.0);
    if main_button(ui, "Design a controller", true).clicked() {
        s.set.step = Step::Design;
    }
}

/// One sentence about the character of a machine.
pub fn nature(s: &State) -> String {
    let g = &s.a.plant;
    let sig = s.project.source.signals();
    let poles = g.poles();
    let size = poles.iter().map(|p| p.norm()).fold(0.0, f64::max).max(1e-300);
    if let Some(p) = poles.iter().map(|p| p.re).filter(|x| *x > 1e-7 * size).reduce(f64::max) {
        return format!("Unstable: left alone, every deviation doubles in {}. It only works with a controller.", duration(std::f64::consts::LN_2 / p));
    }
    // Without any damping it never comes to rest, and there is no time to name.
    if let Some(p) = poles.iter().find(|p| p.im > 1e-7 * size && p.re.abs() <= 1e-7 * size) {
        return format!("Swings forever at {} once something has pushed it, because nothing damps it.", crate::charts::freq_text(p.norm(), s.set.hertz));
    }
    match g.integrators() {
        0 => {
            let slow = poles.iter().map(|p| -p.re).filter(|x| *x > 0.0).fold(f64::INFINITY, f64::min);
            let swing = poles.iter().filter(|p| p.im > 0.0).map(|p| (-p.re / p.norm(), p.norm())).min_by(|a, b| a.0.total_cmp(&b.0));
            let per = if sig.input_unit.is_empty() { "per unit of input".to_string() } else { format!("{} per {}", sig.output_unit, sig.input_unit) };
            let first = format!("Stable: settles after about {} at {} {per}.", duration(4.0 / slow), show_number(g.dc_gain()));
            match swing {
                Some((zeta, w)) if zeta < 0.4 => format!("{first} It rings at {} with little damping (ζ {}).", crate::charts::freq_text(w, s.set.hertz), tidy_digits(zeta, 2)),
                _ => first,
            }
        }
        1 => "Integrating: a constant input makes the output run on at constant speed.".into(),
        n => format!("Integrates {n} times: a constant input makes the output run away faster and faster."),
    }
}

/// The transfer function, set as a fraction.
fn fraction(ui: &mut Ui, g: &Tf) {
    let p = pal();
    let w = ui.available_width();
    let mut size = 12.5;
    let (mut n, mut d);
    loop {
        n = ui.painter().layout_no_wrap(poly_text(&g.num, "s"), mono(size), p.ink);
        d = ui.painter().layout_no_wrap(poly_text(&g.den, "s"), mono(size), p.ink);
        if size <= 8.0 || n.size().x.max(d.size().x) < w - 60.0 {
            break;
        }
        size -= 0.5;
    }
    let long = n.size().x.max(d.size().x);
    let (rect, r) = ui.allocate_exact_size(vec2(w, 46.0), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(3), p.plot);
    let tail = if g.delay > 0.0 { format!(" · e^(−{} s)", tidy_digits(g.delay, 3)) } else { String::new() };
    let t = ui.painter().layout_no_wrap(tail, mono(size), p.ink2);
    let x0 = rect.center().x - (long + t.size().x) / 2.0;
    let c = pos2(x0 + long / 2.0, rect.center().y);
    ui.painter().hline(x0 - 3.0..=x0 + long + 3.0, c.y, Stroke::new(1.0, p.ink2));
    ui.painter().galley(pos2(c.x - n.size().x / 2.0, c.y - n.size().y - 3.0), n, p.ink);
    ui.painter().galley(pos2(c.x - d.size().x / 2.0, c.y + 3.0), d, p.ink);
    let ty = c.y - t.size().y / 2.0;
    ui.painter().galley(pos2(x0 + long + 4.0, ty), t, p.ink2);
    explain(&r, "The transfer function: output divided by input. Click to copy it as text.");
    if r.clicked() {
        ui.ctx().copy_text(crate::state::formula_text(g));
    }
}

pub fn pick_machine(ctx: &egui::Context, s: &mut State, id: &str) {
    s.use_source(Source::machine(id), "");
    s.origin = Origin::Library;
    s.tune(ctx);
}

fn library(ui: &mut Ui, s: &mut State) {
    let p = pal();
    ui.add_space(6.0);
    let now = s.project.source.library().map(|(m, _)| m);
    let title = now.map_or("Choose a machine", |m| m.name);
    let button = egui::Button::new(RichText::new(title).font(medium(12.5))).min_size(vec2(ui.available_width(), 27.0)).right_text(RichText::new("▼").size(8.0).color(p.ink3));
    let mut chosen = None;
    let (r, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
        kit::popup_width(ui, 262.0);
        egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
            let mut group = "";
            for m in MACHINES {
                if m.group != group {
                    group = m.group;
                    ui.add_space(4.0);
                    ui.label(RichText::new(group).font(text(11.0)).color(p.ink3));
                }
                let r = ui.selectable_label(now.is_some_and(|n| n.id == m.id), m.name);
                explain(&r, m.about);
                if r.clicked() {
                    chosen = Some(m.id);
                    ui.close();
                }
            }
        });
    });
    explain(&r, "Choose another machine.");
    if let Some(id) = chosen {
        pick_machine(ui.ctx(), s, id);
        return;
    }
    let Some(m) = now else {
        note(ui, "The machine now is a formula or a model. Pick one here to replace it.");
        return;
    };
    ui.add_space(2.0);
    note(ui, m.about);
    section(ui, "Its numbers");
    let defaults = m.defaults();
    if let Source::Library { values, .. } = &mut s.project.source {
        for (q, v) in m.params.iter().zip(values.iter_mut()) {
            // Two decades around the usual value are enough for the slider; the field takes everything.
            let help = format!("{}. Usual value {} {}.", q.name, show_number(q.value), q.unit);
            let mut row = Row::new(q.name, q.min..=q.max).unit(q.unit).help(&help);
            row = if q.value > 0.0 { row.follow(q.value) } else { row };
            row.show(ui, v);
        }
        if *values != defaults && quiet(ui, "Back to the usual numbers", "Undoes all changes of this machine.").clicked() {
            *values = defaults;
        }
    }
}

const EXAMPLES: [(&str, &str); 6] = [
    ("10/(s^2 + 2s)", "a motor with position output"),
    ("1.2*exp(-4s)/(30s + 1)", "oven with dead time"),
    ("4/(s^2 + 0.4s + 4)", "something that rings"),
    ("5/(s^2 - 9)", "something that falls over"),
    ("(1 - s)/(s + 1)^3", "goes the wrong way first"),
    ("zpk([-2], [0, -1, -8], 6)", "zeros, poles"),
];

fn formula(ui: &mut Ui, s: &mut State) {
    ui.add_space(6.0);
    let r = ui.add(egui::TextEdit::multiline(&mut s.formula).font(mono(12.5)).desired_rows(2).desired_width(f32::INFINITY).hint_text("10/(s^2 + 2s)"));
    explain(&r, "The transfer function of the machine. Fractions, powers, tf([..],[..]), zpk(..) and exp(-Ts) for dead time all work.");
    let mut new = r.changed().then(|| s.formula.clone());
    ui.add_space(4.0);
    note(ui, "Examples");
    for (f, what) in EXAMPLES {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, what));
        let p = pal();
        if r.hovered() || r.has_focus() {
            ui.painter().rect_filled(rect, CornerRadius::same(2), p.hover);
        }
        let g = ui.painter().layout_no_wrap(f.into(), mono(11.0), p.ink2);
        let w = g.size().x;
        ui.painter().galley(pos2(rect.left() + 4.0, rect.center().y - g.size().y / 2.0), g, p.ink2);
        let hint = ui.painter().layout_no_wrap(what.into(), text(10.5), p.ink3);
        if w + hint.size().x + 16.0 < rect.width() {
            ui.painter().galley(pos2(rect.right() - 4.0 - hint.size().x, rect.center().y - hint.size().y / 2.0), hint, p.ink3);
        }
        explain(&r, &format!("Uses {f}: {what}."));
        if r.clicked() {
            s.formula = f.into();
            new = Some(f.into());
        }
    }
    if let Some(t) = new {
        let source = Source::Formula { text: t.clone() };
        match parse(&t).and_then(|_| source.tf()) {
            Ok(g) => {
                s.formula_trouble = None;
                // While typing, only the machine changes. A new kind of machine gets new limits too.
                if matches!(s.project.source, Source::Formula { .. }) && !EXAMPLES.iter().any(|e| e.0 == t) {
                    s.project.source = source;
                } else {
                    let keep = s.formula.clone();
                    s.use_source(source, "My machine");
                    s.formula = keep;
                }
                let _ = g;
                s.tune_soon = true;
            }
            Err(e) => s.formula_trouble = Some(e),
        }
    }
    if let Some(e) = &s.formula_trouble {
        ui.add_space(4.0);
        problem(ui, e);
    }
}

/// Columns of a file that is being loaded.
pub struct Import {
    pub name: String,
    pub table: polecat_core::ident::Table,
    pub time: Option<usize>,
    pub u: usize,
    pub y: usize,
    pub r: Option<usize>,
    pub dt: f64,
    pub scale: f64,
}

impl Import {
    pub fn new(name: &str, table: polecat_core::ident::Table) -> Import {
        let (time, u, y, r) = table.guess();
        // Times in milliseconds or microseconds are common on small boards.
        let head = time.map(|t| table.names[t].to_lowercase()).unwrap_or_default();
        let scale = if head.contains("us") || head.contains("µs") || head.contains("micro") {
            1e-6
        } else if head.contains("ms") || head.contains("milli") {
            1e-3
        } else {
            1.0
        };
        Import { name: name.into(), table, time, u, y, r, dt: 0.01, scale }
    }

    pub fn record(&self) -> Result<Record, String> {
        let c = &self.table.columns;
        let n = c[self.y].len();
        let t: Vec<f64> = match self.time {
            Some(i) => c[i].iter().map(|x| x * self.scale).collect(),
            None => (0..n).map(|i| i as f64 * self.dt).collect(),
        };
        let none = vec![];
        let mut r = Record::from_samples(&self.name, &t, &c[self.u], &c[self.y], self.r.map_or(&none, |r| &c[r]))?;
        let ((input, input_unit), (output, output_unit)) = (name_and_unit(&self.table.names[self.u]), name_and_unit(&self.table.names[self.y]));
        r.origin = ident::Origin::File { input, input_unit, output, output_unit };
        Ok(r)
    }
}

/// Puts a recording from a file into the project and looks for its model.
pub fn take_recording(ctx: &egui::Context, s: &mut State, r: polecat_core::ident::Record) {
    s.add_record(r);
    s.fit(ctx);
    s.show_chart(Chart::Measurement);
}

fn import(ui: &mut Ui, s: &mut State) {
    let Some(i) = &mut s.import else { return };
    section(ui, "New recording");
    note(ui, &format!("{}: {} rows. Which column is what?", i.name, i.table.columns[0].len()));
    let names = i.table.names.clone();
    let pick = |ui: &mut Ui, label: &str, now: &mut Option<usize>, none: Option<&str>| {
        ui.horizontal(|ui| {
            ui.add_sized([70.0, 20.0], egui::Label::new(RichText::new(label).font(text(12.0)).color(pal().ink2)));
            let shown = now.map_or(none.unwrap_or("–").to_string(), |k| names[k].clone());
            egui::ComboBox::from_id_salt(label).selected_text(shown).width(150.0).show_ui(ui, |ui| {
                if let Some(n) = none {
                    ui.selectable_value(now, None, n);
                }
                for (k, n) in names.iter().enumerate() {
                    ui.selectable_value(now, Some(k), n);
                }
            });
        });
    };
    pick(ui, "Time", &mut i.time, Some("not in the file"));
    let (mut u, mut y) = (Some(i.u), Some(i.y));
    pick(ui, "Input", &mut u, None);
    pick(ui, "Output", &mut y, None);
    pick(ui, "Reference", &mut i.r, Some("none"));
    i.u = u.unwrap_or(0);
    i.y = y.unwrap_or(0);
    if i.time.is_none() {
        Row::new("Sample time", 0.001..=100_000.0).log().unit("ms").scale(1e3).help("Time from one row to the next.").show(ui, &mut i.dt);
    } else {
        ui.horizontal(|ui| {
            ui.add_sized([70.0, 20.0], egui::Label::new(RichText::new("Time is in").font(text(12.0)).color(pal().ink2)));
            for (k, n) in [(1.0, "s"), (1e-3, "ms"), (1e-6, "µs")] {
                ui.selectable_value(&mut i.scale, k, n);
            }
        });
    }
    let result = i.record();
    match &result {
        Ok(r) => note(ui, &format!("{} samples, one every {}, {} in total.", r.len(), duration(r.dt), duration(r.duration()))),
        Err(e) => problem(ui, e),
    }
    let mut done = false;
    if main_button(ui, "Use this recording", result.is_ok()).clicked()
        && let Ok(r) = result
    {
        take_recording(ui.ctx(), s, r);
        done = true;
    }
    if quiet(ui, "Cancel", "Does not load the file.").clicked() {
        done = true;
    }
    if done {
        s.import = None;
    }
}

fn measured(ui: &mut Ui, s: &mut State) {
    ui.add_space(6.0);
    ui.columns(2, |c| {
        let r = c[0].add_sized([c[0].available_width(), 26.0], egui::Button::new("Load a file…"));
        explain(&r, "A text file with one row per sample: time, input, output. Any separator works. Files can also be dropped into the window.");
        if r.clicked() {
            crate::files::open_table(c[0].ctx(), s);
        }
        let r = c[1].add_sized([c[1].available_width(), 26.0], egui::Button::new("Record one"));
        explain(&r, "Measures the machine with a board, or with the simulated board.");
        if r.clicked() {
            s.set.step = Step::Board;
        }
    });
    import(ui, s);
    if s.project.records.is_empty() {
        ui.add_space(4.0);
        note(ui, "A recording needs the input (voltage, PWM, power) and the output (speed, angle, temperature) while the input changes at least once.");
        return;
    }
    section(ui, "Recordings");
    records(ui, s);
    fits(ui, s);
}

fn records(ui: &mut Ui, s: &mut State) {
    let mut gone = None;
    let mut chosen = None;
    for (i, r) in s.project.records.iter().enumerate() {
        let on = s.record.as_ref() == Some(&r.name);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 28.0;
            let b = egui::Button::selectable(on, RichText::new(kit::short(&r.name, 26))).right_text(RichText::new(duration(r.duration())).font(mono(10.5)).color(pal().ink3)).min_size(vec2(w, 22.0));
            if ui.add(b).clicked() {
                chosen = Some(r.name.clone());
            }
            if icon(ui, Icon::Close, "Remove", "Removes this recording from the project.").clicked() {
                gone = Some(i);
            }
        });
    }
    if let Some(n) = chosen {
        s.record = Some(n);
        s.show_chart(Chart::Measurement);
    }
    if let Some(i) = gone {
        let r = s.project.records.remove(i);
        if s.record.as_ref() == Some(&r.name) {
            s.record = s.project.records.first().map(|r| r.name.clone());
        }
    }
}

fn fits(ui: &mut Ui, s: &mut State) {
    section(ui, "Models that fit");
    if s.fitting.busy() {
        ui.horizontal(|ui| {
            ui.spinner();
            note(ui, "Trying all the model forms…");
        });
        return;
    }
    let Some(list) = s.chosen_fits().map(<[_]>::to_vec) else {
        if main_button(ui, "Find the model", s.chosen_record().is_some()).clicked() {
            s.fit(ui.ctx());
            s.show_chart(Chart::Measurement);
        }
        return;
    };
    if list.is_empty() {
        problem(ui, "No model fits. Does the input change in this recording, and does the output answer?");
        return;
    }
    let p = pal();
    let mut used = None;
    for (i, f) in list.iter().enumerate() {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, f.model.name()));
        let on = s.fit_shown.min(list.len() - 1) == i;
        if on || r.hovered() || r.has_focus() {
            ui.painter().rect_filled(rect, CornerRadius::same(2), if on { p.hover } else { p.bar });
        }
        ui.painter().text(rect.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, f.model.name(), if f.recommended { medium(12.0) } else { text(12.0) }, p.ink);
        let bar = Rect::from_min_max(pos2(rect.right() - 98.0, rect.center().y - 2.0), pos2(rect.right() - 50.0, rect.center().y + 2.0));
        ui.painter().rect_filled(bar, CornerRadius::ZERO, p.line);
        let part = (f.percent / 100.0).clamp(0.0, 1.0) as f32;
        ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * part, 4.0)), CornerRadius::ZERO, Role::Ideal.color());
        ui.painter().text(pos2(rect.right() - 5.0, rect.center().y), Align2::RIGHT_CENTER, format!("{} %", tidy_digits(f.percent.max(0.0), 3)), mono(11.0), p.ink);
        let more = if f.recommended { " Recommended: the simplest one that explains the recording." } else { "" };
        explain(&r, &format!("{}. Explains {} % of the measured movement.{more}", f.model.formula(), tidy_digits(f.percent, 3)));
        if r.clicked() {
            s.fit_shown = i;
        }
        if r.double_clicked() {
            used = Some(i);
        }
    }
    let i = s.fit_shown.min(list.len() - 1);
    let f = &list[i];
    ui.add_space(3.0);
    for v in &f.values {
        let (name, value) = fitted(v);
        fact(ui, name, &value, "Value of the model, and how far it can be off (one standard deviation).");
    }
    ui.add_space(4.0);
    if main_button(ui, "Use this model", true).clicked() {
        used = Some(i);
    }
    if let Some(i) = used {
        crate::board::use_fit(ui.ctx(), s, i);
    }
    if let Some(t) = s.rest_note() {
        ui.add_space(4.0);
        note(ui, &format!("The machine on the screen is a model from a file. {}", t.replace('\n', " ")));
    }
}

/// Name and text of one value of a fitted model, each in its own unit.
fn fitted(v: &polecat_core::ident::Value) -> (&str, String) {
    let part = format!("± {} %", tidy_digits(v.doubt * 100.0, 2));
    match v.name.as_str() {
        // The doubt of the dead time is in seconds, because the time itself is often zero.
        "L" if v.value.abs() < 0.2 * v.doubt => ("Dead time L", format!("none  ± {}", duration(v.doubt))),
        "L" => ("Dead time L", format!("{}  ± {}", duration(v.value), duration(v.doubt))),
        "K" => ("Gain K", format!("{}  {part}", tidy_digits(v.value, 4))),
        "T" => ("Time constant T", format!("{}  {part}", duration(v.value))),
        "T₀" => ("Zero T₀", format!("{}  {part}", duration(v.value))),
        "ω" => ("Own frequency ω", format!("{} rad/s  {part}", tidy_digits(v.value, 4))),
        "ζ" => ("Damping ζ", format!("{}  {part}", tidy_digits(v.value, 3))),
        n => (n, format!("{}  {part}", tidy_digits(v.value, 4))),
    }
}

// ---- Design ----

fn design(ui: &mut Ui, s: &mut State) {
    section(ui, "Tune it for me");
    choice(
        ui,
        &mut s.set.wish.form,
        &[
            (Form::P, "P", "Proportional only. Simple, but usually leaves an error."),
            (Form::Pi, "PI", "The most used controller in industry. Leaves no error."),
            (Form::Pd, "PD", "Fast and calm for machines that integrate by themselves, like positions."),
            (Form::Pid, "PID", "All three parts: fast, calm and without a remaining error."),
        ],
    );
    ui.add_space(3.0);
    choice(
        ui,
        &mut s.set.wish.goal,
        &[
            (Goal::Follow, "Follow", "Reaches a new reference quickly and without swinging."),
            (Goal::Hold, "Hold", "Stands firm against loads and pushes."),
        ],
    );
    Row::new("Character", 1.2..=2.0).unit("Ms").help("Left is calm and forgiving, right is sharp and fast. It is the largest allowed peak Ms of the sensitivity.").show(ui, &mut s.set.wish.ms);
    ui.add_space(3.0);
    let busy = s.tuning.busy();
    if main_button(ui, if busy { "Searching…" } else { "Tune" }, !busy).clicked() {
        s.tune(ui.ctx());
    }

    section(ui, "PID");
    pid(ui, s);

    section(ui, "Whole loop");
    Row::new("Gain", -1e9..=1e9).follow(1.0).help("Multiplies the whole controller. Pulling the Bode line up or down does the same.").show(ui, &mut s.project.controller.gain);
    blocks(ui, s);

    section(ui, "Reference");
    let c = &mut s.project.controller;
    let time = s.a.key.scenario.duration;
    Row::new("Smoothing", 0.0..=1e4).follow(time * 0.05 * 1e3).unit("ms").scale(1e3).help("Rounds off jumps of the reference, so the actuator is not asked for the impossible. Changes nothing about stability.").show(ui, &mut c.reference_filter);
    let ff = feedforward_of(&s.a.plant);
    let f = &mut c.feedforward;
    let typical = ff.unwrap_or([1.0; 3]).map(|x| if x.abs() > 1e-12 { x.abs() } else { 1.0 });
    Row::new("Feedforward", -1e9..=1e9).follow(typical[0]).help("Gives the actuator a share of the reference at once, without waiting for an error.").show(ui, &mut f.reference);
    Row::new("… of its speed", -1e9..=1e9).follow(typical[1]).help("A share of the speed of the reference. Removes the lag on ramps.").show(ui, &mut f.velocity);
    Row::new("… of its accel.", -1e9..=1e9).follow(typical[2]).help("A share of the acceleration of the reference. For quick moves.").show(ui, &mut f.acceleration);
    ui.horizontal(|ui| {
        let r = ui.add_enabled(ff.is_some(), egui::Button::new("From the machine"));
        explain(&r, "Calculates all three from the model: the input that would make the machine follow exactly.");
        if r.clicked()
            && let Some([a, b, d]) = ff
        {
            let f = &mut s.project.controller.feedforward;
            // One over the gain of the loop's prefactor is not needed: feedforward goes straight to the actuator.
            (f.reference, f.velocity, f.acceleration) = (kit_neat(a), kit_neat(b), kit_neat(d));
        }
        let f = &mut s.project.controller.feedforward;
        if (f.reference != 0.0 || f.velocity != 0.0 || f.acceleration != 0.0) && quiet(ui, "Off", "No feedforward.").clicked() {
            *f = Default::default();
        }
    });

    state_space(ui, s);

    ui.add_space(10.0);
    if ui.add_sized([ui.available_width(), 26.0], egui::Button::new("Keep this design")).on_hover_text("Ctrl+D").clicked() {
        let n = s.keep(None);
        s.set.tab = Tab::Kept;
        s.set.bottom = true;
        s.tell(ui.ctx(), format!("Kept as “{n}”"));
    }
}

fn kit_neat(x: f64) -> f64 {
    crate::charts::neat(x)
}

fn pid(ui: &mut Ui, s: &mut State) {
    let time = s.a.key.scenario.duration;
    let k = {
        let dc = s.a.plant.at(3.0 / time).norm();
        if dc > 0.0 && dc.is_finite() { 1.0 / dc } else { 1.0 }
    };
    let c = &mut s.project.controller;
    ui.horizontal(|ui| {
        switch(ui, &mut c.pid_on, "On", "Switches the PID part off, for controllers that only consist of blocks.");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (v, n, h) in [(true, "Kp Ti Td", "Standard form: gain and two times. Used by most PLCs."), (false, "Kp Ki Kd", "Parallel form: three separate gains. Used by most code.")] {
                let r = ui.selectable_label(s.set.standard_form == v, RichText::new(n).font(mono(10.5)));
                explain(&r, h);
                if r.clicked() {
                    s.set.standard_form = v;
                }
            }
        });
    });
    ui.add_enabled_ui(c.pid_on, |ui| {
        let p = &mut c.pid;
        let old = *p;
        Row::new("Kp", -1e12..=1e12).follow(k).help("Proportional: pushes against the present error. More makes it faster, too much makes it swing.").show(ui, &mut p.kp);
        if s.set.standard_form {
            // The times stay the same when Kp changes, also on the way through zero.
            let id = ui.scope_id().with("times");
            if p.kp != old.kp {
                let times = if old.kp != 0.0 { Some((old.ki / old.kp, old.kd / old.kp)) } else { ui.data(|d| d.get_temp::<(f64, f64)>(id)) };
                if let Some((i, d)) = times {
                    ui.data_mut(|x| x.insert_temp(id, (i, d)));
                    (p.ki, p.kd) = (i * p.kp, d * p.kp);
                }
            }
            // Both are parts of Kp, so without it they mean nothing.
            ui.add_enabled_ui(p.kp != 0.0, |ui| {
            let mut ti = if p.ki != 0.0 { p.kp / p.ki } else { 0.0 };
            if Row::new("Ti", 0.0..=1e9).follow(time * 300.0).unit("ms").scale(1e3).help("Integral time: how quickly a remaining error is removed. Shorter is stronger. Zero switches it off.").show(ui, &mut ti) {
                p.ki = if ti > 0.0 { p.kp / ti } else { 0.0 };
            }
            let mut td = if p.kp != 0.0 { p.kd / p.kp } else { 0.0 };
            if Row::new("Td", 0.0..=1e9).follow(time * 30.0).unit("ms").scale(1e3).help("Derivative time: how far the controller looks ahead. Damps, but makes noise louder.").show(ui, &mut td) {
                p.kd = td * p.kp;
            }
            });
        } else {
            Row::new("Ki", -1e12..=1e12).follow(k / time * 4.0).help("Integral: adds up the error until it is gone. Removes what Kp leaves, too much makes it swing.").show(ui, &mut p.ki);
            Row::new("Kd", -1e12..=1e12).follow(k * time * 0.03).help("Derivative: looks ahead and brakes. Damps swinging, but makes noise louder.").show(ui, &mut p.kd);
        }
        Row::new("Filter", 0.0..=1e6).follow(time * 3.0).unit("ms").scale(1e3).help("Smooths the derivative. Longer means less noise on the actuator, too long costs stability.").show(ui, &mut p.tf);
        Row::new("Target weight", 0.0..=1.0).help("Reference weight b: the share of the reference that the proportional part sees. Less means less overshoot, without changing how loads are handled.").show(ui, &mut p.b);
    });
}

fn blocks(ui: &mut Ui, s: &mut State) {
    let hz = s.set.hertz;
    let (scale, unit) = if hz { (1.0 / std::f64::consts::TAU, "Hz") } else { (1.0, "rad/s") };
    let cross = s.a.now.margins.crossover().unwrap_or(s.a.w[s.a.w.len() / 2]);
    let mut gone = None;
    let mut up = None;
    let count = s.project.controller.blocks.len();
    for (i, b) in s.project.controller.blocks.iter_mut().enumerate() {
        ui.push_id(("block", i), |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                switch(ui, &mut b.on, b.kind.name(), "Switches this block on or off to see what it does.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon(ui, Icon::Close, "Remove", "Removes this block.").clicked() {
                        gone = Some(i);
                    }
                    if i > 0 && count > 1 && icon(ui, Icon::Up, "Move up", "The order makes no difference to the result.").clicked() {
                        up = Some(i);
                    }
                });
            });
            ui.add_enabled_ui(b.on, |ui| {
                let at = |ui: &mut Ui, w: &mut f64, help: &str| {
                    Row::new("Frequency", 1e-9..=1e12).follow(cross * scale).unit(unit).scale(scale).help(help).show(ui, w);
                };
                match &mut b.kind {
                    Kind::Lead { w, deg } => {
                        at(ui, w, "Where the phase is lifted. Best at the crossover.");
                        Row::new("Phase", 1.0..=75.0).unit("°").help("How much phase it adds.").show(ui, deg);
                    }
                    Kind::Lag { w, ratio } => {
                        at(ui, w, "Below this frequency the gain rises.");
                        Row::new("Ratio", 1.0..=100.0).log().unit("×").help("How much more gain there is at rest.").show(ui, ratio);
                    }
                    Kind::Notch { w, depth_db, width } => {
                        at(ui, w, "Frequency that is cut out. Put it on the resonance.");
                        Row::new("Depth", 1.0..=80.0).unit("dB").help("How much is cut out in the middle.").show(ui, depth_db);
                        Row::new("Width", 0.02..=4.0).log().help("Wide notches forgive when the resonance moves, but cost phase.").show(ui, width);
                    }
                    Kind::Lowpass { w, order } => {
                        at(ui, w, "Above this frequency everything gets weaker.");
                        let mut second = *order >= 2;
                        ui.horizontal(|ui| {
                            for (v, n) in [(false, "first order"), (true, "second order")] {
                                if ui.selectable_label(second == v, RichText::new(n).font(text(12.0))).clicked() {
                                    second = v;
                                }
                            }
                        });
                        *order = if second { 2 } else { 1 };
                    }
                    Kind::Custom { num, den, label } => {
                        note(ui, &format!("{label}: {}", kit::short(&format!("({}) / ({})", poly_text(num, "s"), poly_text(den, "s")), 120)));
                    }
                }
            });
        });
    }
    if let Some(i) = up {
        s.project.controller.blocks.swap(i, i - 1);
    }
    if let Some(i) = gone {
        s.project.controller.blocks.remove(i);
    }
    ui.add_space(4.0);
    let (r, _) = egui::containers::menu::MenuButton::from_button(egui::Button::new("Add a block").min_size(vec2(ui.available_width(), 24.0))).ui(ui, |ui| {
        let ring = s.a.plant.poles().into_iter().filter(|p| p.im > 0.0 && -p.re < 0.3 * p.norm()).map(|p| p.norm()).next();
        let list = [
            (Kind::Lead { w: neat(cross), deg: 30.0 }, "Lead", "Lifts the phase around one frequency: more damping."),
            (Kind::Lag { w: neat(cross / 10.0), ratio: 5.0 }, "Lag", "More gain at low frequencies: smaller remaining error."),
            (Kind::Notch { w: neat(ring.unwrap_or(cross * 5.0)), depth_db: 26.0, width: 0.6 }, "Notch", "Cuts out one frequency, for machines that ring."),
            (Kind::Lowpass { w: neat(cross * 10.0), order: 2 }, "Low-pass", "Weakens everything fast: noise and hidden resonances."),
        ];
        for (k, n, h) in list {
            let r = ui.button(n);
            explain(&r, h);
            if r.clicked() {
                s.project.controller.blocks.push(Block { on: true, kind: k });
                ui.close();
            }
        }
        ui.separator();
        ui.label(RichText::new("Any transfer function").font(text(11.0)).color(pal().ink3));
        ui.add(egui::TextEdit::singleline(&mut s.block_text).font(mono(11.5)).desired_width(180.0).hint_text("(s + 2)/(s + 20)"));
        let made = parse(&s.block_text);
        let ok = made.as_ref().is_ok_and(|g| g.delay == 0.0 && g.relative_degree() >= 0);
        if ui.add_enabled(ok, egui::Button::new("Add it")).clicked()
            && let Ok(g) = made
        {
            s.project.controller.blocks.push(Block { on: true, kind: Kind::Custom { num: g.num, den: g.den, label: "Filter".into() } });
            s.block_text.clear();
            ui.close();
        }
    });
    explain(&r, "Filters that shape the loop: lead, lag, notch, low-pass, or any formula.");
}

use crate::charts::neat;

fn state_space(ui: &mut Ui, s: &mut State) {
    section(ui, "State feedback");
    let id = ui.scope_id().with(("lqg", s.project.source.kind().map(|m| m.id)));
    let usual = usual_speeds(s);
    let chosen: Option<Lqg> = ui.data(|d| d.get_temp(id));
    let mut want = chosen.unwrap_or(usual);
    note(ui, "Calculates an optimal controller for all states of the machine (LQG) and puts it in place of the PID.");
    let k = if s.set.hertz { (1.0 / std::f64::consts::TAU, "Hz") } else { (1.0, "rad/s") };
    let row = |name, typical: f64| Row::new(name, 0.0..=1e9).follow(typical * k.0).scale(k.0).unit(k.1);
    row("Machine", usual.control).help("How fast the machine should move. Faster needs a stronger actuator.").show(ui, &mut want.control);
    row("Estimate", usual.estimate).help("How fast the estimate follows the sensor. Faster for clean sensors, slower for noisy ones. Usually some times faster than the machine.").show(ui, &mut want.estimate);
    row("Integral", usual.integral).help("How fast a remaining error disappears. Zero switches it off.").show(ui, &mut want.integral);
    let r = ui.add_sized([ui.available_width(), 25.0], egui::Button::new("Calculate"));
    explain(&r, "Replaces the controller by an optimal one. Ctrl+Z brings the old one back.");
    if r.clicked() {
        match lqg(&s.a.plant, &want) {
            Ok(x) => {
                let c = &mut s.project.controller;
                c.pid_on = false;
                c.gain = 1.0;
                c.blocks = vec![Block { on: true, kind: x.block }];
                s.tell(ui.ctx(), "State feedback with an observer is in place");
            }
            Err(e) => s.tell(ui.ctx(), e),
        }
    }
    if want != usual || r.clicked() {
        ui.data_mut(|d| d.insert_temp(id, want));
    }
}

/// Three speeds that suit the machine: about as fast as the present design, if that works.
fn usual_speeds(s: &State) -> Lqg {
    let m = &s.a.now.margins;
    let w = m.crossover().filter(|_| m.stable).unwrap_or(10.0 / s.a.key.scenario.duration);
    Lqg { control: neat(w), estimate: neat(4.0 * w), integral: neat(w / 5.0) }
}

// ---- Reality ----

/// Sample time, computing time as a part of it, name, explanation.
const CHIPS: [(&str, f64, f64, &str); 6] = [
    ("Arduino Uno", 0.002, 0.35, "8 bit, 16 MHz, floats in software. One controller at 500 Hz is comfortable."),
    ("ESP32", 0.001, 0.05, "240 MHz with floats in hardware. 1 kHz without effort."),
    ("Teensy", 0.000_1, 0.1, "Made for motor control. 10 kHz is common."),
    ("Raspberry Pi", 0.005, 0.2, "Linux: fast on average, but not always on time."),
    ("PLC", 0.01, 0.5, "Runs in a fixed cycle, often 10 ms."),
    ("Ideal", 0.0, 0.0, "So fast that sampling plays no role."),
];

fn reality(ui: &mut Ui, s: &mut State) {
    let sig = s.project.source.signals();
    let (iu, ou) = (sig.input_unit.as_str(), sig.output_unit.as_str());
    let time = s.project.scenario.duration;
    let step = s.project.scenario.size.abs().max(1e-9);

    section(ui, "Chip");
    let (r, _) = egui::containers::menu::MenuButton::from_button(egui::Button::new("Typical chips").min_size(vec2(ui.available_width(), 24.0)).right_text(RichText::new("▼").size(8.0).color(pal().ink3))).ui(ui, |ui| {
        for (name, ts, part, about) in CHIPS {
            let r = ui.button(name);
            explain(&r, about);
            if r.clicked() {
                let q = &mut s.project.reality;
                q.sample = if ts > 0.0 { ts } else { time / 5000.0 };
                q.compute = part;
                q.jitter = if name == "Raspberry Pi" { 0.3 } else { 0.0 };
                ui.close();
            }
        }
    });
    explain(&r, "Sets sample time and computing time to usual values.");
    let q = &mut s.project.reality;
    if Row::new("Sample time", 0.001..=1e6).follow(q.sample * 1e3).unit("ms").scale(1e3).help("The controller runs once in this time. Longer means more delay and less stability.").show(ui, &mut q.sample) {
        q.sample = q.sample.min(time / 5.0).max(time / 200_000.0);
    }
    Row::new("Computing time", 0.0..=100.0).unit("%").scale(100.0).help("Time from measuring to moving, as a part of the sample time.").show(ui, &mut q.compute);
    Row::new("Jitter", 0.0..=90.0).unit("%").scale(100.0).help("How irregularly the controller runs. Typical for Linux and for busy loops.").show(ui, &mut q.jitter);

    section(ui, "Actuator");
    switch(ui, &mut q.limits_on, "It has limits", "Every motor, valve and heater has them. Without this the simulation lets it do anything.");
    ui.add_enabled_ui(q.limits_on, |ui| {
        let far = (q.u_max.abs().max(q.u_min.abs()) * 4.0).max(1e-6);
        let (low, high) = (q.u_min, q.u_max);
        // The limit that was not touched gives way, so that there is always something in between.
        if Row::new("Lowest", -far..=far).wide().unit(iu).help("The least the actuator can give.").show(ui, &mut q.u_min) && q.u_min >= high {
            q.u_max = q.u_min + far * 1e-3;
        }
        if Row::new("Highest", -far..=far).wide().unit(iu).help("The most the actuator can give.").show(ui, &mut q.u_max) && low >= q.u_max {
            q.u_min = q.u_max - far * 1e-3;
        }
        let most = q.u_max.abs().max(q.u_min.abs());
        Row::new("Slew rate", 0.0..=1e12).follow(most / time * 20.0).unit(&format!("{iu}/s")).help("Fastest change of the actuator. Zero means as fast as you like.").show(ui, &mut q.slew);
        Row::new("Dead zone", 0.0..=most.max(1e-9)).unit(iu).help("Below this nothing moves, like a motor that sticks.").show(ui, &mut q.dead_zone);
        ui.add_space(2.0);
        note(ui, "At the limit the integral should");
        choice(
            ui,
            &mut q.anti_windup,
            &[
                (AntiWindup::Hold, "Wait", "The integral stops while the actuator is at its limit. Simple and good."),
                (AntiWindup::BackCalculation, "Drain", "The integral is pulled back in proportion to what the actuator could not give."),
                (AntiWindup::Off, "Pile up", "Nothing protects the integral: it piles up and overshoots afterwards. Try it to see why protection matters."),
            ],
        );
    });

    section(ui, "Sensor");
    Row::new("Resolution", 0.0..=1e12).follow(step * 0.002).unit(ou).help("Smallest step the sensor can see. An encoder with 2400 counts has 0.0026 rad.").show(ui, &mut q.resolution);
    Row::new("Noise", 0.0..=1e12).follow(step * 0.002).unit(ou).help("Random error of every measurement (standard deviation).").show(ui, &mut q.noise);

    section(ui, "Mechanics");
    Row::new("Backlash", 0.0..=1e12).follow(step * 0.01).unit(ou).help("Play between gears: the output only moves after the play is used up.").show(ui, &mut q.backlash);
    let real = s.project.source.library().is_some_and(|(m, _)| m.ode().is_some());
    ui.add_enabled_ui(real, |ui| {
        switch(ui, &mut q.nonlinear, "Use the real equations", if real { "Simulates the true, curved physics of this machine instead of the straight-line model." } else { "This machine is linear anyway." });
    });

    section(ui, "Test");
    let c = &mut s.project.scenario;
    ui.horizontal(|ui| {
        ui.add_sized([60.0, 20.0], egui::Label::new(RichText::new("Reference").font(text(12.0)).color(pal().ink2)));
        egui::ComboBox::from_id_salt("shape").selected_text(c.shape.name()).width(ui.available_width() - 8.0).show_ui(ui, |ui| {
            for x in Shape::ALL {
                ui.selectable_value(&mut c.shape, x, x.name());
            }
        });
    });
    if c.shape != Shape::Hold {
        Row::new("Size", -1e12..=1e12).follow(step).unit(ou).help("How far the reference goes.").show(ui, &mut c.size);
    }
    Row::new("Length", 1e-6..=1e6).follow(time).unit("s").help("How long the test takes.").show(ui, &mut c.duration);
    if !matches!(c.shape, Shape::Step | Shape::Hold | Shape::Ramp) {
        let mut part = c.period * 100.0;
        if Row::new("Period", 2.0..=100.0).unit("%").help("Length of one period or one move, as a part of the test.").show(ui, &mut part) {
            c.period = part / 100.0;
        }
    }
    let most = q.u_max.abs().max(q.u_min.abs()).max(1e-9);
    Row::new("Load", -most * 2.0..=most * 2.0).wide().unit(iu).help("A push against the machine that comes during the test, in units of the actuator.").show(ui, &mut c.load);

    section(ui, "Many machines");
    switch(ui, &mut s.set.crowd, "Show them in the chart", "Repeats the test with machines that are all a little different, as in a series or after years of wear.");
    Row::new("Differ by", 1.0..=60.0).unit("%").help("Every number of the machine changes at random by up to this much.").show(ui, &mut s.set.percent);
    if let Some(c) = s.crowd.as_ref().filter(|_| s.set.crowd) {
        note(ui, &format!("{} of {} stay stable.", c.stable, c.runs));
    }
    ui.add_space(6.0);
    if quiet(ui, "Everything ideal again", "No limits, no noise, no play and a very fast chip.").clicked() {
        let q = &mut s.project.reality;
        (q.jitter, q.slew, q.dead_zone, q.resolution, q.noise, q.backlash) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        q.limits_on = false;
        q.compute = 0.0;
        q.nonlinear = false;
        q.sample = time / 5000.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polecat_core::ident::Value;

    #[test]
    fn state_feedback_starts_with_something_useful() {
        let ctx = egui::Context::default();
        let mut bad = vec![];
        for m in MACHINES {
            let mut s = State::new(polecat_core::project::Project::for_machine(m.id), Default::default());
            s.tune(&ctx);
            while s.tuning.busy() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                s.refresh(&ctx);
            }
            s.refresh(&ctx);
            let want = usual_speeds(&s);
            match lqg(&s.a.plant, &want) {
                Ok(x) => {
                    let c = &mut s.project.controller;
                    (c.pid_on, c.gain, c.blocks) = (false, 1.0, vec![Block { on: true, kind: x.block }]);
                    s.refresh(&ctx);
                    let k = &s.a.chip_margins;
                    if !k.stable || k.ms > 4.0 {
                        bad.push(format!("{}: stable {} Ms {:.2} with {want:?}", m.id, k.stable, k.ms));
                    }
                }
                Err(e) => bad.push(format!("{}: {e}", m.id)),
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn a_machine_without_damping_swings_forever() {
        let mut s = State::new(Default::default(), Default::default());
        s.use_source(Source::Formula { text: "4/(s^2 + 4)".into() }, "x");
        s.refresh(&egui::Context::default());
        assert!(nature(&s).starts_with("Swings forever at 2 rad/s"), "{}", nature(&s));
    }

    #[test]
    fn a_dead_time_is_shown_in_seconds() {
        let v = |name: &str, value, doubt| Value { name: name.into(), value, doubt };
        assert_eq!(fitted(&v("L", 6.983, 0.017)), ("Dead time L", "6.98 s  ± 17 ms".into()));
        assert_eq!(fitted(&v("L", 2e-11, 1.6e-4)).1, "none  ± 160 µs");
        assert_eq!(fitted(&v("K", 1.4, 0.00012)), ("Gain K", "1.4  ± 0.012 %".into()));
    }
}
