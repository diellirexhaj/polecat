//! The window: menus, the five steps, the panels around the charts, shortcuts.

use crate::kit::{self, Icon, Mark, draw_mark, explain, icon, take_explanation};
use crate::learn::LESSONS;
use crate::state::{Arrange, Chart, Settings, State, Step, Tab};
use crate::theme::{self, Look, medium, mono, pal, text};
use crate::{board, charts, dock, files, panels, report, side};
use egui::{Align, Align2, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, Panel, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use polecat_core::advice::duration;
use polecat_core::plants::MACHINES;
use polecat_core::project::Project;
use polecat_core::tf::tidy_digits;

pub struct App {
    pub s: State,
    look: Option<(Look, f32)>,
    palette: Option<Search>,
    about: bool,
    keys: bool,
    welcome: bool,
    hint: Option<(String, f64)>,
    pub shot: Option<crate::shot::Shot>,
    title: String,
    /// Where the charts are.
    middle: Rect,
    /// Goes on while the window is hidden, unlike the time of the interface. Tests bring their own time.
    clock: Option<web_time::Instant>,
    /// Panels that a small window has closed. They come back with the room for them.
    folded: [bool; 2],
    small: Option<[bool; 2]>,
}

#[derive(Default)]
struct Search {
    text: String,
    at: usize,
    fresh: bool,
}

const SETTINGS: &str = "settings";
const PROJECT: &str = "project";
const FILE: &str = "file";
const SIGN: &str = "sign";
const LOOSE: &str = "loose";

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        let read = |k: &str| cc.storage.and_then(|s| s.get_string(k));
        let set: Settings = read(SETTINGS).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let old = read(PROJECT).and_then(|t| Project::from_json(&t).ok());
        let known = old.is_some();
        let mut app = App::with(&cc.egui_ctx, old, set);
        app.clock = Some(web_time::Instant::now());
        // Without its project the name of the file is dangerous: saving would replace it.
        if known {
            app.s.place.loose = read(LOOSE).is_some_and(|t| t == "yes");
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(f) = read(FILE).filter(|f| !f.is_empty()) {
                let sign = read(SIGN).and_then(|t| t.parse().ok()).unwrap_or(0);
                files::find_again(&cc.egui_ctx, &mut app.s, f, sign);
            }
        }
        app
    }

    fn now(&self, ctx: &egui::Context) -> f64 {
        self.clock.map_or_else(|| ctx.input(|i| i.time), |c| c.elapsed().as_secs_f64())
    }

    /// In a small window the charts need the room more than the advisor and the signal path.
    fn fold(&mut self, size: egui::Vec2) {
        let small = [size.x < 1100.0, size.y < 700.0];
        let before = self.small.replace(small);
        let panels = [&mut self.s.set.right, &mut self.s.set.path];
        for (i, open) in panels.into_iter().enumerate() {
            if small[i] && before.is_none_or(|b| !b[i]) && *open {
                (*open, self.folded[i]) = (false, true);
            } else if !small[i] && std::mem::take(&mut self.folded[i]) {
                *open = true;
            }
        }
    }

    pub fn with(ctx: &egui::Context, project: Option<Project>, set: Settings) -> App {
        ctx.set_fonts(theme::fonts());
        theme::apply(ctx, set.look);
        let first = project.is_none();
        let welcome = set.welcome && first;
        let mut s = State::new(project.unwrap_or_default(), set);
        s.origin = crate::state::Origin::of(&s.project);
        if first {
            // Something that already works says more than an empty screen.
            s.first_tune = true;
            s.tune(ctx);
        }
        App { s, look: None, palette: None, about: false, keys: false, welcome, hint: None, shot: None, title: String::new(), middle: Rect::NOTHING, clock: None, folded: [false; 2], small: None }
    }

    /// One frame. Separate from [`eframe::App`], so that tests can call it without a window.
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let want = (self.s.set.look, self.s.set.size);
        if self.look != Some(want) {
            theme::apply(&ctx, want.0);
            ctx.set_zoom_factor(want.1);
            self.look = Some(want);
        }
        files::drop(&ctx, &mut self.s);
        self.keyboard(&ctx);
        let now = self.now(&ctx);
        board::poll(&ctx, &mut self.s, now);
        self.fold(ui.max_rect().size());
        self.s.refresh(&ctx);
        let busy = ctx.input(|i| i.pointer.any_down());
        if self.s.tune_soon && !ctx.text_edit_focused() {
            self.s.tune_soon = false;
            self.s.tune(&ctx);
        }
        self.s.keep_tables_fresh(&ctx, busy);
        side::watch(&ctx, &mut self.s);

        let p = pal();
        let bar = Frame::new().fill(p.bar).inner_margin(Margin::symmetric(8, 0));
        Panel::top("menu").exact_size(29.0).resizable(false).show_separator_line(false).frame(bar).show(ui, |ui| self.menu(ui));
        Panel::top("steps").exact_size(46.0).resizable(false).frame(Frame::new().fill(p.panel)).show(ui, |ui| self.steps(ui));
        Panel::bottom("status").exact_size(23.0).resizable(false).frame(bar).show(ui, |ui| self.status(ui));
        let plain = Frame::new().fill(p.panel);
        if self.s.set.bottom {
            Panel::bottom("tables").default_size(196.0).size_range(90.0..=520.0).frame(plain).show(ui, |ui| {
                // Keeps its height, also with a short table in it.
                kit::held(ui, "tables", |ui| dock::show(ui, &mut self.s));
            });
        }
        if self.s.set.left {
            let f = plain.inner_margin(Margin { left: 12, right: 6, top: 0, bottom: 0 });
            Panel::left("controls").default_size(308.0).size_range(250.0..=460.0).frame(f).show(ui, |ui| {
                kit::held(ui, "controls", |ui| {
                    egui::ScrollArea::vertical().id_salt(self.s.set.step as u8).auto_shrink(false).show(ui, |ui| {
                        ui.set_width(ui.available_width() - 8.0);
                        panels::show(ui, &mut self.s);
                    });
                });
            });
        }
        if self.s.set.right {
            let f = plain.inner_margin(Margin { left: 10, right: 6, top: 0, bottom: 0 });
            Panel::right("advisor").default_size(268.0).size_range(220.0..=460.0).frame(f).show(ui, |ui| {
                kit::held(ui, "advisor", |ui| side::show(ui, &mut self.s));
            });
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if self.s.set.path {
                self.path(ui);
            }
            self.middle = ui.available_rect_before_wrap();
            charts::cells(ui, &mut self.s);
        });

        self.windows(&ctx);
        self.toast(&ctx);
        self.s.settle(ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused());
        let now = ctx.input(|i| i.time);
        if let Some(t) = take_explanation(&ctx) {
            self.hint = Some((t, now));
        } else if self.hint.as_ref().is_some_and(|h| now - h.1 > 0.6) {
            self.hint = None;
        }
        let title = format!("{}{} — Polecat", if self.s.changed_since_save() { "● " } else { "" }, self.s.project.name);
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    // ---- Menus ----

    fn menu(&mut self, ui: &mut Ui) {
        let p = pal();
        let full = ui.max_rect();
        logo(ui.painter(), full.left_center() + vec2(12.0, 0.0), 8.5);
        let left = Rect::from_min_max(pos2(full.left() + 28.0, full.top()), pos2(full.left() + 308.0, full.bottom()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(left).layout(Layout::left_to_right(Align::Center)), |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.spacing_mut().button_padding = vec2(8.0, 3.0);
                for m in Menu::ALL {
                    ui.menu_button(m.name(), |ui| {
                        ui.set_min_width(210.0);
                        self.entries(ui, m);
                    });
                }
            });
        });
        let rest = Rect::from_min_max(pos2(full.left() + 310.0, full.top()), full.max);
        ui.scope_builder(egui::UiBuilder::new().id_salt("right").max_rect(rest).layout(Layout::right_to_left(Align::Center)), |ui| {
            {
                ui.spacing_mut().item_spacing.x = 2.0;
                let set = &mut self.s.set;
                for (side, on, name) in [(1, &mut set.right, "Advisor"), (2, &mut set.bottom, "Tables"), (0, &mut set.left, "Controls")] {
                    if icon(ui, Icon::Panel(side), name, if *on { "Hides this panel, for more room." } else { "Shows this panel." }).clicked() {
                        *on = !*on;
                    }
                }
                ui.add_space(6.0);
                if ui.add_enabled_ui(!self.s.redo.is_empty(), |ui| icon(ui, Icon::Redo, "Redo", "Ctrl+Y")).inner.clicked() {
                    self.s.go_forward();
                }
                if ui.add_enabled_ui(!self.s.undo.is_empty(), |ui| icon(ui, Icon::Undo, "Undo", "Ctrl+Z")).inner.clicked() {
                    self.s.go_back();
                }
                ui.add_space(8.0);
                let (r, q) = ui.allocate_exact_size(vec2(210.0, 21.0), Sense::click());
                q.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Search for a command"));
                ui.painter().rect_filled(r, CornerRadius::same(3), if q.hovered() || q.has_focus() { p.hover } else { p.field });
                ui.painter().text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, "Search for anything", text(11.5), p.ink3);
                ui.painter().text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, "Ctrl K", mono(10.5), p.ink3);
                explain(&q, "Finds every command, chart, machine, lesson and word.");
                if q.clicked() {
                    self.palette = Some(Search { fresh: true, ..Default::default() });
                }
                ui.add_space(10.0);
                let mut name = self.s.project.name.clone();
                let r = ui.add(egui::TextEdit::singleline(&mut name).font(medium(12.0)).frame(Frame::NONE).align(Align2::RIGHT_CENTER).desired_width(ui.available_width().clamp(60.0, 260.0)));
                explain(&r, "Name of this project. Click to change it.");
                if r.changed() {
                    self.s.project.name = name;
                }
            }
        });
    }

    fn entries(&mut self, ui: &mut Ui, m: Menu) {
        for c in commands(&self.s).into_iter().filter(|c| c.menu == Some(m)) {
            if c.line {
                ui.separator();
            }
            let on = (c.on)(&self.s);
            let mut b = egui::Button::new(c.name.as_str()).selected(on);
            if let Some(k) = c.keys {
                b = b.shortcut_text(ui.ctx().format_shortcut(&k));
            }
            let r = ui.add_enabled((c.can)(&self.s), b);
            explain(&r, &c.help);
            if r.clicked() {
                ui.close();
                (c.run)(self, ui.ctx());
            }
        }
        if m == Menu::File && !self.s.set.recent.is_empty() {
            ui.separator();
            ui.label(RichText::new("Last opened").font(text(11.0)).color(pal().ink3));
            for f in self.s.set.recent.clone() {
                let name = f.rsplit(['/', '\\']).next().unwrap_or(&f).to_string();
                if ui.button(kit::short(&name, 40)).clicked() {
                    ui.close();
                    files::open_path(ui.ctx(), &mut self.s, &f);
                }
            }
        }
        if m == Menu::View {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Size").color(pal().ink2));
                for z in [0.85, 1.0, 1.15, 1.3, 1.5] {
                    if ui.selectable_label((self.s.set.size - z).abs() < 0.01, RichText::new(format!("{:.0} %", z * 100.0)).font(mono(10.5))).clicked() {
                        self.s.set.size = z;
                    }
                }
            });
        }
    }

    // ---- The five steps ----

    fn steps(&mut self, ui: &mut Ui) {
        let p = pal();
        let full = ui.max_rect();
        let wide = full.width() > 1180.0;
        let w = if wide { 104.0 } else { 88.0 };
        for (i, st) in Step::ALL.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(full.left() + w * i as f32, full.top()), vec2(w, full.height()));
            let q = ui.interact(r, ui.scope_id().with(("step", i)), Sense::click());
            let on = self.s.set.step == st;
            q.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, st.name()));
            if on {
                ui.painter().rect_filled(r, CornerRadius::ZERO, p.ink);
            } else if q.hovered() || q.has_focus() {
                ui.painter().rect_filled(r, CornerRadius::ZERO, p.hover);
            }
            let (a, b) = if on { (p.panel, p.panel) } else { (p.ink3, p.ink) };
            let x = if wide { 14.0 } else { 9.0 };
            ui.painter().text(r.left_center() + vec2(x, 0.0), Align2::LEFT_CENTER, format!("{}", i + 1), mono(11.0), a);
            ui.painter().text(r.left_center() + vec2(x + 14.0, 0.0), Align2::LEFT_CENTER, st.name(), if on { medium(13.0) } else { text(13.0) }, b);
            ui.painter().vline(r.right(), r.y_range(), Stroke::new(1.0, p.line));
            explain(&q, st.help());
            if q.clicked() {
                self.s.set.step = st;
            }
        }
        let rest = Rect::from_min_max(pos2(full.left() + w * 5.0, full.top()), full.max);
        self.score(ui, rest);
    }

    /// The most important numbers, always in the same place.
    fn score(&mut self, ui: &mut Ui, rect: Rect) {
        let p = pal();
        let s = &self.s;
        if s.board.stoppable() {
            let r = Rect::from_min_max(pos2(rect.right() - 190.0, rect.top() + 8.0), pos2(rect.right() - 10.0, rect.bottom() - 8.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| board::stop_button(ui, &mut self.s));
            return;
        }
        let real = s.set.show_real;
        let m = if real { &s.a.chip_margins } else { &s.a.now.margins };
        let wild = real && s.a.now.real.as_ref().is_some_and(|t| t.diverged);
        let ok = m.stable && !wild;
        let info = if real { s.a.now.real_info } else { s.a.now.ideal_info }.filter(|_| ok);
        let dash = "–".to_string();
        let deg = m.phase.map(|x| x.deg);
        let gm = m.gain_up.map(|x| x.db);
        let judge = |good: bool, fair: bool| if good { Mark::Good } else if fair { Mark::Warning } else { Mark::Bad };
        let list: Vec<(&str, String, Option<Mark>, &str)> = vec![
            ("Loop", if ok { "stable" } else { "unstable" }.into(), Some(if ok { Mark::Good } else { Mark::Bad }), "Whether the machine comes to rest with this controller."),
            ("Phase margin", deg.filter(|_| ok).map_or(dash.clone(), |x| format!("{}°", tidy_digits(x, 3))), deg.filter(|_| ok).map(|x| judge(x >= 36.0, x >= 26.0)), "How far the phase may still fall before the loop swings. 45° to 60° is a usual aim."),
            ("Gain margin", if !ok { dash.clone() } else { gm.map_or("∞".into(), |x| format!("{} dB", tidy_digits(x, 3))) }, ok.then(|| gm.map_or(Mark::Good, |x| judge(x >= 6.0, x >= 3.0))), "How much more gain the loop takes before it swings. 6 dB is a usual minimum."),
            ("Peak Ms", if ok { tidy_digits(m.ms, 3) } else { dash.clone() }, ok.then(|| judge(m.ms <= 2.0, m.ms <= 3.0)), "How much the worst frequency gets amplified. 1.2 to 2 is good."),
            ("Overshoot", info.map_or(dash.clone(), |i| format!("{} %", dock::small(i.overshoot))), info.map(|i| judge(i.overshoot <= 10.0, i.overshoot <= 30.0)), "How far the output goes past the value where it ends."),
            ("Settled after", info.and_then(|i| i.settling).map_or(dash.clone(), duration), None, "Time until the output stays within 2 % of the value where it ends."),
            ("Remaining error", info.map_or(dash, |i| format!("{} %", dock::small(i.error.abs()))), info.map(|i| judge(i.error.abs() <= 1.0, i.error.abs() <= 5.0)), "What is left between output and target at the end."),
        ];
        let each = 104.0;
        let n = ((rect.width() / each) as usize).min(list.len());
        let mut x = rect.right() - each * n as f32;
        for (name, value, mark, help) in list.into_iter().take(n) {
            let r = Rect::from_min_size(pos2(x, rect.top()), vec2(each, rect.height()));
            let q = ui.interact(r, ui.scope_id().with(("score", name)), Sense::hover());
            q.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {value}")));
            ui.painter().vline(r.left(), r.top() + 9.0..=r.bottom() - 9.0, Stroke::new(1.0, p.line));
            ui.painter().text(r.min + vec2(10.0, 7.0), Align2::LEFT_TOP, name, text(11.0), p.ink3);
            let mut at = r.min + vec2(10.0, 23.0);
            if let Some(m) = mark {
                draw_mark(ui.painter(), at + vec2(5.0, 8.0), m);
                at.x += 15.0;
            }
            ui.painter().text(at, Align2::LEFT_TOP, value, mono(13.0), p.ink);
            explain(&q, &format!("{help}{}", if real { " This is the value on the chip." } else { " This is the calculated value." }));
            x += each;
        }
    }

    /// The signal on its way through the loop. Every part leads to its settings.
    fn path(&mut self, ui: &mut Ui) {
        let p = pal();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::ZERO, p.panel);
        let c = &self.s.project.controller;
        let q = &self.s.project.reality;
        let sig = self.s.project.source.signals();
        let mut parts: Vec<(String, String, Step, bool, &str)> = vec![];
        let filter = c.reference_filter > 0.0 || c.feedforward != Default::default();
        parts.push(("Reference".into(), if filter { "shaped".into() } else { self.s.project.scenario.shape.name().to_lowercase() }, if filter { Step::Design } else { Step::Reality }, true, "The wanted value. Its shape belongs to the test in the step Reality."));
        parts.push(("Σ".into(), String::new(), Step::Design, true, "The measured value is subtracted from the wanted one. The difference is the error."));
        if c.pid_on {
            parts.push((c.pid.name().into(), format!("Kp {}", kit::show_number(c.pid.kp * c.gain)), Step::Design, true, "The controller itself."));
        }
        for b in &c.blocks {
            let t = b.kind.frequency().map_or("filter".into(), |w| charts::freq_text(w, self.s.set.hertz));
            parts.push((b.kind.name().into(), t, Step::Design, b.on, "A block that shapes the loop."));
        }
        parts.push(("Chip".into(), format!("every {}", duration(q.sample)), Step::Reality, true, "The controller runs on a chip that measures and acts only at certain moments."));
        parts.push(("Actuator".into(), if q.limits_on { format!("{} … {} {}", tidy_digits(q.u_min, 3), tidy_digits(q.u_max, 3), sig.input_unit) } else { "no limits".into() }, Step::Reality, q.limits_on, "Motor, valve or heater, with its limits."));
        let name = self.s.project.source.library().map_or(self.s.project.name.clone(), |(m, _)| m.name.split(',').next().unwrap_or("Machine").to_string());
        parts.push((kit::short(&name, 24), format!("{} → {}", sig.input, sig.output), Step::Machine, true, "The machine."));

        let y = rect.top() + 23.0;
        let paint = ui.painter_at(rect);
        let measure = |slim: bool| -> Vec<f32> {
            let w = |t: &str, f| paint.layout_no_wrap(t.into(), f, p.ink).size().x;
            parts.iter().map(|(a, b, ..)| if a == "Σ" { 20.0 } else { w(a, medium(12.0)).max(if slim { 0.0 } else { w(b, mono(10.0)) }) + 18.0 }).collect()
        };
        let mut sizes = measure(false);
        let slim = sizes.iter().sum::<f32>() + 8.0 * parts.len() as f32 > rect.width() - 16.0;
        if slim {
            sizes = measure(true);
        }
        let sum: f32 = sizes.iter().sum();
        let gap = ((rect.width() - 24.0 - sum) / parts.len() as f32).clamp(6.0, 34.0);
        let total = sum + gap * (parts.len() as f32 + 0.6);
        let mut x = rect.left() + ((rect.width() - total) / 2.0).max(8.0);
        let wire = Stroke::new(1.3, p.ink3);
        let mut sum_x = x;
        let mut go = None;
        for (i, ((a, b, step, on, help), w)) in parts.iter().zip(&sizes).enumerate() {
            let round = a == "Σ";
            let r = if round { Rect::from_center_size(pos2(x + 10.0, y), vec2(20.0, 20.0)) } else { Rect::from_min_size(pos2(x, rect.top() + 5.0), vec2(*w, 36.0)) };
            let resp = ui.interact(r, ui.scope_id().with(("path", i)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, a));
            let hot = resp.hovered() || resp.has_focus();
            let fill = if hot { p.hover } else { p.field };
            if round {
                sum_x = r.center().x;
                paint.circle(r.center(), 9.0, fill, wire);
                paint.line_segment([r.center() - vec2(4.0, 0.0), r.center() + vec2(4.0, 0.0)], Stroke::new(1.4, p.ink));
                paint.line_segment([r.center() - vec2(0.0, 4.0), r.center() + vec2(0.0, 4.0)], Stroke::new(1.4, p.ink));
            } else {
                let here = self.s.set.step == *step;
                paint.rect(r, CornerRadius::same(3), fill, Stroke::new(1.0, if here { p.ink2 } else { p.line }), egui::StrokeKind::Inside);
                let ink = if *on { p.ink } else { p.ink3 };
                if slim {
                    paint.text(r.center(), Align2::CENTER_CENTER, a, medium(12.0), ink);
                } else {
                    paint.text(r.min + vec2(9.0, 4.0), Align2::LEFT_TOP, a, medium(12.0), ink);
                    paint.text(r.min + vec2(9.0, 20.0), Align2::LEFT_TOP, b, mono(10.0), p.ink3);
                }
            }
            let extra = if b.is_empty() || !slim { String::new() } else { format!(" Now: {b}.") };
            explain(&resp, &format!("{help}{extra} Click to go to its settings."));
            if resp.clicked() {
                go = Some(*step);
            }
            x += w;
            let end = x + if i + 1 == parts.len() { gap * 1.6 } else { gap };
            paint.hline(x..=end, y, wire);
            paint.add(egui::Shape::convex_polygon(vec![pos2(end, y), pos2(end - 6.0, y - 3.2), pos2(end - 6.0, y + 3.2)], p.ink3, Stroke::NONE));
            x = end;
        }
        // The way back: what makes it a loop.
        let back = x - gap * 0.8;
        let low = rect.bottom() - 9.0;
        paint.line(vec![pos2(back, y), pos2(back, low), pos2(sum_x, low), pos2(sum_x, y + 10.0)], wire);
        paint.circle_filled(pos2(back, y), 2.4, p.ink3);
        paint.add(egui::Shape::convex_polygon(vec![pos2(sum_x, y + 10.0), pos2(sum_x - 3.2, y + 16.0), pos2(sum_x + 3.2, y + 16.0)], p.ink3, Stroke::NONE));
        paint.text(pos2(sum_x + 8.0, y + 7.0), Align2::LEFT_CENTER, "−", mono(11.0), p.ink3);
        if let Some(st) = go {
            self.s.set.step = st;
        }
        let (r, _) = ui.allocate_exact_size(vec2(rect.width(), 0.0), Sense::hover());
        ui.painter().hline(r.x_range(), rect.bottom(), Stroke::new(1.0, p.line));
    }

    // ---- Below ----

    fn status(&mut self, ui: &mut Ui) {
        let p = pal();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let t = self.hint.as_ref().map_or_else(|| self.s.set.step.help().to_string(), |h| h.0.clone());
            let c = if self.hint.is_some() { p.ink } else { p.ink3 };
            let r = ui.available_rect_before_wrap();
            let g = ui.painter().layout_no_wrap(t, text(12.0), c);
            let y = r.center().y - g.size().y / 2.0;
            ui.painter_at(Rect::from_min_max(r.min, pos2(r.right() - 230.0, r.bottom()))).galley(pos2(r.left(), y), g, c);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (m, t) = match &self.s.board.session {
                    None => (Mark::Note, "no board"),
                    Some(_) if self.s.board.moving() => (Mark::Warning, "board: running"),
                    Some(_) if self.s.board.ready() => (Mark::Good, "board: ready"),
                    Some(x) if matches!(x.phase(), polecat_link::Phase::Failed(_)) => (Mark::Bad, "board: lost"),
                    Some(_) => (Mark::Note, "board: waiting"),
                };
                ui.label(RichText::new(t).font(text(11.5)).color(p.ink2));
                kit::dot(ui, m);
                ui.add_space(8.0);
                if self.s.tuning.busy() || self.s.rules_busy() || self.s.crowd_busy() || self.s.fitting.busy() {
                    ui.label(RichText::new("calculating").font(text(11.5)).color(p.ink2));
                    ui.add(egui::Spinner::new().size(11.0));
                }
            });
        });
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let Some((t, until)) = &self.s.toast else { return };
        if now > *until {
            self.s.toast = None;
            return;
        }
        ctx.request_repaint_after_secs((*until - now) as f32 + 0.01);
        let p = pal();
        egui::Area::new(egui::Id::unique("toast")).pivot(Align2::CENTER_BOTTOM).fixed_pos(self.middle.center_bottom() - vec2(0.0, 14.0)).interactable(false).order(egui::Order::Foreground).show(ctx, |ui| {
            Frame::new().fill(p.ink).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.set_max_width(520.0);
                ui.label(RichText::new(t).font(medium(12.5)).color(p.panel));
            });
        });
    }

    // ---- Windows ----

    fn windows(&mut self, ctx: &egui::Context) {
        if self.palette.is_some() {
            self.search(ctx);
        }
        let p = pal();
        if self.welcome {
            let m = egui::Modal::new(egui::Id::unique("welcome")).frame(Frame::popup(&ctx.global_style()).inner_margin(22)).show(ctx, |ui| self.greeting(ui));
            if m.should_close() {
                self.welcome = false;
                self.s.set.welcome = false;
            }
        }
        if self.about {
            let m = egui::Modal::new(egui::Id::unique("about")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                    logo(ui.painter(), r.center(), 14.0);
                    ui.vertical(|ui| {
                        ui.heading(format!("Polecat {}", env!("CARGO_PKG_VERSION")));
                        ui.label(RichText::new("Free and open source, MIT licence").color(p.ink2));
                    });
                });
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new("From a real machine to the code on its controller: measure, model, design, test against reality, load, compare.").color(p.ink2)).wrap());
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new("The calculations are checked against python-control and SciPy. Still, a controller moves real things: start with small limits and keep a hand on the switch.").color(p.ink2)).wrap());
                ui.add_space(6.0);
                ui.hyperlink_to("Source code and help", env!("CARGO_PKG_REPOSITORY"));
                ui.add_space(8.0);
                if ui.button("Close").clicked() {
                    ui.close();
                }
            });
            if m.should_close() {
                self.about = false;
            }
        }
        if self.keys {
            let list = commands(&self.s);
            let m = egui::Modal::new(egui::Id::unique("keys")).show(ctx, |ui| {
                ui.set_width(430.0);
                ui.heading("Keys and gestures");
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(430.0).show(ui, |ui| {
                    for c in list.iter().filter(|c| c.keys.is_some()) {
                        kit::fact(ui, &c.name, &ctx.format_shortcut(&c.keys.unwrap()), &c.help);
                    }
                    for (a, b) in [
                        ("Zoom in a chart", "wheel"),
                        ("Zoom one direction", "wheel over an axis"),
                        ("Move in a chart", "drag"),
                        ("Show everything again", "double click"),
                        ("One chart alone", "double click its title"),
                        ("Fine steps on a slider", "Shift + drag"),
                        ("Stop the board", "Esc"),
                        ("Type 20m, 3k or 1,5", "in any field"),
                    ] {
                        kit::fact(ui, a, b, "");
                    }
                });
                ui.add_space(8.0);
                if ui.button("Close").clicked() {
                    ui.close();
                }
            });
            if m.should_close() {
                self.keys = false;
            }
        }
    }

    fn greeting(&mut self, ui: &mut Ui) {
        let p = pal();
        ui.set_width(560.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
            logo(ui.painter(), r.center(), 16.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("What do you want to control?").font(medium(20.0)).color(p.ink));
                ui.label(RichText::new("Polecat takes you from the machine to working code.").color(p.ink2));
            });
        });
        ui.add_space(12.0);
        let mut done = false;
        let mut card = |ui: &mut Ui, title: &str, about: &str| -> bool {
            let w = ui.available_width();
            let (r, q) = ui.allocate_exact_size(vec2(w, 48.0), Sense::click());
            q.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
            ui.painter().rect_filled(r, CornerRadius::same(3), if q.hovered() || q.has_focus() { p.hover } else { p.bar });
            ui.painter().text(r.min + vec2(14.0, 8.0), Align2::LEFT_TOP, title, medium(13.5), p.ink);
            ui.painter().text(r.min + vec2(14.0, 27.0), Align2::LEFT_TOP, about, text(12.0), p.ink2);
            done |= q.clicked();
            q.clicked()
        };
        if card(ui, "Show me how it works", "A first lesson of three minutes with a robot joint. No knowledge needed.") {
            side::start(ui.ctx(), &mut self.s, 0);
        }
        if card(ui, "Start with a machine from the library", "Motors, axes, drones, pendulums, heaters, tanks: fifteen machines with real numbers.") {
            self.s.set.step = Step::Machine;
        }
        if card(ui, "I have a measurement", "A CSV file with time, input and output. Polecat finds the model.") {
            files::open_table(ui.ctx(), &mut self.s);
        }
        if card(ui, "I have a transfer function", "Type it the way it stands in the book.") {
            self.s.set.step = Step::Machine;
            self.s.origin = crate::state::Origin::Formula;
        }
        if card(ui, "I have a board and a machine", "Arduino, ESP32, Pico or Teensy over USB. Or try it with the simulated board first.") {
            self.s.set.step = Step::Board;
        }
        ui.add_space(6.0);
        if done {
            ui.close();
        }
    }

    fn search(&mut self, ctx: &egui::Context) {
        let p = pal();
        let Some(mut f) = self.palette.take() else { return };
        let mut all = commands(&self.s);
        all.extend(more_commands());
        let want: Vec<String> = f.text.to_lowercase().split_whitespace().map(String::from).collect();
        let mut hits: Vec<(i32, Command)> = all
            .into_iter()
            .filter(|c| (c.can)(&self.s))
            .filter_map(|c| {
                let name = c.name.to_lowercase();
                let rest = format!("{name} {} {}", c.group, c.help).to_lowercase();
                want.iter().all(|w| rest.contains(w)).then(|| {
                    let score = want.iter().map(|w| if name.starts_with(w.as_str()) { 0 } else if name.contains(w.as_str()) { 1 } else { 3 }).sum();
                    (score, c)
                })
            })
            .collect();
        hits.sort_by_key(|h| h.0);
        hits.truncate(60);
        let (up, down, enter) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown), i.key_pressed(Key::Enter)));
        let last = hits.len().saturating_sub(1);
        if down {
            f.at = (f.at + 1).min(last);
        }
        if up {
            f.at = f.at.saturating_sub(1);
        }
        f.at = f.at.min(last);
        let mut chosen = enter.then_some(f.at).filter(|_| !hits.is_empty());
        let area = egui::Modal::default_area(egui::Id::unique("search")).anchor(Align2::CENTER_TOP, vec2(0.0, 90.0));
        let m = egui::Modal::new(egui::Id::unique("search")).area(area).show(ctx, |ui| {
            ui.set_width(520.0);
            let r = ui.add(egui::TextEdit::singleline(&mut f.text).font(text(15.0)).hint_text("Command, chart, machine, lesson or word").desired_width(f32::INFINITY));
            if f.fresh {
                r.request_focus();
                f.fresh = false;
            }
            if r.changed() {
                f.at = 0;
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, (_, c)) in hits.iter().enumerate() {
                    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
                    q.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &c.name));
                    if i == f.at {
                        ui.painter().rect_filled(r, CornerRadius::same(2), p.hover);
                        if up || down {
                            q.scroll_to_me(None);
                        }
                    }
                    if q.hovered() && ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                        f.at = i;
                    }
                    ui.painter().text(r.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, &c.name, text(13.0), p.ink);
                    let side = c.keys.map_or(c.group.to_string(), |k| ctx.format_shortcut(&k));
                    ui.painter().text(r.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, side, text(11.0), p.ink3);
                    if q.clicked() {
                        chosen = Some(i);
                    }
                }
                if hits.is_empty() {
                    kit::note(ui, "Nothing has this name.");
                }
            });
            if let Some((_, c)) = hits.get(f.at) {
                ui.add_space(6.0);
                ui.separator();
                kit::note(ui, &c.help);
            }
        });
        if let Some(i) = chosen {
            let (_, c) = hits.swap_remove(i);
            (c.run)(self, ctx);
            return;
        }
        if !m.should_close() {
            self.palette = Some(f);
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(Key::Escape)) && self.s.board.stoppable() {
            self.s.board.stop();
        }
        // An open window in front keeps the keys for itself.
        if ctx.memory(|m| m.top_modal_layer().is_some()) {
            return;
        }
        // Ctrl+Z inside a text field belongs to the text.
        let typing = ctx.text_edit_focused();
        for c in commands(&self.s) {
            let Some(k) = c.keys else { continue };
            let text_key = k.logical_key == Key::Z || k.logical_key == Key::Y || k.modifiers == Modifiers::NONE;
            if typing && text_key {
                continue;
            }
            if (c.can)(&self.s) && ctx.input_mut(|i| i.consume_shortcut(&k)) {
                (c.run)(self, ctx);
                return;
            }
        }
    }
}

