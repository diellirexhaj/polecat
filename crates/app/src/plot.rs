//! One chart area: axes, grid, lines, handles, zooming and the shared cursor.

use crate::kit::explain;
use crate::theme::{fade, mono, pal, text};
use egui::{Align2, Color32, CornerRadius, Id, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use polecat_core::tf::tidy_digits;
use std::cell::RefCell;

/// Zoomed area. `None` follows the data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub x: Option<[f64; 2]>,
    pub y: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Steps {
    /// 1, 2, 5.
    Nice,
    /// 45°, 90°, 180°.
    Degrees,
    /// 20 dB.
    Decibel,
    Decades,
}

pub struct Spec<'a> {
    pub x: [f64; 2],
    pub y: [f64; 2],
    pub x_steps: Steps,
    pub y_steps: Steps,
    /// The same size for one unit in both directions.
    pub equal: bool,
    pub x_name: &'a str,
    /// Horizontal axis is a time in seconds.
    pub time: bool,
    /// Leave out the numbers under the chart, because another chart below has them.
    pub bare: bool,
}

impl Default for Spec<'_> {
    fn default() -> Self {
        Spec { x: [0.0, 1.0], y: [0.0, 1.0], x_steps: Steps::Nice, y_steps: Steps::Nice, equal: false, x_name: "", time: false, bare: false }
    }
}

pub struct Plot {
    pub area: Rect,
    pub x: [f64; 2],
    pub y: [f64; 2],
    pub log_x: bool,
    pub response: Response,
    pub p: Painter,
    outer: Painter,
    whole: Rect,
    id: Id,
    taken: RefCell<Vec<Rect>>,
}

const LEFT: f32 = 46.0;
const BOTTOM: f32 = 19.0;

/// A range with a little air around the data.
pub fn pad(lo: f64, hi: f64, part: f64) -> [f64; 2] {
    if !(lo.is_finite() && hi.is_finite()) {
        return [-1.0, 1.0];
    }
    let d = hi - lo;
    if d <= 1e-12 * lo.abs().max(hi.abs()) || d == 0.0 {
        let k = if lo == 0.0 { 1.0 } else { lo.abs() * 0.5 };
        return [lo - k, hi + k];
    }
    [lo - d * part, hi + d * part]
}

pub fn bounds<'a>(values: impl IntoIterator<Item = &'a f64>) -> (f64, f64) {
    values.into_iter().filter(|x| x.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(*x), b.max(*x)))
}

/// Step between two lines so that they are at least `room` of the range apart.
fn nice_step(range: f64, lines: f64) -> f64 {
    let raw = range / lines.max(1.0);
    if !(raw > 0.0 && raw.is_finite()) {
        return 1.0;
    }
    let e = 10f64.powf(raw.log10().floor());
    let m = raw / e;
    e * if m <= 1.0 { 1.0 } else if m <= 2.0 { 2.0 } else if m <= 5.0 { 5.0 } else { 10.0 }
}

/// Number on an axis: exactly as many decimals as the step needs.
pub fn tick_text(x: f64, step: f64) -> String {
    let x = if x.abs() < step * 1e-6 { 0.0 } else { x };
    let top = x.abs().max(step);
    if top >= 1e6 || step < 1e-5 {
        return tidy_digits(x, 4);
    }
    let digits = (-step.log10() - 1e-9).ceil().max(0.0) as usize;
    format!("{x:.digits$}").replace('-', "−")
}

/// Seconds, milliseconds or microseconds, whatever gives short numbers.
fn time_unit(most: f64) -> (f64, &'static str) {
    if most < 1.0e-3 {
        (1e6, "µs")
    } else if most < 1.0 {
        (1e3, "ms")
    } else if most > 1800.0 {
        (1.0 / 60.0, "min")
    } else {
        (1.0, "s")
    }
}

