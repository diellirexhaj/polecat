//! Small building blocks: rows with a slider, title strips, readouts and the texts that explain them.

use crate::theme::{self, fade, medium, mono, pal, text};
use egui::{Align, Align2, Color32, CornerRadius, DragValue, Id, Layout, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use polecat_core::tf::tidy_digits;
use std::ops::RangeInclusive;

const EXPLAIN: &str = "explain";

/// Shows a sentence in the status bar while the pointer rests on something, or while the keyboard is there.
pub fn explain(r: &Response, what: &str) {
    if (r.hovered() || r.dragged() || r.has_focus()) && !what.is_empty() {
        r.ctx.data_mut(|d| d.insert_temp(Id::unique(EXPLAIN), what.to_string()));
    }
}

pub fn take_explanation(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(Id::unique(EXPLAIN)))
}

/// Reads "1.5", "1,5", "20m", "3k" or "5e-3".
pub fn read_number(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".").replace('−', "-");
    if let Ok(x) = s.parse::<f64>() {
        return x.is_finite().then_some(x);
    }
    let last = s.chars().last()?;
    let k = match last {
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        _ => return None,
    };
    s[..s.len() - last.len_utf8()].trim().parse::<f64>().ok().map(|x| x * k).filter(|x| x.is_finite())
}

/// Reads a number that may carry the unit of its field: "20 ms", "1.5V", "30 %", or "0.02 s" in a field in ms.
pub fn read_with_unit(text: &str, unit: &str) -> Option<f64> {
    let t = text.trim();
    if let Some(x) = t.strip_suffix(unit).filter(|_| !unit.is_empty()).and_then(read_number) {
        return Some(x);
    }
    let seconds = |u: &str| match u {
        "s" => Some(1.0),
        "ms" => Some(1e-3),
        "µs" | "μs" | "us" => Some(1e-6),
        _ => None,
    };
    if let Some(own) = seconds(unit) {
        let cut = t.find(|c: char| c.is_alphabetic() && c != 'e' && c != 'E').unwrap_or(t.len());
        let (number, tail) = t.split_at(cut);
        // "20m" is 20 ms in every field for a time, whatever unit the field shows.
        let k = seconds(tail).or(match tail {
            "m" => Some(1e-3),
            "u" | "µ" | "μ" => Some(1e-6),
            "n" => Some(1e-9),
            _ => None,
        });
        if let (Some(x), Some(k)) = (read_number(number), k) {
            return Some(tidy_product(x, k / own));
        }
    }
    read_number(t)
}

/// 20 · 0.001 / 0.001 has to be 20 again.
fn tidy_product(x: f64, k: f64) -> f64 {
    format!("{:.12e}", x * k).parse().unwrap_or(x * k)
}

/// Number for a field: four digits are plenty, and very small or large ones stay short.
pub fn show_number(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    tidy_digits(x, 4)
}

/// Fills the space that is there. Contents that need more are cut off and do not push the panel wider: that
/// would repeat with every frame until the panel has reached its largest size.
pub fn held(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui)) {
    let (rect, _) = ui.allocate_exact_size(ui.available_size_before_wrap(), Sense::hover());
    let mut inside = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    inside.shrink_clip_rect(rect.expand2(vec2(2.0, 0.0)));
    add(&mut inside);
}

pub struct Row<'a> {
    pub label: &'a str,
    pub unit: &'a str,
    pub help: &'a str,
    /// Shown value = stored value times this.
    pub scale: f64,
    pub range: RangeInclusive<f64>,
    pub log: bool,
    /// Range of the slider follows the value. For gains nobody knows the size of in advance.
    pub follow: Option<f64>,
    /// The field takes numbers beyond the slider.
    pub wide: bool,
}

