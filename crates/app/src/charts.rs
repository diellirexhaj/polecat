//! The charts in the middle, and everything in them that can be pulled.

use crate::kit::{self, Icon, explain, icon, legend};
use crate::plot::{Plot, Spec, Steps, View, bounds, pad, sample_at};
use crate::state::{Arrange, Chart, State};
use crate::theme::{Role, fade, medium, mono, pal, text};
use crate::work::Outcome;
use egui::{Align, Align2, CornerRadius, Id, Layout, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use polecat_core::C64;
use polecat_core::advice::duration;
use polecat_core::controller::Kind;
use polecat_core::freq::{self, Point, db, from_db};
use polecat_core::sim::Shape as Course;
use polecat_core::tf::tidy_digits;
use std::f64::consts::TAU;

const GAP: f32 = 4.0;
const HEAD: f32 = 24.0;

fn line(role: Role) -> Stroke {
    Stroke::new(if role == Role::Plant { 1.3 } else { 2.0 }, role.color())
}

/// Rounds a pulled value to something a person would type.
pub fn neat(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let k = 10f64.powi(3 - x.abs().log10().floor() as i32);
    (x * k).round() / k
}

pub fn cells(ui: &mut Ui, s: &mut State) {
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, pal().back);
    let g = s.grid();
    let (arrange, big, [sx, sy]) = (g.arrange, g.big, g.split);
    if let Some(i) = big {
        cell(ui, s, i, rect);
        return;
    }
    let (w, h) = (rect.width() - GAP, rect.height() - GAP);
    let part = |x0: f32, x1: f32, y0: f32, y1: f32| {
        Rect::from_min_max(
            pos2(rect.left() + w * x0 + if x0 > 0.0 { GAP } else { 0.0 }, rect.top() + h * y0 + if y0 > 0.0 { GAP } else { 0.0 }),
            pos2(rect.left() + w * x1 + if x1 >= 1.0 { GAP } else { 0.0 }, rect.top() + h * y1 + if y1 >= 1.0 { GAP } else { 0.0 }),
        )
    };
    let rects: Vec<Rect> = match arrange {
        Arrange::One => vec![rect],
        Arrange::Two => vec![part(0.0, sx, 0.0, 1.0), part(sx, 1.0, 0.0, 1.0)],
        Arrange::Stack => vec![part(0.0, 1.0, 0.0, sy), part(0.0, 1.0, sy, 1.0)],
        Arrange::Three => vec![part(0.0, sx, 0.0, 1.0), part(sx, 1.0, 0.0, sy), part(sx, 1.0, sy, 1.0)],
        Arrange::Four => vec![part(0.0, sx, 0.0, sy), part(sx, 1.0, 0.0, sy), part(0.0, sx, sy, 1.0), part(sx, 1.0, sy, 1.0)],
        Arrange::Six => {
            // The slider moves the first column, the other two share the rest.
            let a = (sx * 2.0 / 3.0).min(0.6);
            let m = a + (1.0 - a) / 2.0;
            vec![
                part(0.0, a, 0.0, sy),
                part(a, m, 0.0, sy),
                part(m, 1.0, 0.0, sy),
                part(0.0, a, sy, 1.0),
                part(a, m, sy, 1.0),
                part(m, 1.0, sy, 1.0),
            ]
        }
    };
    for (i, r) in rects.iter().enumerate() {
        cell(ui, s, i, *r);
    }
    // The gaps between the charts can be moved.
    let has_x = matches!(arrange, Arrange::Two | Arrange::Three | Arrange::Four | Arrange::Six);
    let has_y = matches!(arrange, Arrange::Stack | Arrange::Three | Arrange::Four | Arrange::Six);
    if has_x {
        let x = rects[0].right() + GAP / 2.0;
        let r = ui.interact(Rect::from_center_size(pos2(x, rect.center().y), vec2(GAP + 4.0, rect.height())), ui.scope_id().with("split x"), Sense::click_and_drag());
        let r = r.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if r.dragged() {
            let v = &mut s.grid().split[0];
            *v = (*v + r.drag_delta().x / w).clamp(0.2, 0.8);
        }
        if r.double_clicked() {
            s.grid().split[0] = 0.5;
        }
    }
    if has_y {
        let (first, left) = if arrange == Arrange::Three { (rects[1], rects[1].left()) } else { (rects[0], rect.left()) };
        let area = Rect::from_min_max(pos2(left, first.bottom() - 2.0), pos2(rect.right(), first.bottom() + GAP + 2.0));
        let r = ui.interact(area, ui.scope_id().with("split y"), Sense::click_and_drag());
        let r = r.on_hover_cursor(egui::CursorIcon::ResizeVertical);
        if r.dragged() {
            let v = &mut s.grid().split[1];
            *v = (*v + r.drag_delta().y / h).clamp(0.2, 0.8);
        }
        if r.double_clicked() {
            s.grid().split[1] = 0.5;
        }
    }
}

fn cell(ui: &mut Ui, s: &mut State, i: usize, rect: Rect) {
    let p = pal();
    let chart = s.grid().charts[i];
    let mut view = s.grid().views[i];
    let head = Rect::from_min_size(rect.min, vec2(rect.width(), HEAD));
    let body = Rect::from_min_max(pos2(rect.left(), head.bottom()), rect.max);
    ui.painter().rect_filled(head, CornerRadius::ZERO, p.bar);
    let strip = ui.interact(head, ui.scope_id().with(("head", i)), Sense::click());
    if strip.double_clicked() {
        let g = s.grid();
        g.big = if g.big.is_some() { None } else { Some(i) };
    }
    let inner = head.shrink2(vec2(4.0, 0.0));
    ui.scope_builder(egui::UiBuilder::new().id_salt(("cell head", i)).max_rect(inner).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.set_clip_rect(head.intersect(ui.clip_rect()));
        ui.spacing_mut().item_spacing.x = 8.0;
        let right = pos2(head.right() - 48.0, head.top());
        let title = egui::RichText::new(chart.name()).font(medium(12.0)).color(p.ink);
        let button = egui::Button::new(title).frame_when_inactive(false);
        let (r, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
            for c in Chart::ALL {
                let r = ui.selectable_label(c == chart, c.name());
                explain(&r, c.help());
                if r.clicked() {
                    let g = s.grid();
                    g.charts[i] = c;
                    g.views[i] = View::default();
                    view = View::default();
                    ui.close();
                }
            }
        });
        explain(&r, chart.help());
        ui.scope(|ui| {
            ui.set_clip_rect(Rect::from_min_max(head.min, pos2(right.x, head.bottom())).intersect(ui.clip_rect()));
            names(ui, s, chart);
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            let big = s.grid().big.is_some();
            if icon(ui, if big { Icon::Shrink } else { Icon::Grow }, if big { "Smaller" } else { "Larger" }, "Shows this chart alone. A double click on the title does the same.").clicked() {
                s.grid().big = if big { None } else { Some(i) };
            }
            if view != View::default() && icon(ui, Icon::Reset, "Show everything", "Back to the full view. A double click in the chart does the same.").clicked() {
                view = View::default();
            }
            if chart == Chart::Code {
                crate::code::copy_button(ui, s);
            }
        });
    });
    let id = ui.scope_id().with(("chart", s.set.step as usize, i, chart));
    if body.height() > 30.0 && body.width() > 60.0 {
        draw(ui, s, chart, body, id, &mut view);
    }
    let g = s.grid();
    if g.charts[i] == chart {
        g.views[i] = view;
    }
}