impl Plot {
    pub fn new(ui: &mut Ui, whole: Rect, id: Id, view: &View, spec: &Spec) -> Plot {
        let bottom = if spec.bare { 6.0 } else { BOTTOM };
        let area = Rect::from_min_max(pos2(whole.left() + LEFT, whole.top() + 6.0), pos2(whole.right() - 8.0, whole.bottom() - bottom));
        let area = Rect::from_min_max(area.min, pos2(area.right().max(area.left() + 8.0), area.bottom().max(area.top() + 8.0)));
        let log_x = spec.x_steps == Steps::Decades;
        let (mut x, mut y) = (view.x.unwrap_or(spec.x), view.y.unwrap_or(spec.y));
        if spec.equal {
            // Widen the direction that has room to spare.
            let (w, h) = (area.width() as f64, area.height() as f64);
            let k = ((x[1] - x[0]) / w).max((y[1] - y[0]) / h);
            let grow = |r: &mut [f64; 2], size: f64| {
                let (c, half) = ((r[0] + r[1]) / 2.0, k * size / 2.0);
                *r = [c - half, c + half];
            };
            grow(&mut x, w);
            grow(&mut y, h);
        }
        let response = ui.interact(whole, id, Sense::click_and_drag());
        let outer = ui.painter_at(whole);
        let p = ui.painter_at(area.intersect(ui.clip_rect()));
        let plot = Plot { area, x, y, log_x, response, p, outer, whole, id, taken: RefCell::new(vec![]) };
        plot.frame(spec);
        plot
    }

    pub fn px(&self, x: f64) -> f32 {
        let t = if self.log_x { (x / self.x[0]).ln() / (self.x[1] / self.x[0]).ln() } else { (x - self.x[0]) / (self.x[1] - self.x[0]) };
        (self.area.left() as f64 + t * self.area.width() as f64).clamp(-2e4, 2e4) as f32
    }

    pub fn py(&self, y: f64) -> f32 {
        let t = (y - self.y[0]) / (self.y[1] - self.y[0]);
        (self.area.bottom() as f64 - t * self.area.height() as f64).clamp(-2e4, 2e4) as f32
    }

    pub fn pos(&self, x: f64, y: f64) -> Pos2 {
        pos2(self.px(x), self.py(y))
    }

    pub fn at(&self, p: Pos2) -> (f64, f64) {
        let t = ((p.x - self.area.left()) / self.area.width()) as f64;
        let x = if self.log_x { self.x[0] * (self.x[1] / self.x[0]).powf(t) } else { self.x[0] + t * (self.x[1] - self.x[0]) };
        let u = ((self.area.bottom() - p.y) / self.area.height()) as f64;
        (x, self.y[0] + u * (self.y[1] - self.y[0]))
    }

    /// Where the pointer is, in units of the axes.
    pub fn pointer(&self) -> Option<(f64, f64)> {
        self.response.hover_pos().filter(|p| self.area.contains(*p)).map(|p| self.at(p))
    }

