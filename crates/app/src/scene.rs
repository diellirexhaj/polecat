//! The machine as a moving drawing, so that everybody sees what the curves mean.

use crate::kit::{self, Icon, explain, icon};
use crate::plot::{bounds, sample_at};
use crate::state::{State, Step};
use crate::theme::{Role, fade, medium, mono, pal, text};
use egui::{Align2, Color32, CornerRadius, Id, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use polecat_core::advice::duration;
use polecat_core::sim::Trace;
use polecat_core::tf::tidy_digits;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Values of one moment, and the ranges they move in.
struct Now {
    y: f64,
    r: f64,
    u: f64,
    /// Integral of the output, for things that turn or drive.
    way: f64,
    low: f64,
    high: f64,
    /// Largest value the actuator can give.
    most: f64,
    t: f64,
}

pub fn show(ui: &mut Ui, s: &mut State, rect: Rect, id: Id) {
    let p = pal();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.plot);
    let trace = s.a.now.real.as_ref().filter(|t| s.set.show_real || t.diverged).or(s.a.now.ideal.as_ref());
    let Some(trace) = trace.cloned() else {
        return crate::charts::empty(ui, rect, "Nothing moves", "This design cannot be simulated. The Advisor on the right says why.");
    };
    let end = trace.t.last().copied().unwrap_or(1.0).max(1e-9);
    // Slow motion for fast machines, time lapse for slow ones.
    let length = end.clamp(3.0, 9.0);
    let foot = Rect::from_min_max(pos2(rect.left() + 8.0, rect.bottom() - 26.0), pos2(rect.right() - 8.0, rect.bottom() - 4.0));

    let (dt, visible) = ui.input(|i| (i.stable_dt.min(0.1) as f64, i.focused || !i.raw.focused));
    let guided = s.cursor.time;
    if guided.is_none() && s.play && visible {
        s.play_at += dt * end / length;
        // A short rest at the end before it starts again.
        if s.play_at > end * 1.12 {
            s.play_at = 0.0;
        }
        ui.ctx().request_repaint();
    }
    let t = guided.unwrap_or(s.play_at).clamp(0.0, end);
    let at = |v: &[f64]| sample_at(&trace.t, v, t).or(v.last().copied()).unwrap_or(0.0);
    let (lo, hi) = bounds(trace.y.iter().chain(&trace.r).chain([&0.0]));
    let limits = s.project.reality;
    let now = Now {
        y: at(&trace.y),
        r: at(&trace.r),
        u: at(&trace.u),
        way: integral(&trace, t),
        low: lo,
        high: if hi > lo { hi } else { lo + 1.0 },
        most: if limits.limits_on { limits.u_max.abs().max(limits.u_min.abs()) } else { bounds(&trace.u).1.abs().max(1e-9) },
        t,
    };

    // Playing and scrubbing.
    let button = Rect::from_min_size(foot.min, vec2(24.0, 22.0));
    ui.scope_builder(egui::UiBuilder::new().id_salt(id.with("play")).max_rect(button), |ui| {
        let (i, n) = if s.play { (Icon::Pause, "Pause") } else { (Icon::Play, "Play") };
        if icon(ui, i, n, "The machine repeats the test. Fast machines are shown in slow motion, slow ones in time lapse.").clicked() {
            s.play = !s.play;
        }
    });
    let speed = length / end;
    let label = if speed > 1.05 { format!("{}× slower", tidy_digits(speed, 2)) } else if speed < 0.95 { format!("{}× faster", tidy_digits(1.0 / speed, 2)) } else { "real time".into() };
    let g = ui.painter().layout_no_wrap(label, text(11.0), p.ink3);
    let bar = Rect::from_min_max(pos2(button.right() + 6.0, foot.top()), pos2(foot.right() - g.size().x - 10.0, foot.bottom()));
    ui.painter().galley(pos2(foot.right() - g.size().x, foot.center().y - g.size().y / 2.0), g, p.ink3);
    let r = ui.interact(bar, id.with("scrub"), Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::slider(true, t, "Time"));
    explain(&r, "Pull to move through the test.");
    if (r.dragged() || r.clicked())
        && let Some(q) = r.interact_pointer_pos()
    {
        s.play_at = ((q.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64 * end;
        s.play = false;
    }
    let x = bar.left() + bar.width() * (t / end) as f32;
    ui.painter().hline(bar.x_range(), bar.center().y, Stroke::new(2.0, p.line));
    ui.painter().hline(bar.left()..=x, bar.center().y, Stroke::new(2.0, p.ink2));
    ui.painter().rect_filled(Rect::from_center_size(pos2(x, bar.center().y), vec2(4.0, 12.0)), CornerRadius::same(1), p.ink);

    // Numbers.
    let sig = s.project.source.signals();
    let w = |x: f64, unit: &str| format!("{} {unit}", tidy_digits(x, 3));
    let rows = [
        ("Time".to_string(), duration(t), None),
        ("Wanted".into(), w(now.r, &sig.output_unit), Some(p.ink2)),
        (sig.output.clone(), w(now.y, &sig.output_unit), Some(Role::Real.color())),
        (sig.input.clone(), w(now.u, &sig.input_unit), None),
    ];
    let mut y = rect.top() + 8.0;
    let mut stage = Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 14.0), pos2(rect.right() - 12.0, foot.top() - 6.0));
    let wide = rows.iter().map(|r| ui.painter().layout_no_wrap(kit::short(&r.0, 18), text(11.0), p.ink3).size().x).fold(0.0, f32::max);
    let taken = 38.0 + wide + rows.iter().map(|r| ui.painter().layout_no_wrap(r.1.clone(), mono(11.0), p.ink).size().x).fold(64.0, f32::max);
    // Where the drawing would lie under the numbers it moves aside, and without room for both it goes first.
    let low = stage.height() < 230.0;
    let beside = rect.width() - taken > 170.0;
    if low && beside {
        stage.min.x = rect.left() + taken + 8.0;
    }
    for (name, value, c) in rows.into_iter().filter(|_| if low { beside } else { rect.width() > 240.0 }) {
        if let Some(c) = c {
            ui.painter().hline(rect.left() + 10.0..=rect.left() + 18.0, y + 7.0, Stroke::new(2.5, c));
        }
        ui.painter().text(pos2(rect.left() + 24.0, y), Align2::LEFT_TOP, kit::short(&name, 18), text(11.0), p.ink3);
        ui.painter().text(pos2(rect.left() + 38.0 + wide, y), Align2::LEFT_TOP, value, mono(11.0), p.ink);
        y += 16.0;
    }

    let painter = ui.painter_at(rect);
    let art = Art { p: &painter, k: (stage.width().min(stage.height() * 1.6) / 340.0).clamp(0.45, 2.2), c: stage.center() + vec2(0.0, 8.0), area: stage };
    let id = s.project.source.kind().map_or("", |m| m.id);
    art.machine(id, &now);
    if trace.diverged {
        painter.text(stage.center_bottom() - vec2(0.0, 4.0), Align2::CENTER_BOTTOM, "out of control", medium(12.0), p.bad);
    } else if s.set.step == Step::Machine && s.tuning.busy() {
        painter.text(stage.center_bottom() - vec2(0.0, 4.0), Align2::CENTER_BOTTOM, "finding a first controller", text(11.0), p.ink3);
    }
}