impl<'a> Row<'a> {
    pub fn new(label: &'a str, range: RangeInclusive<f64>) -> Self {
        Row { label, unit: "", help: "", scale: 1.0, range, log: false, follow: None, wide: false }
    }
    pub fn unit(mut self, unit: &'a str) -> Self {
        self.unit = unit;
        self
    }
    pub fn help(mut self, help: &'a str) -> Self {
        self.help = help;
        self
    }
    pub fn scale(mut self, scale: f64) -> Self {
        self.scale = scale;
        self
    }
    pub fn log(mut self) -> Self {
        self.log = true;
        self
    }
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }
    /// `typical` is a value of a useful size, for when the gain is still zero.
    pub fn follow(mut self, typical: f64) -> Self {
        self.log = true;
        self.follow = Some(if typical.is_finite() && typical > 0.0 { typical } else { 1.0 });
        self
    }

    /// Label, slider and field in one line. Returns whether the value changed.
    pub fn show(self, ui: &mut Ui, value: &mut f64) -> bool {
        let before = *value;
        let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
        let id = ui.scope_id().with(("row", self.label));
        // A long unit like "Nm·s/rad" gets a wider field, at the cost of the slider.
        let longest = if self.unit.is_empty() { String::new() } else { format!("{} {}", show_number(*value * self.scale), self.unit) };
        let needs = ui.painter().layout_no_wrap(longest, mono(11.5), pal().ink).size().x + 12.0;
        let field_w = 84.0_f32.min(full.width() * 0.36).max(needs.min(full.width() * 0.5));
        let label_w = (full.width() - field_w) * 0.56;
        let label = Rect::from_min_size(full.min, vec2(label_w, full.height()));
        let field = Rect::from_min_max(pos2(full.right() - field_w, full.top() + 1.0), pos2(full.right(), full.bottom() - 1.0));
        let track = Rect::from_min_max(pos2(label.right() + 4.0, full.top()), pos2(field.left() - 8.0, full.bottom()));

        let name = ui.interact(label, id.with("label"), Sense::hover());
        let ink = if ui.is_enabled() { pal().ink2 } else { pal().ink3 };
        let mut job = egui::text::LayoutJob::single_section(self.label.into(), egui::TextFormat::simple(text(12.0), ink));
        job.wrap = egui::text::TextWrapping::truncate_at_width(label_w - 4.0);
        let galley = ui.painter().layout_job(job);
        let cut = galley.elided;
        ui.painter_at(label).galley(pos2(label.left(), label.center().y - galley.size().y / 2.0), galley, ink);
        let whole;
        let help = if self.help.is_empty() {
            self.label
        } else if cut {
            whole = format!("{}: {}", self.label, self.help);
            &whole
        } else {
            self.help
        };
        explain(&name, help);

        // Slider.
        let shown = *value * self.scale;
        let (lo, hi) = self.limits(ui, id, shown);
        let r = ui.interact(track, id.with("track"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), shown, self.label));
        let part = |x: f64| -> f32 {
            if self.log {
                if x.abs() <= 0.0 { 0.0 } else { ((x.abs() / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0) as f32 }
            } else {
                ((x - lo) / (hi - lo)).clamp(0.0, 1.0) as f32
            }
        };
        let back = |t: f32| -> f64 {
            let t = t.clamp(0.0, 1.0) as f64;
            let x = if self.log {
                // The left end means "off" where zero is allowed.
                if t <= 0.0 && self.range.contains(&0.0) { 0.0 } else { lo * (hi / lo).powf(t) }
            } else {
                lo + (hi - lo) * t
            };
            let sign = if self.log && shown < 0.0 { -1.0 } else { 1.0 };
            sign * round_to(x, if self.log { x * 0.004 } else { (hi - lo) / 400.0 })
        };
        let inner = track.shrink2(vec2(4.0, 0.0));
        let mut new = shown;
        if (r.dragged() || r.clicked()) && inner.width() > 4.0
            && let Some(p) = r.interact_pointer_pos()
        {
            // Shift moves in small steps.
            if ui.input(|i| i.modifiers.shift) {
                let d = ui.input(|i| i.pointer.delta().x) * 0.12 / inner.width();
                new = back(part(shown) + d);
            } else {
                new = back((p.x - inner.left()) / inner.width());
            }
        }
        if r.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() })
            });
            let k = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
            if k != 0.0 {
                new = back(part(shown) + 0.01 * k);
            }
        }
        if ui.is_rect_visible(track) {
            let p = pal();
            let y = track.center().y;
            let painter = ui.painter();
            let hot = r.hovered() || r.dragged() || r.has_focus();
            painter.hline(inner.x_range(), y, Stroke::new(2.0, p.line));
            let x = inner.left() + inner.width() * part(new);
            let start = if !self.log && lo < 0.0 && hi > 0.0 { inner.left() + inner.width() * part(0.0) } else { inner.left() };
            let c = if !ui.is_enabled() { p.line } else if hot { p.ink } else { p.ink2 };
            painter.hline(egui::Rangef::new(start.min(x), start.max(x)), y, Stroke::new(2.0, c));
            painter.rect_filled(Rect::from_center_size(pos2(x, y), vec2(4.0, if hot { 14.0 } else { 11.0 })), CornerRadius::same(1), c);
        }
        explain(&r, help);

        let speed = if self.log { (new.abs() * 0.01).max(lo * 0.05) } else { (hi - lo) / 300.0 };
        let allowed = if self.wide { -1e12..=1e12 } else { self.range.clone() };
        let mut typed = new;
        let f = {
            let place = egui::UiBuilder::new().id_salt(("field", self.label)).max_rect(field);
            let mut ui = ui.new_child(place.layout(Layout::centered_and_justified(egui::Direction::LeftToRight)));
            ui.shrink_clip_rect(field.expand(1.0));
            ui.style_mut().override_font_id = Some(mono(11.5));
            ui.spacing_mut().button_padding = vec2(4.0, 1.0);
            let unit = self.unit.to_string();
            ui.add(
                DragValue::new(&mut typed)
                    .range(allowed.clone())
                    // What stands in the project stays as it is until somebody changes it.
                    .clamp_existing_to_range(false)
                    // Half a number must not reach the machine: "1" on the way to "0.15" counts only after Enter.
                    .update_while_editing(false)
                    .speed(speed)
                    .custom_formatter(|x, _| show_number(x))
                    // Entering a field and leaving it again changes nothing, not even the digits it does not show.
                    .custom_parser(move |t| if t == show_number(new) { Some(new) } else { read_with_unit(t, &unit) })
                    .suffix(if self.unit.is_empty() { String::new() } else { format!(" {}", self.unit) }),
            )
        };
        explain(&f, help);
        if typed != new {
            new = typed.clamp(*allowed.start(), *allowed.end());
        }
        if new != shown && new.is_finite() {
            *value = new / self.scale;
        }
        *value != before
    }

    fn limits(&self, ui: &Ui, id: Id, shown: f64) -> (f64, f64) {
        let (a, b) = (*self.range.start(), *self.range.end());
        let Some(typical) = self.follow else {
            return if self.log { (if a > 0.0 { a } else { b * 1e-5 }, b) } else { (a, b) };
        };
        let id = id.with("range");
        let old: Option<(f64, f64)> = ui.data(|d| d.get_temp(id));
        let v = if shown == 0.0 { typical } else { shown.abs() };
        let busy = ui.input(|i| i.pointer.any_down());
        if let Some((lo, hi)) = old
            && (busy || (v > lo * 3.0 && v < hi / 3.0))
        {
            return (lo, hi);
        }
        let e = v.log10().floor();
        let new = (10f64.powf(e - 1.0), 10f64.powf(e + 2.0));
        ui.data_mut(|d| d.insert_temp(id, new));
        new
    }
}