    fn frame(&self, spec: &Spec) {
        let c = pal();
        self.outer.rect_filled(self.whole, CornerRadius::ZERO, c.plot);
        let grid = Stroke::new(1.0, c.grid);
        let font = mono(10.0);

        // Horizontal lines and their numbers.
        let range = self.y[1] - self.y[0];
        let lines = (self.area.height() / 34.0) as f64;
        let step = match spec.y_steps {
            Steps::Degrees => [15.0, 30.0, 45.0, 90.0, 180.0, 360.0, 720.0].into_iter().find(|s| range / s <= lines).unwrap_or(1440.0),
            Steps::Decibel => [1.0, 2.0, 5.0, 10.0, 20.0, 40.0, 80.0, 160.0].into_iter().find(|s| range / s <= lines).unwrap_or(320.0),
            _ => nice_step(range, lines),
        };
        let mut k = (self.y[0] / step).ceil();
        while k * step <= self.y[1] {
            let v = k * step;
            let y = self.outer.round_to_pixel_center(self.py(v));
            let main = v.abs() < step * 1e-6;
            self.p.hline(self.area.x_range(), y, if main { Stroke::new(1.0, c.line) } else { grid });
            if y > self.area.top() + 3.0 && y < self.area.bottom() - 2.0 || spec.bare {
                self.outer.text(pos2(self.area.left() - 5.0, y), Align2::RIGHT_CENTER, tick_text(v, step), font.clone(), c.ink3);
            }
            k += 1.0;
        }

        // Vertical lines.
        let (unit_k, unit) = if spec.time { time_unit(self.x[0].abs().max(self.x[1].abs())) } else { (1.0, "") };
        let name = if spec.time { format!("time, {unit}") } else { spec.x_name.to_string() };
        let title = self.outer.layout_no_wrap(name, text(10.5), c.ink3);
        let stop = self.area.right() - title.size().x - 8.0;
        let label = |x: f32, s: String| {
            // The number is centred on its line, so half of it reaches towards the title.
            let half = s.chars().count() as f32 * 3.1;
            if !spec.bare && x + half < stop && x > self.area.left() - 2.0 {
                self.outer.text(pos2(x, self.area.bottom() + 4.0), Align2::CENTER_TOP, s, font.clone(), c.ink3);
            }
        };
        if self.log_x {
            let (a, b) = (self.x[0].log10(), self.x[1].log10());
            let room = self.area.width() as f64 / (b - a).max(1e-9);
            let every = (34.0 / room).ceil().max(1.0) as i32;
            for e in a.floor() as i32..=b.ceil() as i32 {
                let v = 10f64.powi(e);
                if room > 26.0 {
                    for m in 2..10 {
                        let x = self.outer.round_to_pixel_center(self.px(v * m as f64));
                        self.p.vline(x, self.area.y_range(), Stroke::new(1.0, fade(c.grid, 0.62)));
                        if room > 170.0 && (m == 2 || m == 5) {
                            label(x, tidy_digits(v * m as f64, 3));
                        }
                    }
                }
                let x = self.outer.round_to_pixel_center(self.px(v));
                self.p.vline(x, self.area.y_range(), Stroke::new(1.0, c.line));
                if e.rem_euclid(every) == 0 {
                    label(x, tidy_digits(v, 3));
                }
            }
        } else {
            let range = (self.x[1] - self.x[0]) * unit_k;
            let lines = (self.area.width() / 62.0) as f64;
            let step = match spec.x_steps {
                Steps::Degrees => [15.0, 30.0, 45.0, 90.0, 180.0, 360.0].into_iter().find(|s| range / s <= lines).unwrap_or(720.0),
                _ => nice_step(range, lines),
            };
            let mut k = (self.x[0] * unit_k / step).ceil();
            while k * step <= self.x[1] * unit_k {
                let v = k * step;
                let x = self.outer.round_to_pixel_center(self.px(v / unit_k));
                self.p.vline(x, self.area.y_range(), if v.abs() < step * 1e-6 { Stroke::new(1.0, c.line) } else { grid });
                label(x, tick_text(v, step));
                k += 1.0;
            }
        }
        if !spec.bare {
            let at = pos2(self.area.right() - title.size().x, self.area.bottom() + 3.0);
            self.outer.galley(at, title, c.ink3);
        }
        self.outer.rect_stroke(self.area, CornerRadius::ZERO, Stroke::new(1.0, c.line), StrokeKind::Outside);
    }