/// The mark: the face of a polecat. Its eyes are a pair of poles. `tools/icon.py` draws the same for the icon.
pub fn logo(p: &egui::Painter, c: egui::Pos2, r: f32) {
    let [light, dark, eye] = [(227, 234, 239), (14, 19, 23), (231, 102, 36)].map(|(r, g, b)| egui::Color32::from_rgb(r, g, b));
    let at = |x: f32, y: f32| c + vec2(x, y) * r;
    let oval = |x: f32, y: f32, a: f32, b: f32, color| {
        p.add(egui::epaint::EllipseShape::filled(at(x, y), vec2(a, b) * r, color));
    };
    let form = |v: Vec<egui::Pos2>, color| {
        p.add(egui::Shape::convex_polygon(v, color, Stroke::NONE));
    };
    for (grow, color) in [(0.09, dark), (0.0, light)] {
        for s in [-1.0, 1.0] {
            oval(s * 0.68, -0.54, 0.26 + grow, 0.26 + grow, color);
        }
        // The outline around the skull and the snout, from two ovals: at every angle the one that lies further out.
        let v = (0..64).map(|i| std::f32::consts::TAU * i as f32 / 64.0).map(|t| {
            let (n, m) = (t.cos(), t.sin());
            let far = |y: f32, a: f32, b: f32| {
                let l = ((a * n).powi(2) + (b * m).powi(2)).sqrt();
                (y * m + l, at(a * a * n / l, y + b * b * m / l))
            };
            let (skull, snout) = (far(-0.14, 0.90 + grow, 0.60 + grow), far(0.66, 0.28 + grow, 0.30 + grow));
            if skull.0 > snout.0 { skull.1 } else { snout.1 }
        });
        form(v.collect(), color);
    }
    for s in [-1.0, 1.0] {
        oval(s * 0.68, -0.54, 0.125, 0.125, dark);
        let mask = [(-0.01, -0.24), (0.40, -0.40), (0.89, -0.24), (0.70, 0.12), (0.36, 0.30), (0.16, 0.18), (-0.01, 0.02)];
        let mut v: Vec<_> = mask.iter().map(|(x, y)| at(s * x, *y)).collect();
        if s < 0.0 {
            v.reverse();
        }
        form(v, dark);
        oval(s * 0.42, -0.07, 0.165, 0.165, eye);
    }
    oval(0.0, 0.72, 0.17, 0.125, dark);
}

