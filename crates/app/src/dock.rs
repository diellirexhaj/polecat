//! The panel at the bottom: tables, history and log.

use crate::board::agreement;
use crate::kit::{self, Icon, Mark, explain, icon, legend, note, quiet};
use crate::state::{Chart, State, Tab};
use crate::theme::{MOST_KEPT, Role, medium, mono, pal, text};
use crate::work::Outcome;
use egui::{Align, Align2, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use polecat_core::advice::duration;
use polecat_core::sim::StepInfo;
use polecat_core::tf::tidy_digits;
use polecat_core::tune::Form;

pub struct Col {
    pub name: &'static str,
    pub wide: f32,
    pub help: &'static str,
}

const fn col(name: &'static str, wide: f32, help: &'static str) -> Col {
    Col { name, wide, help }
}

pub struct Cell {
    pub text: String,
    /// Line in front of the text, to find it in the charts.
    pub color: Option<Color32>,
    pub mark: Option<Mark>,
}

impl Cell {
    fn new(t: impl Into<String>) -> Cell {
        Cell { text: t.into(), color: None, mark: None }
    }
}

#[derive(Default)]
pub struct Answer {
    pub clicked: Option<usize>,
    pub hovered: Option<usize>,
}

/// A table with a fixed head. The first column is text, all the others are numbers.
pub fn table(ui: &mut Ui, cols: &[Col], rows: &[Vec<Cell>], on: Option<usize>, help: &str) -> Answer {
    let p = pal();
    let mut out = Answer::default();
    // In a narrow window the last columns give way, so that the others stay readable.
    let mut cols = cols;
    while cols.len() > 3 && cols.iter().map(|c| c.wide * 74.0).sum::<f32>() > ui.available_width() {
        cols = &cols[..cols.len() - 1];
    }
    let total: f32 = cols.iter().map(|c| c.wide).sum();
    let width = ui.available_width() - 10.0;
    let xs: Vec<f32> = cols
        .iter()
        .scan(0.0, |x, c| {
            *x += c.wide / total * width;
            Some(*x)
        })
        .collect();
    let place = |r: Rect, i: usize| Rect::from_min_max(pos2(r.left() + if i == 0 { 0.0 } else { xs[i - 1] }, r.top()), pos2(r.left() + xs[i], r.bottom()));
    let (head, _) = ui.allocate_exact_size(vec2(width, 21.0), Sense::hover());
    for (i, c) in cols.iter().enumerate() {
        let r = place(head, i);
        let h = ui.interact(r, ui.scope_id().with(("head", c.name, i)), Sense::hover());
        explain(&h, if c.help.is_empty() { c.name } else { c.help });
        let (at, side) = if i == 0 { (r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER) } else { (r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER) };
        ui.painter_at(r).text(at, side, c.name, text(11.0), p.ink3);
    }
    ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, p.line));
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 21.0, rows.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for k in range {
            let (rect, r) = ui.allocate_exact_size(vec2(width, 21.0), Sense::click());
            let name = rows[k].first().map_or("", |c| c.text.as_str());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on == Some(k), name));
            if on == Some(k) {
                ui.painter().rect_filled(rect, CornerRadius::ZERO, p.hover);
            } else if r.hovered() || r.has_focus() {
                ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bar);
            }
            if r.hovered() {
                out.hovered = Some(k);
            }
            if r.clicked() {
                out.clicked = Some(k);
            }
            explain(&r, help);
            for (i, c) in rows[k].iter().enumerate().take(cols.len()) {
                let q = place(rect, i);
                let paint = ui.painter_at(q);
                if i == 0 {
                    let mut x = q.left() + 10.0;
                    if let Some(c) = c.color {
                        paint.hline(x..=x + 12.0, q.center().y, Stroke::new(2.5, c));
                        x += 18.0;
                    }
                    if let Some(m) = c.mark {
                        kit::draw_mark(&paint, pos2(x + 4.0, q.center().y), m);
                        x += 15.0;
                    }
                    paint.text(pos2(x, q.center().y), Align2::LEFT_CENTER, &c.text, text(12.0), p.ink);
                } else {
                    let g = paint.layout_no_wrap(c.text.clone(), mono(11.0), p.ink);
                    let at = pos2(q.right() - 10.0 - g.size().x, q.center().y - g.size().y / 2.0);
                    if let Some(m) = c.mark {
                        kit::draw_mark(&paint, pos2(at.x - 9.0, q.center().y), m);
                    }
                    paint.galley(at, g, p.ink);
                }
            }
        }
    });
    out
}