fn round_to(x: f64, step: f64) -> f64 {
    if step <= 0.0 || !step.is_finite() {
        return x;
    }
    let e = 10f64.powf(step.log10().floor());
    let r = (x / e).round() * e;
    // Gets rid of 0.30000000000000004.
    format!("{r:.12e}").parse().unwrap_or(r)
}

/// Title of a group of rows inside a panel.
pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(9.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(medium(12.5)).color(pal().ink));
        let r = ui.available_rect_before_wrap();
        ui.painter().hline(r.left() + 2.0..=r.right(), r.center().y, Stroke::new(1.0, pal().line));
    });
    ui.add_space(2.0);
}

/// A sentence that explains something, quieter than the rest.
pub fn note(ui: &mut Ui, t: &str) {
    ui.add(egui::Label::new(RichText::new(t).font(text(11.5)).color(pal().ink3)).wrap());
}

pub fn problem(ui: &mut Ui, t: &str) {
    ui.horizontal_top(|ui| {
        dot(ui, Mark::Bad);
        ui.add(egui::Label::new(RichText::new(t).font(text(12.0)).color(pal().ink)).wrap());
    });
}

/// Small shapes for states. The shape differs too, so nobody depends on the colour.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Good,
    Note,
    Warning,
    Bad,
}

pub fn dot(ui: &mut Ui, m: Mark) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(13.0, 17.0), Sense::hover());
    draw_mark(ui.painter(), rect.center(), m);
    r
}