impl eframe::App for App {
    /// Also runs while the window is hidden. A board that hears nothing for a second stops.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = self.now(ctx);
        board::poll(ctx, &mut self.s, now);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
        if let Some(mut shot) = self.shot.take()
            && !shot.step(ui.ctx(), self)
        {
            self.shot = Some(shot);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.shot.is_some() {
            return;
        }
        let mut set = self.s.set.clone();
        set.right |= self.folded[0];
        set.path |= self.folded[1];
        storage.set_string(SETTINGS, serde_json::to_string(&set).unwrap_or_default());
        storage.set_string(PROJECT, self.s.project.to_json());
        let place = &self.s.place;
        storage.set_string(FILE, place.file.clone().unwrap_or_default());
        storage.set_string(SIGN, place.saved.as_ref().map_or(0, |p| files::fingerprint(&p.to_json())).to_string());
        storage.set_string(LOOSE, if self.s.changed_since_save() { "yes" } else { "" }.into());
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        pal().back.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.s.board.stop();
    }
}

// ---- Commands ----

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    File,
    Edit,
    Design,
    View,
    Help,
}

impl Menu {
    const ALL: [Menu; 5] = [Menu::File, Menu::Edit, Menu::Design, Menu::View, Menu::Help];
    fn name(self) -> &'static str {
        match self {
            Menu::File => "File",
            Menu::Edit => "Edit",
            Menu::Design => "Design",
            Menu::View => "View",
            Menu::Help => "Help",
        }
    }
}