pub fn show(ui: &mut Ui, s: &mut State) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bar);
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(4.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for t in Tab::ALL {
            let on = s.set.tab == t;
            let count = match t {
                Tab::Kept => s.project.kept.len(),
                Tab::Records => s.project.records.len(),
                _ => 0,
            };
            let name = if count > 0 { format!("{} {count}", t.name()) } else { t.name().to_string() };
            let g = ui.painter().layout_no_wrap(name.clone(), if on { medium(12.0) } else { text(12.0) }, if on { p.ink } else { p.ink2 });
            let (r, q) = ui.allocate_exact_size(vec2(g.size().x + 18.0, 25.0), Sense::click());
            q.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, &name));
            if on {
                ui.painter().rect_filled(r, CornerRadius::ZERO, p.panel);
                ui.painter().hline(r.x_range(), r.top() + 1.0, Stroke::new(2.0, p.ink));
            } else if q.hovered() || q.has_focus() {
                ui.painter().rect_filled(r, CornerRadius::ZERO, p.hover);
            }
            ui.painter().galley(r.center() - g.size() / 2.0, g, p.ink);
            explain(&q, t.help());
            if q.clicked() {
                s.set.tab = t;
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon(ui, Icon::Close, "Hide the tables", "Hides this panel. The button at the top right brings it back.").clicked() {
                s.set.bottom = false;
            }
            tools(ui, s);
        });
    });
    match s.set.tab {
        Tab::Rules => rules(ui, s),
        Tab::Kept => kept(ui, s),
        Tab::Numbers => numbers(ui, s),
        Tab::Records => records(ui, s),
        Tab::Crowd => crowd(ui, s),
        Tab::History => history(ui, s),
        Tab::Log => log(ui, s),
    }
}

/// Small controls that belong to the open table.
fn tools(ui: &mut Ui, s: &mut State) {
    ui.spacing_mut().item_spacing.x = 4.0;
    match s.set.tab {
        Tab::Rules => {
            for f in Form::ALL.into_iter().rev() {
                let r = ui.selectable_label(s.set.rule_form == f, RichText::new(f.name()).font(text(11.5)));
                explain(&r, "Form of the controllers in this table.");
                if r.clicked() {
                    s.set.rule_form = f;
                }
            }
        }
        Tab::Kept => {
            if quiet(ui, "Keep the present design", "Adds the present design to this list. Ctrl+D does the same.").clicked() {
                s.keep(None);
            }
        }
        Tab::Log => {
            if quiet(ui, "Clear", "Empties the log.").clicked() {
                s.log.clear();
            }
        }
        Tab::Numbers if quiet(ui, "Copy as table", "Puts the numbers on the clipboard, for a spreadsheet or a report.").clicked() => {
            let t = number_rows(s).iter().map(|r| r.join("\t")).collect::<Vec<_>>().join("\n");
            ui.ctx().copy_text(t);
            s.tell(ui.ctx(), "Copied");
        }
        _ => {}
    }
}

const DESIGN: [Col; 11] = [
    col("Name", 2.4, ""),
    col("Kp", 1.0, "Proportional gain."),
    col("Ki", 1.0, "Integral gain."),
    col("Kd", 1.0, "Derivative gain."),
    col("Phase margin", 1.2, "With the delay of the chip. How far the phase may still fall before the loop swings: 45° to 60° is a usual aim."),
    col("Gain margin", 1.2, "With the delay of the chip. How much more gain the loop takes: 6 dB is a usual minimum."),
    col("Ms", 0.8, "Highest peak of the sensitivity. 1.2 to 2 is good."),
    col("Overshoot", 1.0, "On the chip, with all limits, in percent of the step."),
    col("Settled after", 1.2, "On the chip, until the output stays within 2 %."),
    col("Load moves it", 1.2, "Largest deviation after the load came."),
    col("Actuator", 1.0, "Largest value the controller asks for."),
];