pub fn draw_mark(p: &egui::Painter, c: egui::Pos2, m: Mark) {
    let k = pal();
    match m {
        Mark::Good => {
            p.line(vec![c + vec2(-4.0, 0.5), c + vec2(-1.2, 3.4), c + vec2(4.4, -3.4)], Stroke::new(1.8, k.good));
        }
        Mark::Note => {
            p.circle_stroke(c, 3.6, Stroke::new(1.5, k.ink3));
        }
        Mark::Warning => {
            p.add(egui::Shape::convex_polygon(
                vec![c + vec2(0.0, -4.8), c + vec2(5.2, 4.2), c + vec2(-5.2, 4.2)],
                k.warn,
                Stroke::NONE,
            ));
            p.vline(c.x, c.y - 1.8..=c.y + 1.4, Stroke::new(1.3, k.back));
            p.circle_filled(c + vec2(0.0, 2.9), 0.8, k.back);
        }
        Mark::Bad => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(9.6)), CornerRadius::same(2), k.bad);
            let s = Stroke::new(1.5, k.back);
            p.line_segment([c + vec2(-2.4, -2.4), c + vec2(2.4, 2.4)], s);
            p.line_segment([c + vec2(-2.4, 2.4), c + vec2(2.4, -2.4)], s);
        }
    }
}

/// The one button of a panel that matters most.
pub fn main_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let p = pal();
    let w = ui.available_width();
    ui.add_enabled_ui(enabled, |ui| {
        let b = egui::Button::new(RichText::new(label).font(medium(13.0)).color(if p.dark { p.back } else { Color32::WHITE }))
            .fill(p.ink)
            .stroke(Stroke::new(1.0, p.ink))
            .min_size(vec2(w, 28.0));
        ui.allocate_ui_with_layout(vec2(w, 28.0), egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| ui.add(b)).inner
    })
    .inner
}

/// A choice between a few things, all visible.
pub fn choice<T: PartialEq + Copy>(ui: &mut Ui, now: &mut T, options: &[(T, &str, &str)]) -> bool {
    let p = pal();
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(3), p.field);
    let each = rect.width() / options.len().max(1) as f32;
    let mut changed = false;
    for (i, (v, name, help)) in options.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.left() + each * i as f32, rect.top()), vec2(each, rect.height()));
        let r = ui.interact(cell, ui.scope_id().with(("choice", options[0].1, i)), Sense::click());
        let on = *now == *v;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), on, *name));
        if on {
            ui.painter().rect_filled(cell.shrink(2.0), CornerRadius::same(2), p.ink);
        } else if r.hovered() {
            ui.painter().rect_filled(cell.shrink(2.0), CornerRadius::same(2), p.hover);
        }
        if r.has_focus() {
            ui.painter().rect_stroke(cell.shrink(1.0), CornerRadius::same(3), Stroke::new(1.5, p.series[0]), StrokeKind::Inside);
        }
        let ink = if on { p.panel } else { p.ink2 };
        ui.painter_at(cell).text(cell.center(), Align2::CENTER_CENTER, name, if on { medium(12.0) } else { text(12.0) }, ink);
        explain(&r, help);
        if r.clicked() && !on {
            *now = *v;
            changed = true;
        }
    }
    changed
}

pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, help: &str) -> bool {
    let r = ui.checkbox(on, RichText::new(label).font(text(12.0)).color(pal().ink2));
    explain(&r, help);
    r.changed()
}

/// A line of a table: name on the left, number on the right.
pub fn fact(ui: &mut Ui, name: &str, value: &str, help: &str) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let p = pal();
    if r.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bar);
    }
    let value = ui.painter().layout(value.into(), mono(11.5), p.ink, rect.width() * 0.72);
    ui.painter_at(rect).text(rect.left_center(), Align2::LEFT_CENTER, name, text(12.0), p.ink2);
    ui.painter().galley(pos2(rect.right() - value.size().x, rect.center().y - value.size().y / 2.0), value, p.ink);
    explain(&r, help);
}