/// Legend in the title strip.
fn names(ui: &mut Ui, s: &mut State, chart: Chart) {
    let both = matches!(chart, Chart::Output | Chart::Actuator | Chart::Phase | Chart::Nyquist | Chart::Magnitude | Chart::Nichols | Chart::Sensitivity);
    if both {
        legend(ui, Role::Ideal.color(), "calculated", Some(&mut s.set.show_ideal), "The design as calculated, without any limits. Click to hide or show it.");
        if chart != Chart::Magnitude {
            legend(ui, Role::Real.color(), "on the chip", Some(&mut s.set.show_real), "The same design with sampling, limits, noise and everything else from the step Reality. Click to hide or show it.");
        }
    }
    match chart {
        Chart::Magnitude => {
            legend(ui, Role::Plant.color(), "machine", Some(&mut s.set.show_plant), "The machine without a controller. Click to hide or show it.");
            if s.chosen_record().is_some() && s.set.show_plant {
                legend(ui, Role::Measured.color(), "measured", None, "Calculated directly from the recording, without any model.");
            }
        }
        Chart::Sensitivity => {
            legend(ui, Role::Second.color(), "T", None, "How well the loop follows the reference at each frequency.");
        }
        Chart::Measurement if s.record.is_some() => {
            legend(ui, Role::Measured.color(), "measured", None, "The recording.");
            if s.chosen_fits().is_some_and(|f| !f.is_empty()) {
                legend(ui, Role::Ideal.color(), "model", None, "The best model with the same input.");
            }
        }
        Chart::Live => {
            legend(ui, Role::Measured.color(), "board", None, "What the board measures.");
        }
        _ => {}
    }
    if matches!(chart, Chart::Output | Chart::Actuator | Chart::Magnitude | Chart::Phase | Chart::Nyquist | Chart::Nichols) {
        let shown: Vec<String> = s.project.kept.iter().filter(|k| k.shown).take(s.kept.len()).map(|k| k.name.clone()).collect();
        for (i, name) in shown.iter().enumerate() {
            legend(ui, Role::Kept(i).color(), name, None, "A design you kept.");
        }
    }
}

fn draw(ui: &mut Ui, s: &mut State, chart: Chart, rect: Rect, id: Id, view: &mut View) {
    match chart {
        Chart::Output => output(ui, s, rect, id, view),
        Chart::Actuator => actuator(ui, s, rect, id, view),
        Chart::Machine => crate::scene::show(ui, s, rect, id),
        Chart::Alone => alone(ui, s, rect, id, view),
        Chart::Locus => locus(ui, s, rect, id, view),
        Chart::Magnitude => magnitude(ui, s, rect, id, view),
        Chart::Phase => phase(ui, s, rect, id, view),
        Chart::Nyquist => nyquist(ui, s, rect, id, view),
        Chart::Nichols => nichols(ui, s, rect, id, view),
        Chart::Sensitivity => sensitivity(ui, s, rect, id, view),
        Chart::Measurement => measurement(ui, s, rect, id, view),
        Chart::Live => crate::board::live(ui, s, rect, id, view),
        Chart::Code => crate::code::chart(ui, s, rect, id),
    }
}

/// What an empty chart says instead.
pub fn empty(ui: &mut Ui, rect: Rect, title: &str, what: &str) {
    let p = pal();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.plot);
    let w = (rect.width() - 40.0).clamp(60.0, 380.0);
    let a = ui.painter().layout(title.into(), medium(13.0), p.ink2, w);
    let b = ui.painter().layout(what.into(), text(12.0), p.ink3, w);
    let top = rect.center().y - (a.size().y + b.size().y + 4.0) / 2.0;
    let left = rect.center().x - a.size().x.max(b.size().x) / 2.0;
    let at = pos2(left, top);
    let below = pos2(left, top + a.size().y + 4.0);
    ui.painter_at(rect).galley(at, a, p.ink2);
    ui.painter_at(rect).galley(below, b, p.ink3);
}

pub type Value = (Option<egui::Color32>, String, String);

/// Values beside the pointer.
pub fn readout(plot: &Plot, title: &str, rows: &[Value]) {
    let Some(at) = plot.response.hover_pos().filter(|p| plot.area.contains(*p)) else { return };
    let p = pal();
    let head = plot.p.layout_no_wrap(title.into(), mono(11.0), p.ink);
    let lines: Vec<_> = rows
        .iter()
        .map(|(c, a, b)| (*c, plot.p.layout_no_wrap(a.clone(), text(11.0), p.ink2), plot.p.layout_no_wrap(b.clone(), mono(11.0), p.ink)))
        .collect();
    let left = lines.iter().map(|l| l.1.size().x).fold(0.0, f32::max) + 16.0;
    let right = lines.iter().map(|l| l.2.size().x).fold(0.0, f32::max);
    let size = vec2((left + 12.0 + right).max(head.size().x) + 14.0, 17.0 * (lines.len() + 1) as f32 + 7.0);
    let mut min = at + vec2(14.0, 14.0);
    if min.x + size.x > plot.area.right() - 2.0 {
        min.x = at.x - 14.0 - size.x;
    }
    if min.y + size.y > plot.area.bottom() - 2.0 {
        min.y = at.y - 14.0 - size.y;
    }
    let min = pos2(min.x.max(plot.area.left() + 2.0), min.y.max(plot.area.top() + 2.0));
    let r = Rect::from_min_size(min, size);
    plot.p.rect_filled(r, CornerRadius::same(3), fade(p.panel, 0.95));
    plot.p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0, p.line), StrokeKind::Inside);
    plot.p.galley(min + vec2(7.0, 3.0), head, p.ink);
    for (i, (c, a, b)) in lines.into_iter().enumerate() {
        let y = min.y + 3.0 + 17.0 * (i + 1) as f32;
        if let Some(c) = c {
            plot.p.hline(min.x + 7.0..=min.x + 17.0, y + 7.0, Stroke::new(2.5, c));
        }
        plot.p.galley(pos2(min.x + 7.0 + 16.0, y), a, p.ink2);
        let x = r.right() - 7.0 - b.size().x;
        plot.p.galley(pos2(x, y), b, p.ink);
    }
}

fn with_unit(x: f64, unit: &str) -> String {
    if unit.is_empty() { tidy_digits(x, 4) } else { format!("{} {unit}", tidy_digits(x, 4)) }
}

/// Keeps an escaping curve from squeezing all the others flat.
fn tame(lo: f64, hi: f64, normal: (f64, f64), times: f64) -> [f64; 2] {
    let size = (normal.1 - normal.0).max(1e-300);
    let c = pad(lo.max(normal.0 - times * size), hi.min(normal.1 + times * size), 0.08);
    if c[1] > c[0] { c } else { pad(normal.0, normal.1, 0.1) }
}