fn design_row(name: &str, c: &polecat_core::controller::Controller, o: &Outcome, unit: &(String, String)) -> Vec<Cell> {
    let gain = |x: f64| if c.pid_on { if x == 0.0 { "–".into() } else { kit::show_number(x) } } else { "–".to_string() };
    let m = &o.chip;
    let wrong = o.real.as_ref().is_some_and(|t| t.diverged) || !m.stable;
    // An unstable loop only looks calm until the test ends, so its numbers say nothing.
    let i: Option<StepInfo> = o.real_info.filter(|_| !wrong);
    let mut first = Cell::new(name);
    first.mark = wrong.then_some(Mark::Bad);
    let val = |x: Option<f64>, f: &dyn Fn(f64) -> String| Cell::new(x.map_or("–".into(), f));
    vec![
        first,
        Cell::new(gain(c.gain * c.pid.kp)),
        Cell::new(gain(c.gain * c.pid.ki)),
        Cell::new(gain(c.gain * c.pid.kd)),
        if m.stable { val(m.phase.map(|p| p.deg), &|x| format!("{}°", tidy_digits(x, 3))) } else { Cell::new("unstable") },
        val(m.gain_up.filter(|_| m.stable).map(|g| g.db), &|x| format!("{} dB", tidy_digits(x, 3))),
        val(m.stable.then_some(m.ms), &|x| tidy_digits(x, 3)),
        val(i.map(|i| i.overshoot), &|x| format!("{} %", small(x))),
        val(i.and_then(|i| i.settling), &duration),
        val(i.and_then(|i| i.load_peak), &|x| format!("{} {}", tidy_digits(x, 3), unit.1)),
        val(i.map(|i| i.u_peak), &|x| format!("{} {}", tidy_digits(x, 3), unit.0)),
    ]
}

/// A percentage. Rounding errors of the calculation are not worth reading.
pub fn small(x: f64) -> String {
    if x.abs() < 0.005 { "0".into() } else { tidy_digits(x, 2) }
}

fn units(s: &State) -> (String, String) {
    let u = s.project.source.signals();
    (u.input_unit, u.output_unit)
}

fn rules(ui: &mut Ui, s: &mut State) {
    if s.rules.is_empty() {
        ui.add_space(8.0);
        let t = if s.rules_busy() { "Trying the rules…" } else { "None of the classic rules fits this machine. They were made for machines that settle or integrate once. Use “Tune” on the left." };
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            note(ui, t);
        });
        return;
    }
    let unit = units(s);
    let mut rows = vec![];
    let mut first = design_row("Your design", &s.project.controller, &s.a.now, &unit);
    first[0].color = Some(Role::Ideal.color());
    rows.push(first);
    rows.extend(s.rules.iter().map(|r| design_row(&r.name, &r.controller, &r.outcome, &unit)));
    let a = table(ui, &DESIGN, &rows, Some(0), "Click to use it. While the pointer rests here, the charts show it in white.");
    if let Some(k) = a.hovered.filter(|k| *k > 0) {
        s.ghost_next = Some(s.rules[k - 1].outcome.clone());
        let about = s.rules[k - 1].about.clone();
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("explain"), format!("{about} Click to use it.")));
        ui.ctx().request_repaint();
    }
    if let Some(k) = a.clicked.filter(|k| *k > 0) {
        let r = s.rules[k - 1].clone();
        let old = std::mem::replace(&mut s.project.controller, r.controller);
        let gone = !old.blocks.is_empty() || old.gain != 1.0;
        s.tell(ui.ctx(), format!("{} is in place{}", r.name, if gone { ", without your blocks and loop gain. Ctrl+Z brings them back" } else { "" }));
    }
}