/// Strip with a title at the top of a panel. Returns the rest of the line for buttons.
pub fn strip(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) -> Response {
    let p = pal();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bar);
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    ui.painter().text(rect.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, title, medium(12.0), p.ink);
    let inner = Rect::from_min_max(pos2(rect.left() + 90.0, rect.top()), pos2(rect.right() - 5.0, rect.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)), right);
    r
}

/// Button without a frame, for title strips.
pub fn quiet(ui: &mut Ui, label: &str, help: &str) -> Response {
    let r = ui.add(egui::Button::new(RichText::new(label).font(text(12.0)).color(pal().ink2)).frame_when_inactive(false));
    explain(&r, help);
    r
}

/// Drawn symbols, so they look the same everywhere.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Close,
    Grow,
    Shrink,
    Undo,
    Redo,
    Play,
    Pause,
    Down,
    Up,
    More,
    Reset,
    Plus,
    Panel(u8),
}

pub fn icon(ui: &mut Ui, i: Icon, name: &str, help: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(22.0, 20.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    let p = pal();
    if r.hovered() || r.has_focus() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), p.hover);
    }
    let ink = if !ui.is_enabled() { p.line } else if r.hovered() { p.ink } else { p.ink2 };
    draw_icon(ui.painter(), rect.center(), i, ink);
    explain(&r, if help.is_empty() { name } else { help });
    r
}

pub fn draw_icon(p: &egui::Painter, c: egui::Pos2, i: Icon, ink: Color32) {
    let s = Stroke::new(1.4, ink);
    let at = |x: f32, y: f32| c + vec2(x, y);
    match i {
        Icon::Close => {
            p.line_segment([at(-3.5, -3.5), at(3.5, 3.5)], s);
            p.line_segment([at(-3.5, 3.5), at(3.5, -3.5)], s);
        }
        Icon::Plus => {
            p.line_segment([at(-4.0, 0.0), at(4.0, 0.0)], s);
            p.line_segment([at(0.0, -4.0), at(0.0, 4.0)], s);
        }
        Icon::Grow => {
            p.rect_stroke(Rect::from_center_size(c, vec2(10.0, 9.0)), CornerRadius::same(1), s, StrokeKind::Middle);
            p.hline(c.x - 5.0..=c.x + 5.0, c.y - 3.0, s);
        }
        Icon::Shrink => {
            p.rect_stroke(Rect::from_min_max(at(-5.0, -1.5), at(2.5, 5.0)), CornerRadius::same(1), s, StrokeKind::Middle);
            p.line(vec![at(-2.0, -1.5), at(-2.0, -5.0), at(5.0, -5.0), at(5.0, 2.0), at(2.5, 2.0)], s);
        }
        Icon::Undo | Icon::Redo => {
            let m = if i == Icon::Undo { 1.0 } else { -1.0 };
            let arc: Vec<_> = (0..=14)
                .map(|k| {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * k as f32 / 14.0;
                    at(m * (0.5 + 4.0 * a.cos()), 1.0 + 4.0 * a.sin())
                })
                .collect();
            p.line(arc, s);
            p.line_segment([at(m * 0.5, -3.0), at(m * -4.5, -3.0)], s);
            p.line_segment([at(m * 0.5, 5.0), at(m * -2.0, 5.0)], s);
            p.line(vec![at(m * -1.8, -5.8), at(m * -4.7, -3.0), at(m * -1.8, -0.2)], s);
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(vec![at(-3.0, -4.5), at(5.0, 0.0), at(-3.0, 4.5)], ink, Stroke::NONE));
        }
        Icon::Pause => {
            p.vline(c.x - 2.4, c.y - 4.0..=c.y + 4.0, Stroke::new(2.4, ink));
            p.vline(c.x + 2.4, c.y - 4.0..=c.y + 4.0, Stroke::new(2.4, ink));
        }
        Icon::Down => {
            p.line(vec![at(-3.5, -1.8), at(0.0, 1.9), at(3.5, -1.8)], s);
        }
        Icon::Up => {
            p.line(vec![at(-3.5, 1.8), at(0.0, -1.9), at(3.5, 1.8)], s);
        }
        Icon::More => {
            for x in [-4.0, 0.0, 4.0] {
                p.circle_filled(at(x, 0.0), 1.2, ink);
            }
        }
        Icon::Reset => {
            let arc: Vec<_> = (0..=20)
                .map(|k| {
                    let a = -1.2 + 5.2 * k as f32 / 20.0;
                    at(4.2 * a.cos(), 4.2 * a.sin())
                })
                .collect();
            p.line(arc, s);
            p.line(vec![at(-1.0, -5.6), at(1.8, -3.9), at(2.4, -7.0)], s);
        }
        Icon::Panel(side) => {
            let r = Rect::from_center_size(c, vec2(12.0, 10.0));
            p.rect_stroke(r, CornerRadius::same(1), s, StrokeKind::Middle);
            let part = match side {
                0 => Rect::from_min_max(r.min, pos2(r.left() + 4.0, r.bottom())),
                1 => Rect::from_min_max(pos2(r.right() - 4.0, r.top()), r.max),
                _ => Rect::from_min_max(pos2(r.left(), r.bottom() - 4.0), r.max),
            };
            p.rect_filled(part, CornerRadius::ZERO, ink);
        }
    }
}