fn output(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let sc = s.project.scenario;
    let sig = s.project.source.signals();
    let now = &s.a.now;
    let reference: Vec<f64> = now.ideal.as_ref().map(|t| t.r.clone()).unwrap_or_default();
    let (a, b) = bounds(reference.iter().chain([&0.0]));
    let normal = if b > a { (a, b) } else { (-sc.size.abs().max(1e-9) * 0.05, sc.size.abs().max(1e-9) * 0.05) };
    let (mut lo, mut hi) = (a, b);
    let mut look = |t: &polecat_core::sim::Trace| {
        let (x, y) = bounds(&t.y);
        lo = lo.min(x);
        hi = hi.max(y);
    };
    if let Some(t) = now.ideal.as_ref().filter(|_| s.set.show_ideal) {
        look(t);
    }
    if let Some(t) = now.real.as_ref().filter(|_| s.set.show_real) {
        look(t);
    }
    for (_, o) in &s.kept {
        if let Some(t) = o.real.as_ref().or(o.ideal.as_ref()) {
            look(t);
        }
    }
    let hold = sc.shape == Course::Hold;
    let spec = Spec { x: [0.0, sc.duration], y: tame(lo, hi, normal, if hold { 1e6 } else { 1.6 }), time: true, ..Default::default() };
    let plot = Plot::new(ui, rect, id, view, &spec);

    let step = sc.shape == Course::Step;
    if step {
        plot.band(sc.size * 0.98, sc.size * 1.02, fade(pal().ink, 0.05));
    }
    if sc.load != 0.0 {
        plot.upright(sc.load_time(), &format!("load {}", with_unit(sc.load, &sig.input_unit)));
    }
    if s.set.crowd
        && let Some(c) = &s.crowd
    {
        let many = (0.55 / (c.traces.len().max(1) as f32).sqrt()).clamp(0.05, 0.3);
        for t in &c.traces {
            plot.series(&t.t, &t.y, Stroke::new(1.0, fade(Role::Real.color(), many)));
        }
    }
    if let Some(t) = &now.ideal {
        plot.dashed(thin(&t.t, &t.r, &plot), Stroke::new(1.3, Role::Reference.color()));
    }
    for (i, (_, o)) in s.kept.iter().enumerate() {
        if let Some(t) = pick(o, s.set.show_real) {
            plot.series(&t.t, &t.y, Stroke::new(1.5, Role::Kept(i).color()));
        }
    }
    if let Some(t) = now.ideal.as_ref().filter(|_| s.set.show_ideal) {
        plot.series(&t.t, &t.y, line(Role::Ideal));
    }
    if let Some(t) = now.real.as_ref().filter(|_| s.set.show_real) {
        plot.series(&t.t, &t.y, line(Role::Real));
    }
    if let Some(t) = s.ghost.as_ref().and_then(|o| pick(o, s.set.show_real)) {
        plot.series(&t.t, &t.y, Stroke::new(2.0, pal().ink));
    }

    // The two numbers everybody looks for, right at the curve.
    let calm = if s.set.show_real { now.chip.stable } else { now.margins.stable };
    if step && s.set.show_marks && calm {
        let (t, info) = if s.set.show_real { (&now.real, &now.real_info) } else { (&now.ideal, &now.ideal_info) };
        if let (Some(t), Some(i)) = (t, info) {
            let color = if s.set.show_real { Role::Real } else { Role::Ideal }.color();
            if i.overshoot > 0.5 {
                let end = t.t.partition_point(|x| *x < sc.load_time());
                let side = (sc.size * i.end).signum();
                let top = (0..end).max_by(|a, b| (t.y[*a] * side).total_cmp(&(t.y[*b] * side)));
                if let Some(k) = top {
                    plot.dot(t.t[k], t.y[k], 3.5, color);
                    plot.tag(plot.pos(t.t[k], t.y[k]), &format!("{} % over", tidy_digits(i.overshoot, 2)), &[Align2::LEFT_BOTTOM, Align2::RIGHT_BOTTOM, Align2::LEFT_TOP]);
                }
            }
            if let Some(x) = i.settling
                && let Some(y) = sample_at(&t.t, &t.y, x)
            {
                plot.dot(x, y, 3.5, color);
                plot.tag(plot.pos(x, y), &format!("settled after {}", duration(x)), &[Align2::LEFT_TOP, Align2::RIGHT_TOP, Align2::LEFT_BOTTOM]);
            }
        }
    }

    plot.cursor(s.cursor.time);
    if let Some((x, _)) = plot.pointer() {
        s.cursor_next.time = Some(x.clamp(0.0, sc.duration));
        let mut rows: Vec<Value> = vec![];
        let mut row = |c, name: &str, t: Option<&polecat_core::sim::Trace>, r: bool| {
            if let Some(v) = t.and_then(|t| sample_at(&t.t, if r { &t.r } else { &t.y }, x)) {
                rows.push((c, name.into(), with_unit(v, &sig.output_unit)));
            }
        };
        row(Some(Role::Reference.color()), "wanted", now.ideal.as_ref(), true);
        row(Some(Role::Ideal.color()), "calculated", now.ideal.as_ref().filter(|_| s.set.show_ideal), false);
        row(Some(Role::Real.color()), "on the chip", now.real.as_ref().filter(|_| s.set.show_real), false);
        for (i, ((_, o), k)) in s.kept.iter().zip(s.project.kept.iter().filter(|k| k.shown)).enumerate() {
            row(Some(Role::Kept(i).color()), &k.name, pick(o, s.set.show_real), false);
        }
        readout(&plot, &duration(x), &rows);
    }
    let mut free = true;
    if !hold {
        let at = pos2(plot.area.left(), plot.py(sc.size));
        if plot.area.expand(2.0).contains(at) {
            grip(&plot, at, false);
            let (r, moved) = plot.handle(ui, "size", at, 5.0, "Size of the test", "Pull up or down to change how far the test asks the machine to go.");
            free &= !r.dragged();
            if let Some((_, y)) = moved {
                s.project.scenario.size = if y.abs() < 0.02 * (plot.y[1] - plot.y[0]) { sc.size } else { tidy2(y) };
            }
        }
    }
    if sc.load != 0.0 {
        let at = pos2(plot.px(sc.load_time()), plot.area.bottom());
        if plot.area.expand(2.0).contains(at) {
            grip(&plot, at, true);
            let (r, moved) = plot.handle(ui, "load", at, 5.0, "Time of the load", "Pull left or right to change when the load comes.");
            free &= !r.dragged();
            if let Some((x, _)) = moved {
                s.project.scenario.load_at = ((x / sc.duration * 100.0).round() / 100.0).clamp(0.05, 0.95);
            }
        }
    }
    plot.finish(ui, view, free);
}

fn tidy2(x: f64) -> f64 {
    tidy_digits(x, 2).replace('−', "-").parse().unwrap_or(x)
}

/// Small triangle at the edge that shows that something can be pulled.
fn grip(plot: &Plot, at: Pos2, bottom: bool) {
    let c = pal().ink2;
    let pts = if bottom {
        vec![at + vec2(-5.0, 0.0), at + vec2(0.0, -7.0), at + vec2(5.0, 0.0)]
    } else {
        vec![at + vec2(0.0, -5.0), at + vec2(7.0, 0.0), at + vec2(0.0, 5.0)]
    };
    plot.p.add(Shape::convex_polygon(pts, c, Stroke::NONE));
}

fn pick(o: &Outcome, real: bool) -> Option<&polecat_core::sim::Trace> {
    if real { o.real.as_ref().or(o.ideal.as_ref()) } else { o.ideal.as_ref().or(o.real.as_ref()) }
}

/// Only as many points as pixels, for dashed lines.
fn thin<'a>(x: &'a [f64], y: &'a [f64], plot: &Plot) -> impl Iterator<Item = (f64, f64)> + 'a {
    let every = (x.len() / (plot.area.width() as usize * 2).max(1)).max(1);
    x.iter().copied().zip(y.iter().copied()).step_by(every)
}