fn kept(ui: &mut Ui, s: &mut State) {
    if s.project.kept.is_empty() {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            note(ui, "Keep a design with Ctrl+D. Up to four can be shown in the charts at the same time.");
        });
        return;
    }
    let unit = units(s);
    let mut gone = None;
    let mut take = None;
    let shown_now = s.project.kept.iter().filter(|k| k.shown).count();
    let mut slot = 0;
    let mut rows = vec![];
    let mut first = design_row("Your design", &s.project.controller, &s.a.now, &unit);
    first[0].color = Some(Role::Ideal.color());
    rows.push(first);
    for k in s.project.kept.clone() {
        let mut r = match s.kept.get(slot).filter(|_| k.shown) {
            Some(x) => design_row(&k.name, &k.controller, &x.1, &unit),
            None => design_row(&k.name, &k.controller, s.hidden_outcome(&k.controller), &unit),
        };
        if k.shown && slot < MOST_KEPT {
            r[0].color = Some(Role::Kept(slot).color());
            slot += 1;
        }
        rows.push(r);
    }
    let full = ui.available_rect_before_wrap();
    let side = 200.0;
    let left = Rect::from_min_max(full.min, pos2(full.right() - side, full.bottom()));
    let a = ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| table(ui, &DESIGN, &rows, Some(0), "Click to work on this design again.")).inner;
    if let Some(k) = a.clicked.filter(|k| *k > 0) {
        take = Some(k - 1);
    }
    let right = Rect::from_min_max(pos2(full.right() - side + 8.0, full.top() + 22.0), full.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
        egui::ScrollArea::vertical().id_salt("kept tools").show(ui, |ui| {
            for (i, k) in s.project.kept.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    let r = ui.add_enabled(k.shown || shown_now < MOST_KEPT, egui::Checkbox::without_text(&mut k.shown));
                    explain(&r, "Shows this design in the charts. At most four at once, so the colours stay easy to tell apart.");
                    ui.add_sized([120.0, 18.0], egui::TextEdit::singleline(&mut k.name).font(text(12.0)));
                    if icon(ui, Icon::Close, "Remove", "Removes this design from the list.").clicked() {
                        gone = Some(i);
                    }
                });
            }
        });
    });
    if let Some(i) = take {
        s.project.controller = s.project.kept[i].controller.clone();
    }
    if let Some(i) = gone {
        s.project.kept.remove(i);
    }
}