    /// A line over a rising horizontal axis. Many points per pixel become their extremes.
    pub fn series(&self, xs: &[f64], ys: &[f64], stroke: Stroke) {
        let n = xs.len().min(ys.len());
        if n < 2 {
            return;
        }
        let from = xs[..n].partition_point(|x| *x < self.x[0]).saturating_sub(1);
        let to = (xs[..n].partition_point(|x| *x <= self.x[1]) + 1).min(n);
        if to <= from {
            return;
        }
        let mut out: Vec<Pos2> = Vec::with_capacity((self.area.width() as usize * 2).min(to - from) + 8);
        let dense = (to - from) as f32 > self.area.width() * 2.0;
        if !dense {
            for i in from..to {
                if ys[i].is_finite() {
                    out.push(self.pos(xs[i], ys[i]));
                } else {
                    self.draw(std::mem::take(&mut out), stroke);
                }
            }
            return self.draw(out, stroke);
        }
        let mut i = from;
        while i < to {
            let col = self.px(xs[i]).floor();
            let (mut lo, mut hi) = (i, i);
            let mut j = i;
            while j < to && self.px(xs[j]).floor() == col {
                if !(ys[j] >= ys[lo]) {
                    lo = j;
                }
                if !(ys[j] <= ys[hi]) {
                    hi = j;
                }
                j += 1;
            }
            let last = j - 1;
            let (a, b) = (lo.min(hi), lo.max(hi));
            let mut before = usize::MAX;
            for k in [i, a, b, last] {
                if k != before && ys[k].is_finite() {
                    out.push(self.pos(xs[k], ys[k]));
                }
                before = k;
            }
            i = j;
        }
        self.draw(out, stroke);
    }

    /// Any line. Breaks where a value is missing.
    pub fn path(&self, points: impl IntoIterator<Item = (f64, f64)>, stroke: Stroke) {
        let mut out: Vec<Pos2> = Vec::new();
        for (x, y) in points {
            if !(x.is_finite() && y.is_finite()) {
                self.draw(std::mem::take(&mut out), stroke);
                continue;
            }
            let p = self.pos(x, y);
            if out.last().is_none_or(|q| q.distance_sq(p) > 0.36) {
                out.push(p);
            }
        }
        self.draw(out, stroke);
    }

    fn draw(&self, points: Vec<Pos2>, stroke: Stroke) {
        if points.len() > 1 {
            self.p.add(Shape::line(points, stroke));
        }
    }

    pub fn dashed(&self, points: impl IntoIterator<Item = (f64, f64)>, stroke: Stroke) {
        let mut line: Vec<Pos2> = Vec::new();
        for (x, y) in points {
            let p = self.pos(x, y);
            if p.x.is_finite() && p.y.is_finite() && line.last().is_none_or(|q| q.distance_sq(p) > 0.36) {
                line.push(p);
            }
        }
        // Dashes far outside of the area only cost time.
        let near = self.area.expand(60.0);
        let line: Vec<Pos2> = line.into_iter().map(|p| pos2(p.x.clamp(near.left(), near.right()), p.y.clamp(near.top(), near.bottom()))).collect();
        self.p.extend(Shape::dashed_line(&line, stroke, 6.0, 4.0));
    }

    /// Horizontal line for a limit or a target, with its name at the right end.
    pub fn level(&self, y: f64, name: &str) {
        let c = pal();
        self.dashed([(self.x[0], y), (self.x[1], y)], Stroke::new(1.2, c.ink3));
        if !name.is_empty() {
            self.tag(pos2(self.area.right() - 4.0, self.py(y)), name, &[Align2::RIGHT_BOTTOM, Align2::RIGHT_TOP]);
        }
    }

    pub fn upright(&self, x: f64, name: &str) {
        let c = pal();
        let px = self.px(x);
        self.p.extend(Shape::dashed_line(&[pos2(px, self.area.top()), pos2(px, self.area.bottom())], Stroke::new(1.2, c.ink3), 6.0, 4.0));
        if !name.is_empty() {
            self.tag(pos2(px, self.area.top() + 3.0), name, &[Align2::LEFT_TOP, Align2::RIGHT_TOP]);
        }
    }