fn actuator(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let sc = s.project.scenario;
    let r = s.project.reality;
    let sig = s.project.source.signals();
    let now = &s.a.now;
    let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
    for t in [now.real.as_ref().filter(|_| s.set.show_real), now.ideal.as_ref().filter(|_| s.set.show_ideal)].into_iter().flatten() {
        let (a, b) = bounds(&t.u);
        lo = lo.min(a);
        hi = hi.max(b);
    }
    let y = if r.limits_on { tame(lo, hi, (r.u_min, r.u_max), 0.35) } else { pad(lo, hi, 0.08) };
    let plot = Plot::new(ui, rect, id, view, &Spec { x: [0.0, sc.duration], y, time: true, ..Default::default() });
    if r.limits_on {
        let far = 1e12;
        plot.band(r.u_max, far, fade(pal().bad, 0.07));
        plot.band(-far, r.u_min, fade(pal().bad, 0.07));
        plot.level(r.u_max, &format!("limit {}", with_unit(r.u_max, &sig.input_unit)));
        plot.level(r.u_min, &format!("limit {}", with_unit(r.u_min, &sig.input_unit)));
    }
    for (i, (_, o)) in s.kept.iter().enumerate() {
        if let Some(t) = pick(o, s.set.show_real) {
            plot.series(&t.t, &t.u, Stroke::new(1.3, Role::Kept(i).color()));
        }
    }
    if let Some(t) = now.ideal.as_ref().filter(|_| s.set.show_ideal) {
        plot.series(&t.t, &t.u, Stroke::new(1.5, Role::Ideal.color()));
    }
    if let Some(t) = now.real.as_ref().filter(|_| s.set.show_real) {
        plot.series(&t.t, &t.u, Stroke::new(1.7, Role::Real.color()));
    }
    if let Some(t) = s.ghost.as_ref().and_then(|o| pick(o, s.set.show_real)) {
        plot.series(&t.t, &t.u, Stroke::new(1.7, pal().ink));
    }
    plot.cursor(s.cursor.time);
    if let Some((x, _)) = plot.pointer() {
        s.cursor_next.time = Some(x.clamp(0.0, sc.duration));
        let mut rows: Vec<Value> = vec![];
        for (role, name, t, on) in [(Role::Ideal, "calculated", &now.ideal, s.set.show_ideal), (Role::Real, "on the chip", &now.real, s.set.show_real)] {
            if let Some(v) = t.as_ref().filter(|_| on).and_then(|t| sample_at(&t.t, &t.u, x)) {
                rows.push((Some(role.color()), name.into(), with_unit(v, &sig.input_unit)));
            }
        }
        readout(&plot, &duration(x), &rows);
    }
    let mut free = true;
    if r.limits_on {
        for (key, v) in [("max", r.u_max), ("min", r.u_min)] {
            let at = pos2(plot.area.left(), plot.py(v));
            if !plot.area.expand(2.0).contains(at) {
                continue;
            }
            grip(&plot, at, false);
            let (h, moved) = plot.handle(ui, key, at, 5.0, "Limit of the actuator", "Pull to change what the actuator can give.");
            free &= !h.dragged();
            if let Some((_, y)) = moved {
                let q = &mut s.project.reality;
                if key == "max" { q.u_max = tidy2(y).max(q.u_min + 1e-9) } else { q.u_min = tidy2(y).min(q.u_max - 1e-9) }
            }
        }
    }
    plot.finish(ui, view, free);
}

fn alone(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let sig = s.project.source.signals();
    let Some(t) = &s.a.alone else { return empty(ui, rect, "Nothing to show", "The answer of this machine cannot be calculated.") };
    let (lo, hi) = bounds(t.y.iter().chain([&0.0]));
    let end = t.t.last().copied().unwrap_or(1.0);
    let plot = Plot::new(ui, rect, id, view, &Spec { x: [0.0, end], y: pad(lo, hi, 0.08), time: true, ..Default::default() });
    let dc = s.a.plant.dc_gain() * s.a.alone_size;
    if dc.is_finite() && s.a.plant.integrators() == 0 && s.a.plant.poles().iter().all(|p| p.re < 0.0) {
        plot.level(dc, &format!("ends at {}", with_unit(dc, &sig.output_unit)));
    }
    plot.series(&t.t, &t.y, Stroke::new(2.0, pal().ink2));
    plot.tag(
        pos2(plot.area.left() + 4.0, plot.area.top() + 2.0),
        &format!("{} jumps from 0 to {}", sig.input, with_unit(s.a.alone_size, &sig.input_unit)),
        &[Align2::LEFT_TOP],
    );
    if let Some((x, _)) = plot.pointer() {
        plot.cursor(Some(x));
        if let Some(v) = sample_at(&t.t, &t.y, x) {
            readout(&plot, &duration(x), &[(Some(pal().ink2), sig.output.clone(), with_unit(v, &sig.output_unit))]);
        }
    }
    plot.finish(ui, view, true);
}