fn number_rows(s: &State) -> Vec<Vec<String>> {
    let (iu, ou) = units(s);
    let (a, b) = (&s.a.now.margins, &s.a.chip_margins);
    let i = s.a.now.ideal_info.as_ref().filter(|_| a.stable);
    let j = s.a.now.real_info.as_ref().filter(|_| b.stable && s.a.now.real.as_ref().is_some_and(|t| !t.diverged));
    let d = |x: Option<f64>, f: &dyn Fn(f64) -> String| x.map_or("–".to_string(), f);
    let dg = |x: f64| format!("{}°", tidy_digits(x, 4));
    let dbs = |x: f64| format!("{} dB", tidy_digits(x, 4));
    let hz = s.set.hertz;
    let fr = |x: f64| crate::charts::freq_text(x, hz);
    let pc = |x: f64| format!("{} %", small(x));
    let out = |x: f64| format!("{} {ou}", tidy_digits(x, 4));
    let act = |x: f64| format!("{} {iu}", tidy_digits(x, 4));
    let plain = |x: f64| tidy_digits(x, 4);
    // Margins and peaks only mean something while the loop is stable.
    let (pa, pb) = (a.phase.filter(|_| a.stable), b.phase.filter(|_| b.stable));
    let (ua, ub) = (a.gain_up.filter(|_| a.stable), b.gain_up.filter(|_| b.stable));
    let (da, db) = (a.gain_down.filter(|_| a.stable), b.gain_down.filter(|_| b.stable));
    let peak = |m: &polecat_core::freq::Margins, x: f64| d(m.stable.then_some(x), &plain);
    let yes = |x: bool| if x { "yes" } else { "no" }.to_string();
    vec![
        vec!["".into(), "calculated".into(), "on the chip".into()],
        vec!["Stable".into(), yes(a.stable), yes(b.stable)],
        vec!["Phase margin".into(), d(pa.map(|p| p.deg), &dg), d(pb.map(|p| p.deg), &dg)],
        vec!["Gain margin".into(), d(ua.map(|p| p.db), &dbs), d(ub.map(|p| p.db), &dbs)],
        vec!["Gain may fall by".into(), d(da.map(|p| p.db), &dbs), d(db.map(|p| p.db), &dbs)],
        vec!["Extra delay allowed".into(), d(a.delay.filter(|_| a.stable), &duration), d(b.delay.filter(|_| b.stable), &duration)],
        vec!["Crossover".into(), d(a.crossover(), &fr), d(b.crossover(), &fr)],
        vec!["Bandwidth".into(), d(a.bandwidth.filter(|_| a.stable), &fr), d(b.bandwidth.filter(|_| b.stable), &fr)],
        vec!["Peak of S (Ms)".into(), peak(a, a.ms), peak(b, b.ms)],
        vec!["Peak of T (Mt)".into(), peak(a, a.mt), peak(b, b.mt)],
        vec!["Rise time".into(), d(i.and_then(|i| i.rise), &duration), d(j.and_then(|i| i.rise), &duration)],
        vec!["Settling time (2 %)".into(), d(i.and_then(|i| i.settling), &duration), d(j.and_then(|i| i.settling), &duration)],
        vec!["Overshoot".into(), d(i.map(|i| i.overshoot), &pc), d(j.map(|i| i.overshoot), &pc)],
        vec!["Remaining error".into(), d(i.map(|i| i.error), &pc), d(j.map(|i| i.error), &pc)],
        vec!["Sum of |error|".into(), d(i.map(|i| i.iae), &plain), d(j.map(|i| i.iae), &plain)],
        vec!["Load moves it by".into(), d(i.and_then(|i| i.load_peak), &out), d(j.and_then(|i| i.load_peak), &out)],
        vec!["Back after".into(), d(i.and_then(|i| i.load_recovery), &duration), d(j.and_then(|i| i.load_recovery), &duration)],
        vec!["Largest actuator value".into(), d(i.map(|i| i.u_peak), &act), d(j.map(|i| i.u_peak), &act)],
        vec!["Actuator, RMS".into(), d(i.map(|i| i.u_rms), &act), d(j.map(|i| i.u_rms), &act)],
    ]
}

pub fn numbers_for_report(s: &State) -> Vec<Vec<String>> {
    number_rows(s)
}

fn numbers(ui: &mut Ui, s: &mut State) {
    let rows = number_rows(s);
    let half = (rows.len() - 1).div_ceil(2);
    let cols = [col("", 1.5, ""), col("calculated", 1.0, "The design without any limits."), col("on the chip", 1.0, "With sampling, limits and everything from the step Reality.")];
    let part = |v: &[Vec<String>]| -> Vec<Vec<Cell>> { v.iter().map(|r| r.iter().map(Cell::new).collect()).collect() };
    let (a, b) = (part(&rows[1..=half]), part(&rows[half + 1..]));
    let full = ui.available_rect_before_wrap();
    let third = (full.width() / 3.0).min(430.0);
    for (i, t) in [a, b].iter().enumerate() {
        let r = Rect::from_min_size(pos2(full.left() + third * i as f32 + 12.0 * i as f32, full.top()), vec2(third, full.height()));
        ui.scope_builder(egui::UiBuilder::new().id_salt(("numbers", i)).max_rect(r), |ui| {
            table(ui, &cols, t, None, "");
        });
    }
    // Poles of the loop, next to it.
    let r = Rect::from_min_max(pos2(full.left() + third * 2.0 + 24.0, full.top()), full.max);
    if r.width() > 160.0 {
        let mut p: Vec<_> = s.a.closed.iter().filter(|q| q.im >= -1e-9 * q.norm()).copied().collect();
        p.sort_by(|a, b| b.re.total_cmp(&a.re));
        let rows: Vec<Vec<Cell>> = p
            .iter()
            .map(|q| {
                let w = q.norm();
                let mut c = Cell::new(crate::charts::complex(*q));
                c.mark = (q.re > 1e-9 * w).then_some(Mark::Bad);
                vec![c, Cell::new(if w > 0.0 { tidy_digits(-q.re / w, 3) } else { "–".into() }), Cell::new(crate::charts::freq_text(w, s.set.hertz))]
            })
            .collect();
        ui.scope_builder(egui::UiBuilder::new().id_salt("poles").max_rect(r), |ui| {
            table(ui, &[col("Poles of the loop", 1.6, "The slowest first. They decide how the loop moves."), col("ζ", 0.6, "Damping."), col("frequency", 1.1, "")], &rows, None, "");
        });
    }
}