    pub fn band(&self, y0: f64, y1: f64, color: Color32) {
        let r = Rect::from_two_pos(pos2(self.area.left(), self.py(y0)), pos2(self.area.right(), self.py(y1)));
        self.p.rect_filled(r, CornerRadius::ZERO, color);
    }

    /// Text beside a point. Tries the wished sides in turn and leaves the text out when nothing is free.
    pub fn tag(&self, at: Pos2, s: &str, sides: &[Align2]) -> bool {
        let c = pal();
        if !self.area.expand(2.0).contains(at) {
            return false;
        }
        let g = self.p.layout_no_wrap(s.into(), text(11.0), c.ink2);
        for side in sides {
            let away = vec2(-5.0 * side.x().to_sign(), -3.0 * side.y().to_sign());
            let r = side.anchor_size(at + away, g.size() + vec2(6.0, 1.0));
            let free = self.area.contains_rect(r) && !self.taken.borrow().iter().any(|t| t.intersects(r));
            if free {
                self.p.rect_filled(r, CornerRadius::same(2), fade(c.plot, 0.86));
                self.p.galley(r.min + vec2(3.0, 0.5), g, c.ink2);
                self.taken.borrow_mut().push(r);
                return true;
            }
        }
        false
    }

    /// Keeps texts away from a place.
    pub fn reserve(&self, r: Rect) {
        self.taken.borrow_mut().push(r);
    }

    /// Point with a ring in the colour of the background, so that it stays visible on lines.
    pub fn dot(&self, x: f64, y: f64, r: f32, color: Color32) {
        let p = self.pos(x, y);
        self.p.circle_filled(p, r + 2.0, pal().plot);
        self.p.circle_filled(p, r, color);
    }

    pub fn cross(&self, x: f64, y: f64, r: f32, stroke: Stroke) {
        let p = self.pos(x, y);
        self.p.line_segment([p + vec2(-r, -r), p + vec2(r, r)], stroke);
        self.p.line_segment([p + vec2(-r, r), p + vec2(r, -r)], stroke);
    }

    pub fn ring(&self, x: f64, y: f64, r: f32, stroke: Stroke) {
        self.p.circle_stroke(self.pos(x, y), r, stroke);
    }

    /// Something that can be pulled. Returns the new place while it moves.
    pub fn handle(&self, ui: &Ui, key: impl std::hash::Hash + std::fmt::Debug, at: Pos2, radius: f32, name: &str, help: &str) -> (Response, Option<(f64, f64)>) {
        let reach = Rect::from_center_size(at, vec2(radius * 2.0 + 10.0, radius * 2.0 + 10.0)).intersect(self.area.expand(8.0));
        let r = ui.interact(reach, self.id.with(key), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, name));
        let r = r.on_hover_cursor(egui::CursorIcon::Grab);
        if r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        explain(&r, help);
        if r.hovered() || r.dragged() {
            self.p.circle_filled(at, radius + 7.0, fade(pal().ink, 0.12));
        }
        let moved = r.dragged().then(|| r.interact_pointer_pos()).flatten().map(|p| self.at(self.area.clamp(p)));
        (r, moved)
    }

    /// Vertical line of the cursor that all charts with the same axis share.
    pub fn cursor(&self, x: Option<f64>) {
        if let Some(x) = x
            && x >= self.x[0]
            && x <= self.x[1]
        {
            self.p.vline(self.px(x), self.area.y_range(), Stroke::new(1.0, fade(pal().ink, 0.45)));
        }
    }

    /// Wheel zooms, dragging moves, double click shows everything again. `free` is false while
    /// something else in the chart is being pulled.
    pub fn finish(&self, ui: &Ui, view: &mut View, free: bool) {
        let r = &self.response;
        if r.double_clicked() {
            *view = View::default();
            return;
        }
        let over = r.hover_pos();
        if let Some(p) = over {
            let (wheel, pinch, shift) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers.shift));
            let turn = if wheel.y != 0.0 { wheel.y } else { wheel.x };
            let k = (-(turn as f64) * 0.0022).exp() / pinch as f64;
            if (k - 1.0).abs() > 1e-6 {
                let on_y_axis = p.x < self.area.left();
                let on_x_axis = p.y > self.area.bottom();
                let c = self.at(p);
                if !on_y_axis {
                    let z = |v: f64| if self.log_x { c.0 * (v / c.0).powf(k) } else { c.0 + (v - c.0) * k };
                    let new = [z(self.x[0]), z(self.x[1])];
                    if sane(new, self.log_x) {
                        view.x = Some(new);
                    }
                }
                if !on_x_axis && !shift {
                    let z = |v: f64| c.1 + (v - c.1) * k;
                    let new = [z(self.y[0]), z(self.y[1])];
                    if sane(new, false) {
                        view.y = Some(new);
                    }
                }
            }
        }
        if free && r.dragged() {
            let d = r.drag_delta();
            if d != egui::Vec2::ZERO {
                let t = -(d.x / self.area.width()) as f64;
                let x = if self.log_x {
                    let k = (self.x[1] / self.x[0]).powf(t);
                    [self.x[0] * k, self.x[1] * k]
                } else {
                    let k = (self.x[1] - self.x[0]) * t;
                    [self.x[0] + k, self.x[1] + k]
                };
                let k = (d.y / self.area.height()) as f64 * (self.y[1] - self.y[0]);
                if sane(x, self.log_x) {
                    *view = View { x: Some(x), y: Some([self.y[0] + k, self.y[1] + k]) };
                }
            }
        }
    }
}