fn locus(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let p = pal();
    // The poles around the speed of the loop matter. Much faster ones may lie outside.
    let e = s.a.now.margins.crossover().unwrap_or(s.a.locus.extent).max(1e-9);
    let far = s.a.closed.iter().map(|c| c.norm()).filter(|r| *r < 5.0 * e).fold(e * 1.4, f64::max);
    let spec = Spec { x: [-far * 1.25, far * 0.45], y: [-far * 0.95, far * 0.95], equal: true, x_name: "real part, 1/s", ..Default::default() };
    let plot = Plot::new(ui, rect, id, view, &spec);

    // The unstable half, and lines of equal damping.
    let right = Rect::from_min_max(pos2(plot.px(0.0).max(plot.area.left()), plot.area.top()), plot.area.max);
    if right.width() > 0.0 {
        plot.p.rect_filled(right, CornerRadius::ZERO, fade(p.bad, 0.07));
        plot.tag(pos2(plot.area.right() - 2.0, plot.area.bottom() - 2.0), "unstable", &[Align2::RIGHT_BOTTOM]);
    }
    let reach = 3.0 * (plot.x[0].abs().max(plot.x[1].abs()) + plot.y[1].abs().max(plot.y[0].abs()));
    for zeta in [0.2, 0.4, 0.6, 0.8] {
        let d = C64::new(-zeta, f64::sqrt(1.0 - zeta * zeta));
        let faint = Stroke::new(1.0, p.line);
        for q in [d, d.conj()] {
            plot.p.line_segment([plot.pos(0.0, 0.0), plot.pos(q.re * reach, q.im * reach)], faint);
        }
        // Label where the ray leaves the area.
        let k = (plot.x[0] / d.re).min(plot.y[1] / d.im);
        if k > 0.0 && plot.x[0] < 0.0 && plot.y[1] > 0.0 {
            let at = plot.pos(d.re * k * 0.985, d.im * k * 0.985);
            plot.tag(at, &format!("ζ {zeta}"), &[Align2::LEFT_TOP, Align2::RIGHT_TOP, Align2::LEFT_BOTTOM]);
        }
    }
    if let Some((c, angles)) = &s.a.locus.asymptotes
        && angles.len() > 1
    {
        for a in angles {
            plot.dashed([(*c, 0.0), (c + reach * a.cos(), reach * a.sin())], Stroke::new(1.0, fade(p.ink3, 0.6)));
        }
    }
    for b in &s.a.locus.branches {
        plot.path(b.iter().map(|q| (q.s.re, q.s.im)), Stroke::new(1.7, fade(Role::Ideal.color(), 0.85)));
    }
    let ink = Stroke::new(1.7, p.ink2);
    for q in &s.a.locus.poles {
        plot.cross(q.re, q.im, 4.0, ink);
    }
    for q in &s.a.locus.zeros {
        plot.ring(q.re, q.im, 4.2, ink);
    }
    let mut free = true;
    let mut new_gain = None;

    // Zeros of the PID can be pulled where they are.
    let c = &s.project.controller;
    if c.pid_on && (c.pid.ki != 0.0 || c.pid.kd != 0.0) && c.pid.kp != 0.0 {
        let pid = c.pid;
        for (i, z) in pid.transfer().zeros().into_iter().enumerate() {
            let at = plot.pos(z.re, z.im);
            if !plot.area.contains(at) {
                continue;
            }
            plot.p.circle_stroke(at, 7.0, Stroke::new(1.5, Role::Second.color()));
            let (r, moved) = plot.handle(ui, ("zero", i), at, 6.0, "Zero of the PID", "A zero of the PID controller. It pulls the branches towards itself. Pull it left or right to change the ratio of the gains.");
            free &= !r.dragged();
            if let Some((x, y)) = moved
                && let Some(new) = move_zero(&pid, i, C64::new(x, y))
            {
                s.project.controller.pid = new;
            }
        }
    }
    for (i, q) in s.a.closed.iter().enumerate() {
        let at = plot.pos(q.re, q.im);
        if !plot.area.contains(at) {
            continue;
        }
        let r = Rect::from_center_size(at, vec2(9.0, 9.0));
        plot.p.rect_filled(r.expand(2.0), CornerRadius::same(1), p.plot);
        plot.p.rect_filled(r, CornerRadius::same(1), if q.re > 0.0 { p.bad } else { Role::Ideal.color() });
        plot.reserve(r.expand(2.0));
        let (r, moved) = plot.handle(ui, ("pole", i), at, 5.0, "Pole of the loop", "A pole of the closed loop. Pull it along its branch to change the loop gain.");
        free &= !r.dragged();
        if r.hovered() || r.dragged() {
            let wn = q.norm();
            let zeta = if wn > 0.0 { -q.re / wn } else { 0.0 };
            let mut rows: Vec<Value> = vec![(None, "damping ζ".into(), tidy_digits(zeta, 3)), (None, "frequency".into(), freq_text(wn, s.set.hertz))];
            if q.re < 0.0 {
                rows.push((None, "fades within".into(), duration(4.0 / -q.re)));
            }
            readout(&plot, &complex(*q), &rows);
        }
        if let Some((x, y)) = moved {
            // Only the pole that is held may move along with the pointer; mirrored poles follow by themselves.
            new_gain = polecat_core::locus::gain_near(&s.a.unit, &s.a.locus, C64::new(x, y));
        }
    }
    if let Some(k) = new_gain {
        s.project.controller.gain = neat(k);
    }
    plot.finish(ui, view, free);
}

/// The PID whose zero number `i` is at `to`. The gain at high frequencies stays the same.
fn move_zero(pid: &polecat_core::controller::Pid, i: usize, to: C64) -> Option<polecat_core::controller::Pid> {
    let mut zeros = pid.transfer().zeros();
    let old = *zeros.get(i)?;
    let mut new = *pid;
    if zeros.len() == 2 {
        if old.im.abs() > 1e-9 * old.norm() || to.im.abs() > 0.25 * to.norm() {
            // A pair moves together.
            zeros = vec![to, to.conj()];
        } else {
            zeros[i] = C64::new(to.re, 0.0);
        }
        let top = pid.kp * pid.tf + pid.kd;
        let (sum, product) = ((zeros[0] + zeros[1]).re, (zeros[0] * zeros[1]).re);
        new.ki = top * product;
        new.kp = -top * sum - new.ki * pid.tf;
        new.kd = top - new.kp * pid.tf;
    } else if pid.kd == 0.0 {
        new.ki = -to.re * pid.kp;
    } else {
        new.kd = -pid.kp / to.re - pid.kp * pid.tf;
    }
    let same_sign = |a: f64, b: f64| a * b > 0.0 || b == 0.0;
    let ok = new.is_finite() && same_sign(new.kp, pid.kp) && same_sign(new.ki, pid.ki) && same_sign(new.kd, pid.kd);
    new.kp = neat(new.kp);
    new.ki = neat(new.ki);
    new.kd = neat(new.kd);
    ok.then_some(new)
}

pub fn complex(q: C64) -> String {
    if q.im.abs() < 1e-9 * q.norm().max(1e-300) {
        tidy_digits(q.re, 4)
    } else {
        format!("{} ± {}j", tidy_digits(q.re, 4), tidy_digits(q.im.abs(), 4))
    }
}

pub fn freq_text(w: f64, hertz: bool) -> String {
    if hertz { format!("{} Hz", tidy_digits(w / TAU, 4)) } else { format!("{} rad/s", tidy_digits(w, 4)) }
}

/// Factor from rad/s to what the axis shows.
fn unit(s: &State) -> (f64, &'static str) {
    if s.set.hertz { (1.0 / TAU, "frequency, Hz") } else { (1.0, "frequency, rad/s") }
}

fn at_w(points: &[Point], w: f64) -> Option<&Point> {
    let i = points.partition_point(|p| p.w < w);
    let (a, b) = (points.get(i.saturating_sub(1)), points.get(i));
    match (a, b) {
        (Some(a), Some(b)) => Some(if (w / a.w).ln().abs() < (b.w / w).ln().abs() { a } else { b }),
        (a, b) => a.or(b),
    }
}