fn crowd(ui: &mut Ui, s: &mut State) {
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.add_space(10.0);
        ui.vertical(|ui| {
            ui.set_width(330.0);
            note(ui, "Real machines differ: tolerances, load, temperature, wear. This tries your controller on many machines whose numbers are all a little wrong.");
            kit::Row::new("Differ by", 1.0..=60.0).unit("%").help("Every number of the machine changes at random by up to this much.").show(ui, &mut s.set.percent);
            let mut n = s.set.runs as f64;
            if kit::Row::new("Machines", 10.0..=200.0).help("How many machines to try.").show(ui, &mut n) {
                s.set.runs = n.round() as usize;
            }
            kit::switch(ui, &mut s.set.crowd, "Show them in the output chart", "Draws all the answers behind the others.");
        });
        ui.add_space(20.0);
        ui.vertical(|ui| {
            ui.set_width(330.0);
            let Some(c) = &s.crowd else {
                if s.crowd_busy() {
                    ui.spinner();
                }
                return;
            };
            let all = c.stable == c.runs;
            ui.horizontal(|ui| {
                kit::dot(ui, if all { Mark::Good } else { Mark::Bad });
                ui.label(RichText::new(format!("{} of {} machines stay stable", c.stable, c.runs)).font(medium(13.5)).color(pal().ink));
            });
            kit::fact(ui, "Worst peak Ms", &if c.worst_ms.is_finite() { tidy_digits(c.worst_ms, 3) } else { "unstable".into() }, "The most fragile of all the machines. Below 2 is good.");
            kit::fact(ui, "Smallest phase margin", &if c.worst_phase.is_finite() { format!("{}°", tidy_digits(c.worst_phase, 3)) } else { "–".into() }, "Above 30° even the worst one stays calm.");
            let size = s.project.scenario.size;
            let over: Vec<f64> = c.traces.iter().filter_map(|t| polecat_core::sim::step_info(t, &s.project.scenario)).map(|i| i.overshoot).collect();
            if size != 0.0 && !over.is_empty() {
                kit::fact(ui, "Largest overshoot", &format!("{} %", tidy_digits(over.iter().copied().fold(0.0, f64::max), 3)), "Of all the machines that could be judged.");
            }
            let slow: Vec<f64> = c.traces.iter().filter_map(|t| polecat_core::sim::step_info(t, &s.project.scenario)).filter_map(|i| i.settling).collect();
            if !slow.is_empty() {
                kit::fact(ui, "Settled after", &format!("{} … {}", duration(slow.iter().copied().fold(f64::INFINITY, f64::min)), duration(slow.iter().copied().fold(0.0, f64::max))), "The fastest and the slowest machine.");
            }
        });
    });
}