type Run = Box<dyn Fn(&mut App, &egui::Context)>;

pub struct Command {
    pub name: String,
    pub group: &'static str,
    pub help: String,
    pub keys: Option<KeyboardShortcut>,
    pub menu: Option<Menu>,
    /// A line above it in the menu.
    line: bool,
    can: fn(&State) -> bool,
    on: Box<dyn Fn(&State) -> bool>,
    pub run: Run,
}

fn cmd(menu: Menu, name: &str, help: &str, keys: Option<(Modifiers, Key)>, run: impl Fn(&mut App, &egui::Context) + 'static) -> Command {
    Command {
        name: name.into(),
        group: menu.name(),
        help: help.into(),
        keys: keys.map(|(m, k)| KeyboardShortcut::new(m, k)),
        menu: Some(menu),
        line: false,
        can: |_| true,
        on: Box::new(|_| false),
        run: Box::new(run),
    }
}

impl Command {
    fn line(mut self) -> Self {
        self.line = true;
        self
    }
    fn can(mut self, f: fn(&State) -> bool) -> Self {
        self.can = f;
        self
    }
    fn on(mut self, f: impl Fn(&State) -> bool + 'static) -> Self {
        self.on = Box::new(f);
        self
    }
}

/// Everything in the menus.
pub fn commands(s: &State) -> Vec<Command> {
    use Menu::*;
    const C: Modifiers = Modifiers::COMMAND;
    const S: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    let mut v = vec![
        cmd(File, "New", "A fresh project with the first machine. Ctrl+Z brings this one back.", Some((C, Key::N)), |a, ctx| {
            a.s.open(Project::default(), None, "New project");
            a.s.origin = crate::state::Origin::Library;
            a.s.set.step = Step::Machine;
            a.s.tune(ctx);
        }),
        cmd(File, "Open…", "A project, or a table with a recording. Files can also be dropped into the window.", Some((C, Key::O)), |a, ctx| files::open(ctx, &mut a.s)),
        cmd(File, "Save", "Projects are readable text files (JSON), so they work well with Git.", Some((C, Key::S)), |a, ctx| files::save_project(ctx, &mut a.s, false)).line(),
        cmd(File, "Save as…", "Saves under another name.", Some((S, Key::S)), |a, ctx| files::save_project(ctx, &mut a.s, true)),
        cmd(File, "Save a report…", "One HTML file with charts, numbers and code. Opens in every browser and prints well.", Some((C, Key::P)), |a, ctx| {
            let h = report::html(&a.s);
            let name = format!("{}.html", files::clean(&a.s.project.name));
            files::save(ctx, &mut a.s, &name, h.as_bytes(), "Report");
        })
        .line(),
        cmd(File, "Save the curves as CSV…", "Reference, output and actuator over time, for a spreadsheet.", None, |a, ctx| {
            let t = report::csv(&a.s);
            let name = format!("{}.csv", files::clean(&a.s.project.name));
            files::save(ctx, &mut a.s, &name, t.as_bytes(), "Table");
        }),
        cmd(File, "Save the measurement as CSV…", "The chosen recording: time, input, output, and the reference if there was one.", None, |a, ctx| {
            if let Some(r) = a.s.chosen_record() {
                let t = report::record_csv(r);
                let name = format!("{}.csv", files::clean(&r.name));
                files::save(ctx, &mut a.s, &name, t.as_bytes(), "Table");
            }
        })
        .can(|s| s.chosen_record().is_some()),
        cmd(File, "Save the code…", "The controller as source text, in the language chosen in the step Code.", None, |a, ctx| {
            if let Ok(c) = a.s.code(a.s.set.language) {
                let n = crate::code::file_name(&a.s);
                files::save(ctx, &mut a.s, &n, c.as_bytes(), "Source code");
            }
        }),
        cmd(Edit, "Undo", "Takes back the last change.", Some((C, Key::Z)), |a, _| a.s.go_back()).can(|s| !s.undo.is_empty()),
        cmd(Edit, "Redo", "Does it again.", Some((C, Key::Y)), |a, _| a.s.go_forward()).can(|s| !s.redo.is_empty()),
        cmd(Edit, "Copy the transfer function", "The machine as text, for other programs.", None, |a, ctx| {
            ctx.copy_text(crate::state::formula_text(&a.s.a.plant));
            a.s.tell(ctx, "Copied");
        })
        .line(),
        cmd(Edit, "Copy the code", "The controller in the language chosen in the step Code.", Some((S, Key::C)), |a, ctx| {
            if let Ok(c) = a.s.code(a.s.set.language) {
                ctx.copy_text(c);
                a.s.tell(ctx, "Copied");
            }
        }),
        cmd(Edit, "Search for anything…", "Finds every command, chart, machine, lesson and word.", Some((C, Key::K)), |a, _| {
            a.palette = Some(Search { fresh: true, ..Default::default() });
        })
        .line(),
        cmd(Design, "Tune", "Finds the best gains for the wishes in the step Design.", Some((C, Key::T)), |a, ctx| a.s.tune(ctx)).can(|s| !s.tuning.busy()),
        cmd(Design, "Keep this design", "Keeps it for comparison in all charts.", Some((C, Key::D)), |a, ctx| {
            let n = a.s.keep(None);
            a.s.tell(ctx, format!("Kept as “{n}”"));
        }),
        cmd(Design, "Switch all blocks off", "Compare with and without your filters.", None, |a, _| a.s.project.controller.blocks.iter_mut().for_each(|b| b.on = false)).can(|s| s.project.controller.blocks.iter().any(|b| b.on)),
        cmd(Design, "Compare tuning rules", "Ziegler-Nichols, SIMC, AMIGO and others side by side on your machine.", None, |a, _| {
            a.s.set.bottom = true;
            a.s.set.tab = Tab::Rules;
        })
        .line(),
        cmd(Design, "Test on many machines", "Tries the controller on machines that are all a little different.", None, |a, _| {
            a.s.set.bottom = true;
            a.s.set.tab = Tab::Crowd;
            a.s.set.crowd = true;
        }),
        cmd(Design, "Stop the board", "Switches the actuator off.", None, |a, _| a.s.board.stop()).can(|s| s.board.stoppable()),
    ];
    for (i, st) in Step::ALL.into_iter().enumerate() {
        let k = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5][i];
        v.push(cmd(View, &format!("Step {}: {}", i + 1, st.name()), st.help(), Some((C, k)), move |a, _| a.s.set.step = st).on(move |s| s.set.step == st));
    }
    for (i, x) in Arrange::ALL.into_iter().enumerate() {
        let c = cmd(View, x.name(), "How many charts this step shows.", None, move |a, _| {
            let g = a.s.grid();
            g.arrange = x;
            g.big = None;
        });
        let c = c.on(move |s| s.set.grids[s.set.step as usize].arrange == x);
        v.push(if i == 0 { c.line() } else { c });
    }
    v.push(cmd(View, "The usual charts", "Brings back the charts this step started with.", None, |a, _| {
        let st = a.s.set.step;
        *a.s.grid() = crate::state::Grid::for_step(st);
    }));
    for (i, l) in Look::ALL.into_iter().enumerate() {
        let c = cmd(View, l.name(), "Colours of the window.", None, move |a, _| a.s.set.look = l).on(move |s| s.set.look == l);
        v.push(if i == 0 { c.line() } else { c });
    }
    v.push(cmd(View, "Frequencies in Hz", "Instead of rad/s.", None, |a, _| a.s.set.hertz = !a.s.set.hertz).on(|s| s.set.hertz).line());
    v.push(cmd(View, "Marks in the charts", "Margins, overshoot and settling time right at the curves.", None, |a, _| a.s.set.show_marks = !a.s.set.show_marks).on(|s| s.set.show_marks));
    v.push(cmd(View, "Signal path", "The loop as a row of blocks above the charts.", None, |a, _| a.s.set.path = !a.s.set.path).on(|s| s.set.path));
    v.push(cmd(Help, "Lessons and dictionary", "Short lessons that watch what you do.", Some((Modifiers::NONE, Key::F1)), |a, _| {
        a.s.set.right = true;
        a.s.side = side::Side::Learn;
    }));
    v.push(cmd(Help, "Welcome window", "The five ways to start.", None, |a, _| a.welcome = true));
    v.push(cmd(Help, "Keys and gestures", "All shortcuts.", None, |a, _| a.keys = true));
    v.push(cmd(Help, "About Polecat", "Version and licence.", None, |a, _| a.about = true).line());
    let _ = s;
    v
}