/// Little line with a name, as in a legend. Click hides or shows the line.
pub fn legend(ui: &mut Ui, color: Color32, name: &str, on: Option<&mut bool>, help: &str) {
    let p = pal();
    let shown = on.as_ref().is_none_or(|b| **b);
    let mut galley = ui.painter().layout_no_wrap(name.into(), text(11.0), if shown { p.ink2 } else { p.ink3 });
    if galley.size().x + 17.0 > ui.available_width() {
        // No room for the word. The line stays, and the pointer still tells its name.
        galley = ui.painter().layout_no_wrap(String::new(), text(11.0), p.ink2);
    }
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + 17.0, 18.0), if on.is_some() { Sense::click() } else { Sense::hover() });
    let y = rect.center().y;
    let c = if shown { color } else { fade(color, 0.35) };
    ui.painter().hline(rect.left()..=rect.left() + 12.0, y, Stroke::new(2.5, c));
    let left = pos2(rect.left() + 16.0, y - galley.size().y / 2.0);
    ui.painter().galley(left, galley, p.ink2);
    if !shown {
        ui.painter().hline(rect.left() + 16.0..=rect.right(), y, Stroke::new(1.0, p.ink3));
    }
    if let Some(on) = on {
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, name));
        if r.clicked() {
            *on = !*on;
        }
    }
    explain(&r, &format!("{name}: {help}"));
}

/// Text cut with dots if it is too long.
pub fn short(s: &str, most: usize) -> String {
    if s.chars().count() <= most { s.into() } else { s.chars().take(most.saturating_sub(1)).chain(['…']).collect() }
}

pub fn popup_width(ui: &mut Ui, w: f32) {
    ui.set_min_width(w);
    ui.set_max_width(w);
}