fn integral(t: &Trace, until: f64) -> f64 {
    let n = t.t.partition_point(|x| *x <= until);
    if n < 2 {
        return 0.0;
    }
    let dt = t.t[1] - t.t[0];
    t.y[..n].iter().filter(|y| y.is_finite()).sum::<f64>() * dt
}

struct Art<'a> {
    p: &'a Painter,
    /// Size of one drawing unit.
    k: f32,
    c: Pos2,
    area: Rect,
}

fn turn(v: Vec2, a: f32) -> Vec2 {
    let (s, c) = a.sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

impl Art<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.c + vec2(x, y) * self.k
    }
    fn ink(&self) -> Stroke {
        Stroke::new(1.6, pal().ink2)
    }
    fn thin(&self) -> Stroke {
        Stroke::new(1.0, pal().ink3)
    }
    /// The part that is controlled.
    fn hot(&self) -> Color32 {
        Role::Real.color()
    }
    fn body(&self) -> Color32 {
        pal().field
    }
    fn dash(&self, a: Pos2, b: Pos2) {
        self.p.extend(Shape::dashed_line(&[a, b], Stroke::new(1.4, pal().ink2), 5.0, 4.0));
    }
    fn block(&self, r: Rect, fill: Color32) {
        self.p.rect(r, CornerRadius::same(2), fill, self.ink(), StrokeKind::Inside);
    }
    fn poly(&self, points: &[Vec2], at: Pos2, angle: f32, fill: Color32) {
        let v: Vec<Pos2> = points.iter().map(|q| at + turn(*q * self.k, angle)).collect();
        self.p.add(Shape::convex_polygon(v, fill, self.ink()));
    }
    fn ground(&self, x0: f32, x1: f32, y: f32) {
        self.p.line_segment([self.at(x0, y), self.at(x1, y)], self.ink());
        let mut x = x0 + 6.0;
        while x < x1 {
            self.p.line_segment([self.at(x, y), self.at(x - 6.0, y + 7.0)], self.thin());
            x += 11.0;
        }
    }
    fn arrow(&self, from: Pos2, v: Vec2) {
        if v.length() < 3.0 {
            return;
        }
        let c = pal().ink;
        let d = v.normalized();
        let tip = from + v;
        self.p.line_segment([from, tip - d * 5.0], Stroke::new(2.0, c));
        let side = vec2(-d.y, d.x) * 4.0;
        self.p.add(Shape::convex_polygon(vec![tip, tip - d * 9.0 + side, tip - d * 9.0 - side], c, Stroke::NONE));
    }
    /// Bent arrow for torques, positive counterclockwise.
    fn twist(&self, c: Pos2, r: f32, part: f32) {
        if part.abs() < 0.03 {
            return;
        }
        let a1 = -FRAC_PI_2 - part.clamp(-1.0, 1.0) * 1.9;
        let pts: Vec<Pos2> = (0..=20)
            .map(|i| {
                let a = -FRAC_PI_2 + (a1 + FRAC_PI_2) * i as f32 / 20.0;
                c + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        let tip = pts[20];
        let d = (pts[20] - pts[17]).normalized();
        let side = vec2(-d.y, d.x) * 4.0;
        self.p.line(pts, Stroke::new(2.0, pal().ink));
        self.p.add(Shape::convex_polygon(vec![tip + d * 6.0, tip + side, tip - side], pal().ink, Stroke::NONE));
    }
    fn spring(&self, a: Pos2, b: Pos2, turns: usize, size: f32) {
        let d = b - a;
        let n = vec2(-d.y, d.x).normalized() * size * self.k;
        let mut v = vec![a, a + d * 0.08];
        for i in 0..turns * 2 {
            let t = 0.08 + 0.84 * (i as f32 + 0.5) / (turns * 2) as f32;
            v.push(a + d * t + if i % 2 == 0 { n } else { -n });
        }
        v.extend([a + d * 0.92, b]);
        self.p.line(v, self.ink());
    }
    fn wheel(&self, c: Pos2, r: f32, angle: f32, spokes: usize) {
        self.p.circle(c, r, self.body(), self.ink());
        for i in 0..spokes {
            let a = angle + TAU * i as f32 / spokes as f32;
            self.p.line_segment([c, c + vec2(a.cos(), -a.sin()) * r], if i == 0 { Stroke::new(2.4, self.hot()) } else { self.thin() });
        }
        self.p.circle_filled(c, 3.0 * self.k, pal().ink2);
    }
    /// Scale beside a machine: how far the output is between its smallest and largest value.
    fn gauge(&self, r: Rect, n: &Now) {
        let part = |x: f64| ((x - n.low) / (n.high - n.low)).clamp(-0.05, 1.05) as f32;
        let y = |x: f64| r.bottom() - r.height() * part(x);
        self.p.rect(r, CornerRadius::same(2), self.body(), self.thin(), StrokeKind::Outside);
        let zero = y(0.0f64.clamp(n.low, n.high));
        self.p.rect_filled(Rect::from_two_pos(pos2(r.left() + 2.0, zero), pos2(r.right() - 2.0, y(n.y))), CornerRadius::ZERO, self.hot());
        self.dash(pos2(r.left() - 7.0, y(n.r)), pos2(r.right() + 7.0, y(n.r)));
    }

    fn machine(&self, id: &str, n: &Now) {
        let part = |x: f64| ((x - n.low) / (n.high - n.low)) as f32;
        let force = (n.u / n.most.max(1e-12)).clamp(-1.0, 1.0) as f32;
        let p = pal();
        match id {
            "dc-speed" | "flexible-shaft" => {
                let motor = Rect::from_center_size(self.at(-88.0, 0.0), vec2(74.0, 62.0) * self.k);
                self.block(motor, self.body());
                for i in 0..5 {
                    let x = motor.left() + motor.width() * (0.18 + 0.16 * i as f32);
                    self.p.vline(x, motor.top() + 6.0..=motor.bottom() - 6.0, self.thin());
                }
                let end = if id == "dc-speed" { 50.0 } else { 78.0 };
                self.p.rect(Rect::from_min_max(self.at(-51.0, -4.0), self.at(end, 4.0)), CornerRadius::ZERO, self.body(), self.ink(), StrokeKind::Middle);
                let a = (n.way % std::f64::consts::TAU) as f32;
                if id == "flexible-shaft" {
                    self.wheel(self.at(-18.0, 0.0), 26.0 * self.k, a, 4);
                    for i in 0..6 {
                        let x = 14.0 + 7.0 * i as f32;
                        self.p.line_segment([self.at(x, -4.0), self.at(x + 5.0, 4.0)], self.thin());
                    }
                    self.wheel(self.at(86.0, 0.0), 40.0 * self.k, a - 0.25 * force, 6);
                } else {
                    self.wheel(self.at(66.0, 0.0), 50.0 * self.k, a, 6);
                }
                self.twist(self.at(-18.0 + if id == "dc-speed" { 84.0 } else { 0.0 }, 0.0), if id == "dc-speed" { 62.0 } else { 38.0 } * self.k, force);
                self.gauge(Rect::from_center_size(self.at(148.0, 0.0), vec2(12.0, 100.0) * self.k), n);
            }
            "dc-position" => {
                let c = self.at(10.0, 6.0);
                let r = 74.0 * self.k;
                self.p.circle(c, r, self.body(), self.ink());
                for i in 0..24 {
                    let a = TAU * i as f32 / 24.0;
                    let d = vec2(a.cos(), a.sin());
                    let long = if i % 6 == 0 { 0.86 } else { 0.93 };
                    self.p.line_segment([c + d * r * long, c + d * r], self.thin());
                }
                let d = |x: f64| vec2((x as f32).cos(), -(x as f32).sin());
                self.dash(c, c + d(n.r) * r * 1.22);
                let a = d(n.y);
                let side = vec2(-a.y, a.x) * 6.0 * self.k;
                let tip = c + a * r * 1.12;
                self.p.add(Shape::convex_polygon(vec![c + side, tip + side * 0.45, tip - side * 0.45, c - side], self.hot(), Stroke::NONE));
                self.p.circle(c, 13.0 * self.k, self.body(), self.ink());
                self.p.circle_filled(c, 3.0, p.ink2);
                self.twist(c, r * 0.5, force);
            }
            "belt-axis" => {
                let (l, r) = (-120.0, 120.0);
                let x = |v: f64| -92.0 + 184.0 * part(v);
                self.p.line_segment([self.at(l, -15.0), self.at(r, -15.0)], self.ink());
                self.p.line_segment([self.at(l, 15.0), self.at(r, 15.0)], self.ink());
                let a = -(part(n.y) * 184.0 / 15.0);
                self.wheel(self.at(l, 0.0), 15.0 * self.k, a, 4);
                self.wheel(self.at(r, 0.0), 15.0 * self.k, a, 4);
                self.p.line_segment([self.at(l - 6.0, 36.0), self.at(r + 6.0, 36.0)], self.thin());
                let c = self.at(x(n.y), -22.0);
                let car = Rect::from_center_size(c, vec2(44.0, 24.0) * self.k);
                self.p.rect(car, CornerRadius::same(2), self.hot(), Stroke::NONE, StrokeKind::Inside);
                self.dash(self.at(x(n.r), -58.0), self.at(x(n.r), 36.0));
                self.arrow(self.at(x(n.y), -46.0), vec2(force * 62.0 * self.k, 0.0));
            }
            "mass-spring" => {
                let x = |v: f64| -10.0 + 90.0 * part(v);
                self.p.line_segment([self.at(-130.0, -46.0), self.at(-130.0, 32.0)], Stroke::new(3.0, p.ink2));
                self.ground(-130.0, 138.0, 32.0);
                let left = x(n.y);
                self.spring(self.at(-130.0, -20.0), self.at(left, -20.0), 8, 9.0);
                self.p.line_segment([self.at(-130.0, 10.0), self.at(left - 34.0, 10.0)], self.ink());
                self.p.line_segment([self.at(left - 34.0, 4.0), self.at(left - 34.0, 16.0)], self.ink());
                let pot = Rect::from_min_max(self.at(left - 48.0, 2.0), self.at(left - 18.0, 18.0));
                self.p.rect_stroke(pot, CornerRadius::ZERO, self.thin(), StrokeKind::Middle);
                self.p.line_segment([self.at(left - 18.0, 10.0), self.at(left, 10.0)], self.ink());
                self.p.rect_filled(Rect::from_min_max(self.at(left, -40.0), self.at(left + 52.0, 31.0)), CornerRadius::same(2), self.hot());
                self.dash(self.at(x(n.r), -62.0), self.at(x(n.r), 32.0));
                self.arrow(self.at(left + 26.0, -52.0), vec2(force * 60.0 * self.k, 0.0));
            }
            "pendulum-up" | "arm" => {
                let up = id == "pendulum-up";
                let c = if up { self.at(10.0, 62.0) } else { self.at(10.0, -62.0) };
                let len = 118.0 * self.k;
                // Zero is upright here, and hanging down there.
                let d = |deg: f64| {
                    let a = (deg as f32).to_radians();
                    if up { vec2(a.sin(), -a.cos()) } else { vec2(a.sin(), a.cos()) }
                };
                if up {
                    self.ground(-80.0, 100.0, 74.0);
                } else {
                    self.p.line_segment([self.at(-70.0, -74.0), self.at(90.0, -74.0)], Stroke::new(3.0, p.ink2));
                }
                self.dash(c, c + d(n.r) * len * 1.16);
                let tip = c + d(n.y) * len;
                self.p.line_segment([c, tip], Stroke::new(5.0 * self.k, p.ink2));
                self.p.circle_filled(tip, 15.0 * self.k, self.hot());
                self.p.circle(c, 10.0 * self.k, self.body(), self.ink());
                self.twist(c, 30.0 * self.k, -force);
            }
            "ball-beam" => {
                // The beam turns by the input. Three times as much as real, or nobody would see it.
                let a = -(n.u as f32 * 1.6).to_radians().clamp(-0.5, 0.5);
                let c = self.at(0.0, 26.0);
                let dir = vec2(a.cos(), a.sin());
                let up = vec2(dir.y, -dir.x);
                let half = 138.0 * self.k;
                self.p.line_segment([c - dir * half, c + dir * half], Stroke::new(5.0 * self.k, p.ink2));
                self.poly(&[vec2(0.0, 4.0), vec2(20.0, 44.0), vec2(-20.0, 44.0)], c, 0.0, self.body());
                let x = |v: f64| -80.0 + 190.0 * part(v);
                let r = 14.0 * self.k;
                let ball = c + dir * x(n.y) * self.k + up * (r + 2.5 * self.k);
                self.p.circle_filled(ball, r, self.hot());
                let spin = x(n.y) / 14.0;
                self.p.line_segment([ball, ball + vec2(spin.sin(), -spin.cos()) * r * 0.8], Stroke::new(1.6, p.plot));
                let w = c + dir * x(n.r) * self.k;
                self.dash(w + up * 48.0 * self.k, w);
            }
            "maglev" => {
                let coil = Rect::from_center_size(self.at(0.0, -58.0), vec2(70.0, 40.0) * self.k);
                self.block(coil, self.body());
                for i in 0..6 {
                    let y = coil.top() + coil.height() * (i as f32 + 0.5) / 6.0;
                    self.p.hline(coil.left() - 6.0..=coil.right() + 6.0, y, Stroke::new(3.0, fade(p.ink2, 0.35 + 0.65 * (0.5 + 0.5 * force))));
                }
                let y = |v: f64| 38.0 - 34.0 * part(v);
                let c = self.at(0.0, y(n.y));
                for i in [-1.0f32, 0.0, 1.0] {
                    self.dash(self.at(i * 15.0, -36.0), c + vec2(i * 13.0, -20.0) * self.k);
                }
                self.p.circle_filled(c, 20.0 * self.k, self.hot());
                self.dash(self.at(-66.0, y(n.r)), self.at(66.0, y(n.r)));
                self.ground(-70.0, 70.0, 78.0);
            }
            "drone-height" | "drone-roll" => {
                let roll = id == "drone-roll";
                let y = if roll { 0.0 } else { 46.0 - 92.0 * part(n.y) };
                let a = if roll { -(n.y as f32).to_radians() } else { 0.0 };
                let c = self.at(10.0, y);
                if roll {
                    let d = -(n.r as f32).to_radians();
                    let v = vec2(d.cos(), d.sin()) * 118.0 * self.k;
                    self.dash(c - v, c + v);
                } else {
                    self.ground(-120.0, 130.0, 72.0);
                    let r = 46.0 - 92.0 * part(n.r);
                    self.dash(self.at(-110.0, r), self.at(125.0, r));
                }
                let arm = turn(vec2(84.0, 0.0) * self.k, a);
                let up = turn(vec2(0.0, -14.0) * self.k, a);
                self.p.line_segment([c - arm, c + arm], Stroke::new(4.0 * self.k, p.ink2));
                self.poly(&[vec2(-24.0, -9.0), vec2(24.0, -9.0), vec2(17.0, 12.0), vec2(-17.0, 12.0)], c, a, self.hot());
                for side in [-1.0f32, 1.0] {
                    let hub = c + arm * side + up;
                    self.p.line_segment([c + arm * side, hub], self.ink());
                    let blade = (n.t as f32 * 60.0 + side).cos().abs() * 26.0 + 10.0;
                    let v = turn(vec2(blade, 0.0) * self.k, a);
                    self.p.line_segment([hub - v, hub + v], Stroke::new(2.2, p.ink));
                    let f = if roll { -side * force } else { force };
                    self.arrow(hub + turn(vec2(0.0, -6.0), a), turn(vec2(0.0, -f * 34.0 * self.k), a));
                }
            }
            "cruise" => {
                self.p.line_segment([self.at(-160.0, 44.0), self.at(160.0, 44.0)], self.ink());
                let m = (n.way / 3.6 * 12.0) as f32;
                for i in 0..9 {
                    let x = (i as f32 * 44.0 - m).rem_euclid(396.0) - 198.0;
                    let (a, b) = (x.max(-160.0), (x + 22.0).min(160.0));
                    if b > a {
                        self.p.line_segment([self.at(a, 54.0), self.at(b, 54.0)], Stroke::new(2.0, p.ink3));
                    }
                }
                let v = [(-76.0, 26.0), (-76.0, 2.0), (-48.0, -4.0), (-28.0, -26.0), (26.0, -26.0), (48.0, -4.0), (76.0, 4.0), (76.0, 26.0)];
                self.p.add(Shape::Path(egui::epaint::PathShape {
                    points: v.iter().map(|q| self.at(q.0, q.1)).collect(),
                    closed: true,
                    fill: self.hot(),
                    stroke: Stroke::NONE.into(),
                }));
                for x in [-44.0, 46.0] {
                    self.wheel(self.at(x, 29.0), 14.0 * self.k, -m / 14.0, 3);
                }
                self.arrow(self.at(82.0, 14.0), vec2(force * 60.0 * self.k, 0.0));
                self.gauge(Rect::from_center_size(self.at(146.0, -18.0), vec2(11.0, 76.0) * self.k), n);
            }
            "hotend" => {
                let block = Rect::from_center_size(self.at(-10.0, 4.0), vec2(96.0, 54.0) * self.k);
                self.block(block, self.body());
                self.p.rect_filled(block.shrink(2.0), CornerRadius::same(1), fade(self.hot(), part(n.y).clamp(0.0, 1.0) * 0.9));
                for i in 0..5 {
                    let y = -60.0 + 7.0 * i as f32;
                    self.p.line_segment([self.at(-38.0, y), self.at(18.0, y)], self.ink());
                }
                self.poly(&[vec2(-14.0, 32.0), vec2(14.0, 32.0), vec2(4.0, 48.0), vec2(-4.0, 48.0)], self.at(-10.0, 0.0), 0.0, self.body());
                // Glowing wire of the heater.
                let v: Vec<Pos2> = (0..=40).map(|i| self.at(-50.0 + 80.0 * i as f32 / 40.0, 4.0 + 9.0 * (i as f32 * 0.95).sin())).collect();
                self.p.line(v, Stroke::new(2.4, p.ink.gamma_multiply(0.25 + 0.75 * force.max(0.0))));
                self.gauge(Rect::from_center_size(self.at(96.0, 0.0), vec2(14.0, 110.0) * self.k), n);
            }
            "tank" => {
                let r = Rect::from_min_max(self.at(-62.0, -44.0), self.at(62.0, 62.0));
                let y = |v: f64| r.bottom() - r.height() * (0.08 + 0.72 * part(v).clamp(-0.1, 1.2));
                self.p.rect_filled(Rect::from_min_max(pos2(r.left(), y(n.y)), r.max), CornerRadius::ZERO, self.hot());
                let s = Stroke::new(2.6, p.ink2);
                self.p.line(vec![r.left_top(), r.left_bottom(), r.right_bottom(), r.right_top()], s);
                self.p.line_segment([self.at(-96.0, -64.0), self.at(-26.0, -64.0)], Stroke::new(7.0 * self.k, p.ink3));
                let wide = 7.0 * force.max(0.0) * self.k;
                if wide > 0.4 {
                    self.p.line_segment([self.at(-28.0, -60.0), pos2(self.at(-28.0, 0.0).x, y(n.y))], Stroke::new(wide, self.hot()));
                }
                self.p.line_segment([self.at(62.0, 54.0), self.at(92.0, 54.0)], Stroke::new(6.0 * self.k, p.ink3));
                self.dash(pos2(r.left() - 12.0, y(n.r)), pos2(r.right() + 12.0, y(n.r)));
            }
            "buck" => {
                let (top, low) = (-34.0, 44.0);
                let l = |a: (f32, f32), b: (f32, f32)| self.p.line_segment([self.at(a.0, a.1), self.at(b.0, b.1)], self.ink());
                l((-130.0, top), (-92.0, top));
                l((-130.0, low), (100.0, low));
                l((-130.0, top), (-130.0, -2.0));
                l((-130.0, 12.0), (-130.0, low));
                l((-142.0, -2.0), (-118.0, -2.0));
                l((-137.0, 12.0), (-123.0, 12.0));
                // The switch closes for the part of the time that the controller wants.
                let on = (n.t * 4e4).fract() < 0.24 + 0.01 * n.u;
                l((-92.0, top), if on { (-62.0, top) } else { (-66.0, top - 16.0) });
                l((-62.0, top), (-44.0, top));
                for i in 0..4 {
                    let c = self.at(-34.0 + 20.0 * i as f32, top);
                    let v: Vec<Pos2> = (0..=12).map(|j| c + vec2(-(PI * j as f32 / 12.0).cos(), -(PI * j as f32 / 12.0).sin()) * 10.0 * self.k).collect();
                    self.p.line(v, self.ink());
                }
                l((36.0, top), (100.0, top));
                l((58.0, top), (58.0, 0.0));
                l((46.0, 0.0), (70.0, 0.0));
                l((46.0, 8.0), (70.0, 8.0));
                l((58.0, 8.0), (58.0, low));
                l((-53.0, top), (-53.0, 0.0));
                l((-53.0, 14.0), (-53.0, low));
                self.poly(&[vec2(-9.0, 14.0), vec2(9.0, 14.0), vec2(0.0, 0.0)], self.at(-53.0, 0.0), 0.0, self.body());
                l((-62.0, 0.0), (-44.0, 0.0));
                l((100.0, top), (100.0, -14.0));
                l((100.0, 24.0), (100.0, low));
                self.block(Rect::from_min_max(self.at(92.0, -14.0), self.at(108.0, 24.0)), self.body());
                self.gauge(Rect::from_center_size(self.at(144.0, 4.0), vec2(11.0, 80.0) * self.k), n);
            }
            _ => {
                // A model without a picture: a pointer instrument.
                let c = self.at(0.0, 44.0);
                let r = (92.0 * self.k).min(self.area.width() * 0.4);
                let dir = |v: f64| {
                    let a = PI * (1.0 - (0.08 + 0.84 * part(v).clamp(-0.06, 1.06)));
                    vec2(a.cos(), -a.sin())
                };
                let arc: Vec<Pos2> = (0..=48).map(|i| PI * i as f32 / 48.0).map(|a| c + vec2(a.cos(), -a.sin()) * r).collect();
                self.p.line(arc, self.ink());
                for i in 0..=10 {
                    let v = n.low + (n.high - n.low) * i as f64 / 10.0;
                    let d = dir(v);
                    self.p.line_segment([c + d * r * if i % 5 == 0 { 0.88 } else { 0.93 }, c + d * r], self.thin());
                    if i % 5 == 0 {
                        self.p.text(c + d * r * 1.13, Align2::CENTER_CENTER, tidy_digits(v, 2), mono(10.0), p.ink3);
                    }
                }
                let w = dir(n.r);
                self.dash(c + w * r * 0.72, c + w * r * 1.04);
                self.p.line_segment([c, c + dir(n.y) * r * 0.86], Stroke::new(3.4 * self.k, self.hot()));
                self.p.circle(c, 7.0 * self.k, self.body(), self.ink());
                let bar = Rect::from_center_size(self.at(0.0, 68.0), vec2(150.0, 7.0) * self.k);
                self.p.rect_stroke(bar, CornerRadius::ZERO, self.thin(), StrokeKind::Outside);
                let x = bar.center().x + bar.width() / 2.0 * force;
                self.p.rect_filled(Rect::from_two_pos(pos2(bar.center().x, bar.top()), pos2(x, bar.bottom())), CornerRadius::ZERO, p.ink2);
            }
        }
    }
}