fn magnitude(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let (k, name) = unit(s);
    let a = &s.a;
    let w = [a.w[0] * k, a.w[a.w.len() - 1] * k];
    let mags: Vec<f64> = a.now.points.iter().map(|p| p.mag_db).collect();
    let (lo, hi) = bounds(&mags);
    let y = pad(lo.clamp(-90.0, -20.0), hi.clamp(20.0, 80.0), 0.05);
    let plot = Plot::new(ui, rect, id, view, &Spec { x: w, y, x_steps: Steps::Decades, y_steps: Steps::Decibel, x_name: name, ..Default::default() });
    let curve = |points: &[Point], stroke: Stroke| plot.path(points.iter().map(|p| (p.w * k, p.mag_db)), stroke);

    if s.set.show_plant {
        curve(&a.plant_points, line(Role::Plant));
        if let Some(m) = s.chosen_spectrum() {
            for q in m.iter().filter(|q| q.coherence > 0.8) {
                let at = plot.pos(q.w * k, db(q.value.norm()));
                plot.p.circle_filled(at, 2.0, Role::Measured.color());
            }
        }
    }
    for (i, (_, o)) in s.kept.iter().enumerate() {
        curve(&o.points, Stroke::new(1.5, Role::Kept(i).color()));
    }
    if s.set.show_ideal {
        curve(&a.now.points, line(Role::Ideal));
    }
    if let Some(o) = &s.ghost {
        curve(&o.points, Stroke::new(2.0, pal().ink));
    }
    // Margins.
    let m = &a.now.margins;
    if s.set.show_ideal && s.set.show_marks {
        if let Some(g) = m.gain_up.filter(|g| g.db.is_finite() && g.w > 0.0) {
            let (x, y0, y1) = (plot.px(g.w * k), plot.py(0.0), plot.py(-g.db));
            plot.p.line_segment([pos2(x, y0), pos2(x, y1)], Stroke::new(2.0, pal().ink2));
            plot.dot(g.w * k, -g.db, 3.0, pal().ink2);
            plot.tag(pos2(x, (y0 + y1) / 2.0), &format!("gain margin {} dB", tidy_digits(g.db, 3)), &[Align2::LEFT_CENTER, Align2::RIGHT_CENTER]);
        }
        if let Some(c) = m.crossover() {
            plot.dot(c * k, 0.0, 4.0, Role::Ideal.color());
            plot.tag(plot.pos(c * k, 0.0), &format!("crosses at {}", freq_text(c, s.set.hertz)), &[Align2::LEFT_BOTTOM, Align2::RIGHT_TOP]);
        }
    }
    plot.cursor(s.cursor.w.map(|w| w * k));

    let mut free = true;
    // Filters move sideways, a notch also gets deeper.
    let mut moved_block = None;
    for (i, b) in s.project.controller.blocks.iter().enumerate().filter(|(_, b)| b.on) {
        let Some(f) = b.kind.frequency() else { continue };
        let Some(q) = at_w(&a.now.points, f) else { continue };
        let at = plot.pos(f * k, q.mag_db);
        if !plot.area.contains(at) {
            continue;
        }
        diamond(&plot, at);
        plot.tag(at, b.kind.name(), &[Align2::CENTER_BOTTOM, Align2::LEFT_TOP]);
        let help = if matches!(b.kind, Kind::Notch { .. }) { "Pull sideways to move the notch, down to make it deeper." } else { "Pull sideways to move this filter." };
        let (r, moved) = plot.handle(ui, ("block", i), at, 6.0, b.kind.name(), help);
        free &= !r.dragged();
        if let Some((x, _)) = moved {
            moved_block = Some((i, neat(x / k), -(r.drag_delta().y as f64) / plot.area.height() as f64 * (plot.y[1] - plot.y[0])));
        }
    }

    // The whole curve is a handle for the gain.
    let grab = id.with("grab");
    let near = |p: Pos2| {
        let (x, _) = plot.at(p);
        plot.area.contains(p) && at_w(&a.now.points, x / k).is_some_and(|q| (plot.py(q.mag_db) - p.y).abs() < 9.0)
    };
    let hot = free && plot.response.hover_pos().is_some_and(near);
    if plot.response.drag_started() && ui.input(|i| i.pointer.press_origin()).is_some_and(near) {
        ui.data_mut(|d| d.insert_temp(grab, true));
    }
    let held = ui.data(|d| d.get_temp::<bool>(grab)).unwrap_or(false);
    let mut gain = None;
    if held {
        if plot.response.dragged() {
            let up = -(plot.response.drag_delta().y as f64) / plot.area.height() as f64 * (plot.y[1] - plot.y[0]);
            gain = Some(s.project.controller.gain * from_db(up));
        } else {
            gain = Some(neat(s.project.controller.gain));
            ui.data_mut(|d| d.remove::<bool>(grab));
        }
    }
    if hot || held {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        explain(&plot.response, "Pull the line up or down to change the loop gain.");
    }

    if let Some((x, _)) = plot.pointer() {
        let w = x / k;
        s.cursor_next.w = Some(w);
        if !held {
            let mut rows: Vec<Value> = vec![];
            if s.set.show_ideal && let Some(q) = at_w(&a.now.points, w) {
                rows.push((Some(Role::Ideal.color()), "loop".into(), format!("{} dB", tidy_digits(q.mag_db, 3))));
            }
            if s.set.show_plant && let Some(q) = at_w(&a.plant_points, w) {
                rows.push((Some(Role::Plant.color()), "machine".into(), format!("{} dB", tidy_digits(q.mag_db, 3))));
            }
            readout(&plot, &freq_text(w, s.set.hertz), &rows);
        }
    }
    if let Some((i, w, up)) = moved_block {
        let kind = &mut s.project.controller.blocks[i].kind;
        kind.set_frequency(w);
        if let Kind::Notch { depth_db, .. } = kind {
            *depth_db = (*depth_db - up).clamp(1.0, 80.0);
        }
    }
    if let Some(g) = gain {
        s.project.controller.gain = g;
    }
    plot.finish(ui, view, free && !held);
}

fn diamond(plot: &Plot, at: Pos2) {
    let c = Role::Second.color();
    let d = |r: f32| vec![at + vec2(0.0, -r), at + vec2(r, 0.0), at + vec2(0.0, r), at + vec2(-r, 0.0)];
    plot.p.add(Shape::convex_polygon(d(8.0), pal().plot, Stroke::NONE));
    plot.p.add(Shape::convex_polygon(d(5.5), c, Stroke::NONE));
}

fn phase(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let (k, name) = unit(s);
    let a = &s.a;
    let w = [a.w[0] * k, a.w[a.w.len() - 1] * k];
    let ph: Vec<f64> = a.now.points.iter().map(|p| p.phase).collect();
    let (lo, hi) = bounds(&ph);
    let y = pad(lo.max(hi - 540.0).min(-190.0), hi.max(-80.0), 0.06);
    let plot = Plot::new(ui, rect, id, view, &Spec { x: w, y, x_steps: Steps::Decades, y_steps: Steps::Degrees, x_name: name, ..Default::default() });
    let curve = |points: &[Point], stroke: Stroke| plot.path(points.iter().map(|p| (p.w * k, p.phase)), stroke);
    plot.level(-180.0, "");
    for (i, (_, o)) in s.kept.iter().enumerate() {
        curve(&o.points, Stroke::new(1.5, Role::Kept(i).color()));
    }
    if s.set.show_real {
        curve(&a.chip, Stroke::new(1.6, Role::Real.color()));
    }
    if s.set.show_ideal {
        curve(&a.now.points, line(Role::Ideal));
    }
    if let Some(o) = &s.ghost {
        curve(&o.points, Stroke::new(2.0, pal().ink));
    }
    if s.set.show_marks {
        let list = [(s.set.show_real, &a.chip_margins, &a.chip, Role::Real), (s.set.show_ideal, &a.now.margins, &a.now.points, Role::Ideal)];
        for (on, m, points, role) in list {
            let Some(pm) = m.phase.filter(|_| on) else { continue };
            let Some(q) = at_w(points, pm.w) else { continue };
            let base = q.phase - pm.deg;
            let x = plot.px(pm.w * k);
            plot.p.line_segment([pos2(x, plot.py(base)), pos2(x, plot.py(q.phase))], Stroke::new(2.0, role.color()));
            plot.dot(pm.w * k, q.phase, 3.5, role.color());
            if role == Role::Ideal {
                plot.tag(pos2(x, (plot.py(base) + plot.py(q.phase)) / 2.0), &format!("phase margin {}°", tidy_digits(pm.deg, 3)), &[Align2::RIGHT_CENTER, Align2::LEFT_CENTER]);
            }
        }
    }
    plot.cursor(s.cursor.w.map(|w| w * k));
    if let Some((x, _)) = plot.pointer() {
        let w = x / k;
        s.cursor_next.w = Some(w);
        let mut rows: Vec<Value> = vec![];
        for (on, role, name, points) in [(s.set.show_ideal, Role::Ideal, "calculated", &a.now.points), (s.set.show_real, Role::Real, "on the chip", &a.chip)] {
            if let Some(q) = at_w(points, w).filter(|_| on) {
                rows.push((Some(role.color()), name.into(), format!("{}°", tidy_digits(q.phase, 4))));
            }
        }
        readout(&plot, &freq_text(w, s.set.hertz), &rows);
    }
    plot.finish(ui, view, true);
}