/// What only the search finds.
fn more_commands() -> Vec<Command> {
    let mut v = vec![];
    let mut add = |name: String, group: &'static str, help: &str, run: Run| {
        v.push(Command { name, group, help: help.into(), keys: None, menu: None, line: false, can: |_| true, on: Box::new(|_| false), run });
    };
    for c in Chart::ALL {
        add(c.name().into(), "Chart", c.help(), Box::new(move |a, _| a.s.show_chart(c)));
    }
    for m in MACHINES {
        add(
            m.name.into(),
            "Machine",
            m.about,
            Box::new(move |a, ctx| {
                panels::pick_machine(ctx, &mut a.s, m.id);
                a.s.set.step = Step::Machine;
            }),
        );
    }
    for (i, l) in LESSONS.iter().enumerate() {
        add(l.title.into(), "Lesson", l.about, Box::new(move |a, ctx| side::start(ctx, &mut a.s, i)));
    }
    for t in Tab::ALL {
        add(
            t.name().into(),
            "Table",
            t.help(),
            Box::new(move |a, _| {
                a.s.set.bottom = true;
                a.s.set.tab = t;
            }),
        );
    }
    for (w, t) in crate::learn::WORDS {
        add(
            (*w).into(),
            "Word",
            t,
            Box::new(move |a, _| {
                a.s.set.right = true;
                a.s.side = side::Side::Learn;
                a.s.word = (*w).into();
            }),
        );
    }
    v
}