fn records(ui: &mut Ui, s: &mut State) {
    if s.project.records.is_empty() {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            note(ui, "Record the machine in the step Board, or drop a CSV file into the window.");
        });
        return;
    }
    const COLS: [Col; 7] = [
        col("Name", 2.0, ""),
        col("Samples", 0.8, ""),
        col("Every", 0.8, "Time between two samples."),
        col("Length", 0.8, ""),
        col("Kind", 1.0, "Closed loop recordings have a reference, the others only the input."),
        col("Best model", 1.6, "The recommended model of this recording."),
        col("Explains", 0.9, "How much of the measured movement the model explains."),
    ];
    let rows: Vec<Vec<Cell>> = s
        .project
        .records
        .iter()
        .map(|r| {
            let f = s.fits_of(r).and_then(|f| f.iter().find(|f| f.recommended).or(f.first()));
            vec![
                Cell { text: r.name.clone(), color: Some(Role::Measured.color()), mark: None },
                Cell::new(r.len().to_string()),
                Cell::new(duration(r.dt)),
                Cell::new(duration(r.duration())),
                Cell::new(if r.r.is_empty() { "open loop" } else { "closed loop" }),
                Cell::new(f.map_or("–".into(), |f| f.model.name().to_string())),
                Cell::new(f.map_or("–".into(), |f| format!("{} %", tidy_digits(f.percent, 3)))),
            ]
        })
        .collect();
    let on = s.project.records.iter().position(|r| Some(&r.name) == s.record.as_ref());
    // How well the last prediction was met.
    if let (Some(p), Some(b)) = (&s.board.prediction, &s.board.session)
        && let Some(x) = agreement(b.live(), p)
    {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            kit::dot(ui, if x > 80.0 { Mark::Good } else if x > 50.0 { Mark::Warning } else { Mark::Bad });
            ui.label(RichText::new(format!("The machine did what the simulation predicted to {} %.", tidy_digits(x.max(0.0), 3))).font(text(12.5)).color(pal().ink));
            legend(ui, Role::Measured.color(), "measured", None, "");
            legend(ui, Role::Real.color(), "predicted", None, "");
        });
    }
    let a = table(ui, &COLS, &rows, on, "Click to see it in the chart “Measurement”.");
    if let Some(k) = a.clicked {
        s.record = Some(s.project.records[k].name.clone());
        s.show_chart(Chart::Measurement);
    }
}

fn history(ui: &mut Ui, s: &mut State) {
    let mut back = 0;
    let mut forward = 0;
    let p = pal();
    egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let n = s.undo.len();
        let line = |ui: &mut Ui, t: &str, k: usize, now: bool, later: bool| -> bool {
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t));
            if now {
                ui.painter().rect_filled(rect, CornerRadius::ZERO, p.hover);
            } else if r.hovered() || r.has_focus() {
                ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bar);
            }
            ui.painter().text(pos2(rect.left() + 34.0, rect.center().y), Align2::RIGHT_CENTER, k.to_string(), mono(10.5), p.ink3);
            ui.painter().text(pos2(rect.left() + 46.0, rect.center().y), Align2::LEFT_CENTER, t, text(12.0), if later { p.ink3 } else { p.ink });
            explain(&r, "Click to go to this point. Nothing gets lost until you change something.");
            r.clicked()
        };
        if line(ui, "Start", 0, n == 0, false) && n > 0 {
            back = n;
        }
        for (i, e) in s.undo.iter().enumerate() {
            if line(ui, &e.what, i + 1, i + 1 == n, false) {
                back = n - i - 1;
            }
        }
        for (i, e) in s.redo.iter().rev().enumerate() {
            if line(ui, &e.what, n + i + 1, false, true) {
                forward = i + 1;
            }
        }
    });
    for _ in 0..back {
        s.go_back();
    }
    for _ in 0..forward {
        s.go_forward();
    }
}

fn log(ui: &mut Ui, s: &mut State) {
    let p = pal();
    if s.log.is_empty() {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            note(ui, "Nothing has happened yet.");
        });
        return;
    }
    egui::ScrollArea::both().auto_shrink(false).stick_to_bottom(true).show_rows(ui, 16.0, s.log.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for l in s.log.range(range) {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(&l.text).font(mono(11.0)).color(if l.good { p.ink2 } else { p.ink }));
            });
        }
    });
}