fn sane(r: [f64; 2], log: bool) -> bool {
    let size = r[0].abs().max(r[1].abs());
    r.iter().all(|x| x.is_finite() && x.abs() < 1e15)
        && if log { r[0] > 1e-12 && r[1] / r[0] > 1.05 } else { r[1] - r[0] > size * 1e-7 && r[1] - r[0] > 1e-14 }
}

/// Value of a line at a place between two samples.
pub fn sample_at(xs: &[f64], ys: &[f64], x: f64) -> Option<f64> {
    let n = xs.len().min(ys.len());
    if n == 0 || x < xs[0] || x > xs[n - 1] {
        return None;
    }
    let i = xs[..n].partition_point(|v| *v <= x).clamp(1, n.max(2) - 1).min(n - 1);
    if i == 0 {
        return Some(ys[0]);
    }
    let (a, b) = (xs[i - 1], xs[i]);
    let t = if b > a { ((x - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
    Some(ys[i - 1] + (ys[i] - ys[i - 1]) * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_short() {
        assert_eq!(tick_text(0.30000000000000004, 0.1), "0.3");
        assert_eq!(tick_text(-40.0, 20.0), "−40");
        assert_eq!(tick_text(1e-12, 0.5), "0.0");
        assert_eq!(nice_step(10.0, 5.0), 2.0);
        assert_eq!(nice_step(0.7, 5.0), 0.2);
    }

    #[test]
    fn values_between_samples() {
        let (x, y) = ([0.0, 1.0, 2.0], [0.0, 10.0, 0.0]);
        assert_eq!(sample_at(&x, &y, 0.5), Some(5.0));
        assert_eq!(sample_at(&x, &y, 2.0), Some(0.0));
        assert_eq!(sample_at(&x, &y, 2.1), None);
        assert_eq!(sample_at(&[], &[], 0.0), None);
    }

    #[test]
    fn flat_data_still_gets_a_range() {
        assert_eq!(pad(2.0, 2.0, 0.1), [1.0, 3.0]);
        assert_eq!(pad(0.0, 0.0, 0.1), [-1.0, 1.0]);
        assert_eq!(pad(f64::INFINITY, f64::NEG_INFINITY, 0.1), [-1.0, 1.0]);
    }
}