pub fn code_font() -> egui::FontId {
    theme::mono(12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_can_be_typed_in_many_ways() {
        assert_eq!(read_number("1,5"), Some(1.5));
        assert_eq!(read_number(" 20m "), Some(0.02));
        assert_eq!(read_number("3k"), Some(3000.0));
        assert_eq!(read_number("5e-3"), Some(0.005));
        assert_eq!(read_number("abc"), None);
        assert_eq!(read_number("inf"), None);
        assert_eq!(read_number(""), None);
    }

    #[test]
    fn numbers_may_carry_their_unit() {
        assert_eq!(read_with_unit("20 ms", "ms"), Some(20.0));
        assert_eq!(read_with_unit("20m", "ms"), Some(20.0));
        assert_eq!(read_with_unit("0,02 s", "ms"), Some(20.0));
        assert_eq!(read_with_unit("500 µs", "ms"), Some(0.5));
        assert_eq!(read_with_unit("20m", "s"), Some(0.02));
        assert_eq!(read_with_unit("20", "ms"), Some(20.0));
        assert_eq!(read_with_unit("2e-3", "s"), Some(0.002));
        assert_eq!(read_with_unit("1.5V", "V"), Some(1.5));
        assert_eq!(read_with_unit("300 mV", "V"), Some(0.3));
        assert_eq!(read_with_unit("30 %", "%"), Some(30.0));
        assert_eq!(read_with_unit("3 rad", "V"), None);
        assert_eq!(read_with_unit("1e999", "ms"), None);
    }

    /// Draws one row again and again and does things to it, like somebody at the keyboard.
    struct Desk {
        ctx: egui::Context,
        time: f64,
        value: f64,
        /// Everything the value has been.
        seen: Vec<f64>,
    }

    impl Desk {
        fn new(value: f64) -> Desk {
            let ctx = egui::Context::default();
            ctx.set_fonts(theme::fonts());
            Desk { ctx, time: 0.0, value, seen: vec![] }
        }
        fn frame(&mut self, events: Vec<egui::Event>) {
            // Quick enough for a click to be one.
            self.time += 0.1;
            let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 100.0));
            let input = egui::RawInput { screen_rect: Some(rect), time: Some(self.time), events, ..Default::default() };
            let v = &mut self.value;
            let mut out = self.ctx.run_ui(input, |ui| {
                Row::new("Kp", 0.0..=10.0).wide().show(ui, v);
            });
            out.textures_delta.clear();
            if self.seen.last() != Some(&self.value) {
                self.seen.push(self.value);
            }
        }
        fn click(&mut self) {
            let pos = pos2(280.0, 11.0);
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
            self.frame(vec![]);
        }
        fn key(&mut self, key: egui::Key) {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
            self.frame(vec![]);
        }
    }

    #[test]
    fn half_a_number_never_counts() {
        let mut d = Desk::new(1.234567891);
        d.frame(vec![]);
        // Looking at a field changes nothing.
        d.click();
        d.key(egui::Key::Enter);
        assert_eq!(d.seen, [1.234567891]);
        d.click();
        for c in ["1", "5", "0", ".", "2", "5"] {
            d.frame(vec![egui::Event::Text(c.into())]);
        }
        assert_eq!(d.seen, [1.234567891], "still being typed");
        d.key(egui::Key::Enter);
        // Beyond the slider, because the field takes everything here.
        assert_eq!(d.seen, [1.234567891, 150.25]);
    }

    #[test]
    fn a_long_unit_does_not_push_the_panel_wider() {
        let mut d = Desk::new(-0.01234);
        let v = &mut d.value;
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 300.0))), ..Default::default() };
        let mut widths = vec![];
        for _ in 0..12 {
            let mut out = d.ctx.run_ui(input(), |ui| {
                let r = egui::Panel::left("p").default_size(300.0).size_range(250.0..=460.0).show(ui, |ui| {
                    held(ui, 0, |ui| {
                        Row::new("Friction", -1.0..=10.0).unit("Nm·s/rad").show(ui, v);
                        let line = "Something without a break ".repeat(30);
                        ui.add(egui::Label::new(line).extend());
                    });
                });
                widths.push(r.response.rect.width());
            });
            out.textures_delta.clear();
        }
        assert!(widths.iter().all(|w| (w - widths[0]).abs() < 0.5), "{widths:?}");
        // The row alone keeps to its place too.
        let mut out = d.ctx.run_ui(input(), |ui| {
            ui.set_max_width(280.0);
            let r = ui.scope(|ui| Row::new("Friction", -1.0..=10.0).unit("Nm·s/rad").show(ui, v)).response;
            assert!(r.rect.width() <= 280.5, "{}", r.rect.width());
        });
        out.textures_delta.clear();
    }

    #[test]
    fn a_value_outside_the_slider_stays() {
        let mut d = Desk::new(77.0);
        let v = &mut d.value;
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 100.0))), ..Default::default() };
        for _ in 0..3 {
            let mut out = d.ctx.run_ui(input(), |ui| assert!(!Row::new("Kp", 0.0..=10.0).show(ui, v)));
            out.textures_delta.clear();
        }
        assert_eq!(d.value, 77.0);
    }

    #[test]
    fn rounding_leaves_clean_numbers() {
        assert_eq!(round_to(0.30000000000000004, 0.01), 0.3);
        assert_eq!(round_to(1234.5678, 5.0), 1235.0);
    }
}