fn nyquist(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let p = pal();
    let a = &s.a;
    let spec = Spec { x: [-2.6, 1.2], y: [-1.9, 1.9], equal: true, x_name: "real part", ..Default::default() };
    let plot = Plot::new(ui, rect, id, view, &spec);
    let circle = |c: f64, r: f64| (0..=120).map(move |i| (c + r * (TAU * i as f64 / 120.0).cos(), r * (TAU * i as f64 / 120.0).sin()));
    plot.path(circle(0.0, 1.0), Stroke::new(1.0, p.line));
    let m = if s.set.show_real { &a.chip_margins } else { &a.now.margins };
    if m.stable && m.ms.is_finite() {
        let r = 1.0 / m.ms;
        let c = plot.pos(-1.0, 0.0);
        let px = (plot.px(-1.0 + r) - c.x).abs();
        plot.p.circle(c, px, fade(p.warn, 0.10), Stroke::new(1.2, fade(p.warn, 0.7)));
        plot.tag(pos2(c.x, c.y - px), &format!("distance {} (Ms {})", tidy_digits(r, 2), tidy_digits(m.ms, 3)), &[Align2::CENTER_BOTTOM, Align2::RIGHT_BOTTOM]);
    }
    let curve = |points: &[Point], stroke: Stroke| {
        plot.path(points.iter().map(|q| (q.value.re, -q.value.im)), Stroke::new(stroke.width * 0.6, fade(stroke.color, 0.45)));
        plot.path(points.iter().map(|q| (q.value.re, q.value.im)), stroke);
    };
    for (i, (_, o)) in s.kept.iter().enumerate() {
        curve(&o.points, Stroke::new(1.5, Role::Kept(i).color()));
    }
    if s.set.show_real {
        curve(&a.chip, Stroke::new(1.6, Role::Real.color()));
    }
    if s.set.show_ideal {
        curve(&a.now.points, line(Role::Ideal));
    }
    if let Some(o) = &s.ghost {
        curve(&o.points, Stroke::new(2.0, p.ink));
    }
    plot.cross(-1.0, 0.0, 5.0, Stroke::new(2.0, p.ink));
    plot.tag(plot.pos(-1.0, 0.0), "−1", &[Align2::LEFT_TOP, Align2::RIGHT_TOP]);
    if let Some(q) = s.cursor.w.and_then(|w| at_w(&a.now.points, w)) {
        plot.dot(q.value.re, q.value.im, 4.0, Role::Ideal.color());
    }
    if let Some((x, y)) = plot.pointer() {
        // The closest point of the curve belongs to one frequency.
        let near = a.now.points.iter().min_by(|a, b| {
            let d = |q: &Point| (q.value.re - x).powi(2) + (q.value.im - y).powi(2);
            d(a).total_cmp(&d(b))
        });
        if let Some(q) = near {
            s.cursor_next.w = Some(q.w);
            readout(
                &plot,
                &freq_text(q.w, s.set.hertz),
                &[
                    (Some(Role::Ideal.color()), "gain".into(), tidy_digits(q.value.norm(), 3)),
                    (None, "phase".into(), format!("{}°", tidy_digits(q.phase, 4))),
                    (None, "distance to −1".into(), tidy_digits((q.value + 1.0).norm(), 3)),
                ],
            );
        }
    }
    plot.finish(ui, view, true);
}

fn nichols(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let p = pal();
    let a = &s.a;
    let near: Vec<f64> = a.now.points.iter().filter(|q| q.mag_db.abs() < 36.0).map(|q| q.phase).collect();
    let (lo, hi) = bounds(&near);
    let x = pad(lo.clamp(-560.0, -225.0), hi.clamp(-95.0, 180.0), 0.04);
    let spec = Spec { x, y: [-36.0, 36.0], x_steps: Steps::Degrees, y_steps: Steps::Decibel, x_name: "phase, °", ..Default::default() };
    let plot = Plot::new(ui, rect, id, view, &spec);
    for (level, l) in freq::nichols_grid() {
        for turn in [-2.0, -1.0, 0.0, 1.0] {
            plot.path(l.iter().map(|(x, y)| (x + 360.0 * turn, *y)), Stroke::new(1.0, p.line));
        }
        if let Some(top) = l.iter().filter(|q| q.0 > plot.x[0] && q.0 < plot.x[1]).max_by(|a, b| a.1.total_cmp(&b.1)) {
            plot.tag(plot.pos(top.0, top.1), &format!("{level} dB"), &[Align2::CENTER_BOTTOM]);
        }
    }
    let curve = |points: &[Point], stroke: Stroke| plot.path(points.iter().map(|q| (q.phase, q.mag_db)), stroke);
    for (i, (_, o)) in s.kept.iter().enumerate() {
        curve(&o.points, Stroke::new(1.5, Role::Kept(i).color()));
    }
    if s.set.show_real {
        curve(&a.chip, Stroke::new(1.6, Role::Real.color()));
    }
    if s.set.show_ideal {
        curve(&a.now.points, line(Role::Ideal));
    }
    for turn in -1..=1 {
        plot.cross(-180.0 + 360.0 * turn as f64, 0.0, 5.0, Stroke::new(2.0, p.ink));
    }
    if let Some(q) = s.cursor.w.and_then(|w| at_w(&a.now.points, w)) {
        plot.dot(q.phase, q.mag_db, 4.0, Role::Ideal.color());
    }
    if let Some((x, y)) = plot.pointer() {
        let scale = (plot.x[1] - plot.x[0], plot.y[1] - plot.y[0]);
        let d = |q: &Point| ((q.phase - x) / scale.0).powi(2) + ((q.mag_db - y) / scale.1).powi(2);
        if let Some(q) = a.now.points.iter().min_by(|a, b| d(a).total_cmp(&d(b))) {
            s.cursor_next.w = Some(q.w);
            readout(
                &plot,
                &freq_text(q.w, s.set.hertz),
                &[(Some(Role::Ideal.color()), "gain".into(), format!("{} dB", tidy_digits(q.mag_db, 3))), (None, "phase".into(), format!("{}°", tidy_digits(q.phase, 4)))],
            );
        }
    }
    plot.finish(ui, view, true);
}

fn sensitivity(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let (k, name) = unit(s);
    let a = &s.a;
    let w = [a.w[0] * k, a.w[a.w.len() - 1] * k];
    let plot = Plot::new(ui, rect, id, view, &Spec { x: w, y: [-48.0, 14.0], x_steps: Steps::Decades, y_steps: Steps::Decibel, x_name: name, ..Default::default() });
    let one = C64::new(1.0, 0.0);
    let ss = |q: &Point| db((one / (one + q.value)).norm());
    let tt = |q: &Point| db((q.value / (one + q.value)).norm());
    plot.level(db(2.0), "Ms 2, still fine");
    if s.set.show_ideal {
        plot.path(a.now.points.iter().map(|q| (q.w * k, tt(q))), line(Role::Second));
        plot.path(a.now.points.iter().map(|q| (q.w * k, ss(q))), line(Role::Ideal));
    }
    if s.set.show_real {
        plot.path(a.chip.iter().map(|q| (q.w * k, ss(q))), Stroke::new(1.6, Role::Real.color()));
    }
    let m = if s.set.show_real { &a.chip_margins } else { &a.now.margins };
    if m.ms.is_finite() && s.set.show_marks {
        let c = if s.set.show_real { Role::Real } else { Role::Ideal }.color();
        plot.dot(m.ms_w * k, db(m.ms), 3.5, c);
        plot.tag(plot.pos(m.ms_w * k, db(m.ms)), &format!("peak Ms {}", tidy_digits(m.ms, 3)), &[Align2::LEFT_BOTTOM, Align2::RIGHT_BOTTOM]);
    }
    if let Some(b) = a.now.margins.bandwidth.filter(|_| s.set.show_ideal && s.set.show_marks) {
        plot.tag(plot.pos(b * k, -3.0), &format!("bandwidth {}", freq_text(b, s.set.hertz)), &[Align2::LEFT_TOP, Align2::RIGHT_BOTTOM]);
        plot.dot(b * k, -3.0, 3.5, Role::Second.color());
    }
    plot.cursor(s.cursor.w.map(|w| w * k));
    if let Some((x, _)) = plot.pointer() {
        let w = x / k;
        s.cursor_next.w = Some(w);
        let mut rows: Vec<Value> = vec![];
        if let Some(q) = at_w(&a.now.points, w).filter(|_| s.set.show_ideal) {
            rows.push((Some(Role::Ideal.color()), "S, disturbances".into(), format!("{} dB", tidy_digits(ss(q), 3))));
            rows.push((Some(Role::Second.color()), "T, reference".into(), format!("{} dB", tidy_digits(tt(q), 3))));
        }
        if let Some(q) = at_w(&a.chip, w).filter(|_| s.set.show_real) {
            rows.push((Some(Role::Real.color()), "S on the chip".into(), format!("{} dB", tidy_digits(ss(q), 3))));
        }
        readout(&plot, &freq_text(w, s.set.hertz), &rows);
    }
    plot.finish(ui, view, true);
}

/// Two charts on one time axis: the output above, the input below.
pub fn stacked(ui: &mut Ui, rect: Rect, id: Id, view: &mut View, x: [f64; 2], top: [f64; 2], bottom: [f64; 2]) -> (Plot, Plot) {
    let cut = rect.top() + rect.height() * 0.66;
    let up = Rect::from_min_max(rect.min, pos2(rect.right(), cut));
    let down = Rect::from_min_max(pos2(rect.left(), cut), rect.max);
    let a = Plot::new(ui, up, id, view, &Spec { x, y: top, time: true, bare: true, ..Default::default() });
    let b = Plot::new(ui, down, id.with("input"), &View { x: view.x, y: None }, &Spec { x, y: bottom, time: true, ..Default::default() });
    (a, b)
}

fn measurement(ui: &mut Ui, s: &mut State, rect: Rect, id: Id, view: &mut View) {
    let Some(r) = s.chosen_record() else {
        return empty(ui, rect, "No measurement yet", "Record one in the step Board, or load a CSV file with time, input and output in the step Machine.");
    };
    let t: Vec<f64> = (0..r.len()).map(|i| i as f64 * r.dt).collect();
    let model = s.model_line();
    let (lo, hi) = bounds(r.y.iter().chain(&r.r));
    let (ul, uh) = bounds(&r.u);
    let end = t.last().copied().unwrap_or(1.0);
    let (a, b) = stacked(ui, rect, id, view, [0.0, end], pad(lo, hi, 0.08), pad(ul, uh, 0.12));
    if r.r.len() == r.len() {
        a.dashed(thin(&t, &r.r, &a), Stroke::new(1.3, Role::Reference.color()));
    }
    a.series(&t, &r.y, Stroke::new(3.2, Role::Measured.color()));
    if let Some((_, y)) = &model {
        a.series(&t, y, Stroke::new(1.4, Role::Ideal.color()));
    }
    b.series(&t, &r.u, Stroke::new(1.6, Role::Measured.color()));
    b.tag(pos2(b.area.left() + 2.0, b.area.top() + 2.0), "input", &[Align2::LEFT_TOP]);
    if let Some((name, _)) = &model {
        a.tag(pos2(a.area.left() + 2.0, a.area.top() + 2.0), name, &[Align2::LEFT_TOP]);
    }
    let x = a.pointer().or(b.pointer()).map(|p| p.0);
    a.cursor(x);
    b.cursor(x);
    if let Some((x, _)) = a.pointer() {
        let mut rows: Vec<Value> = vec![];
        if let Some(v) = sample_at(&t, &r.y, x) {
            rows.push((Some(Role::Measured.color()), "measured".into(), tidy_digits(v, 4)));
        }
        if let Some(v) = model.as_ref().and_then(|(_, y)| sample_at(&t, y, x)) {
            rows.push((Some(Role::Ideal.color()), "model".into(), tidy_digits(v, 4)));
        }
        if let Some(v) = sample_at(&t, &r.u, x) {
            rows.push((None, "input".into(), tidy_digits(v, 4)));
        }
        readout(&a, &duration(x), &rows);
    }
    a.finish(ui, view, true);
    let mut below = View { x: view.x, y: None };
    b.finish(ui, &mut below, true);
    view.x = below.x;
}

pub use kit::short;

#[cfg(test)]
mod tests {
    use super::*;
    use polecat_core::controller::Pid;

    fn angle(c: C64) -> f64 {
        c.arg().to_degrees()
    }

    #[test]
    fn a_pulled_zero_ends_up_at_the_pointer() {
        let pid = Pid { kp: 2.0, ki: 3.0, kd: 0.2, tf: 0.01, b: 1.0, c: 0.0 };
        let zeros = pid.transfer().zeros();
        for i in 0..2 {
            let to = C64::new(zeros[i].re * 1.2, 0.0);
            let new = move_zero(&pid, i, to).unwrap();
            let got = new.transfer().zeros();
            assert!(got.iter().any(|z| (z - to).norm() < 0.01 * to.norm()), "{got:?} {to}");
            assert!(got.iter().any(|z| (z - zeros[1 - i]).norm() < 0.01 * zeros[1 - i].norm()), "{got:?}");
        }
        // Pulled away from the axis, two zeros become a pair.
        let to = C64::new(-5.0, 4.0);
        let new = move_zero(&pid, 0, to).unwrap().transfer().zeros();
        assert!((angle(new[0]).abs() - angle(to)).abs() < 0.5, "{new:?}");
        // To the unstable side it does not go.
        assert!(move_zero(&pid, 0, C64::new(3.0, 0.0)).is_none());
    }

    #[test]
    fn one_zero_of_pi_and_pd() {
        let pi = Pid { kp: 2.0, ki: 3.0, kd: 0.0, tf: 0.0, b: 1.0, c: 0.0 };
        assert_eq!(move_zero(&pi, 0, C64::new(-4.0, 0.0)).unwrap().ki, 8.0);
        let pd = Pid { kp: 2.0, ki: 0.0, kd: 0.5, tf: 0.01, b: 1.0, c: 0.0 };
        let z = move_zero(&pd, 0, C64::new(-10.0, 0.0)).unwrap().transfer().zeros();
        assert!((z[0].re + 10.0).abs() < 0.05, "{z:?}");
    }

    #[test]
    fn pulled_values_are_short() {
        assert_eq!(neat(1.234_567), 1.235);
        assert_eq!(neat(-0.000_123_456), -0.000_123_5);
        assert_eq!(neat(123_456.0), 123_500.0);
        assert_eq!(neat(0.0), 0.0);
    }
}
