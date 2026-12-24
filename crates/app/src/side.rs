//! The panel on the right: the advisor, lessons and the dictionary.

use crate::kit::{self, Mark, dot, draw_mark, explain, main_button, note, quiet, section};
use crate::learn::{LESSONS, WORDS};
use crate::state::State;
use crate::theme::{medium, pal, text};
use egui::{Align2, CornerRadius, RichText, Sense, Ui, vec2};
use polecat_core::advice::Level;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Side {
    #[default]
    Advisor,
    Learn,
}

pub fn mark(l: Level) -> Mark {
    match l {
        Level::Bad => Mark::Bad,
        Level::Warning => Mark::Warning,
        Level::Note => Mark::Note,
        Level::Good => Mark::Good,
    }
}

pub fn show(ui: &mut Ui, s: &mut State) {
    ui.add_space(8.0);
    kit::choice(
        ui,
        &mut s.side,
        &[(Side::Advisor, "Advisor", "Looks over your shoulder: says what is wrong and repairs it with one click."), (Side::Learn, "Learn", "Short lessons that watch what you do, and a dictionary.")],
    );
    ui.add_space(4.0);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match s.side {
        Side::Advisor => advisor(ui, s),
        Side::Learn => learn(ui, s),
    });
}

fn advisor(ui: &mut Ui, s: &mut State) {
    let p = pal();
    if let Some(l) = current(s) {
        lesson(ui, s, l);
        section(ui, "Advisor");
    }
    let mut fix = None;
    for f in &s.a.findings {
        ui.add_space(5.0);
        ui.horizontal_top(|ui| {
            dot(ui, mark(f.level));
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&f.title).font(medium(12.5)).color(p.ink)).wrap());
                ui.add(egui::Label::new(RichText::new(&f.text).font(text(12.0)).color(p.ink2)).wrap());
                if let Some(x) = &f.fix {
                    ui.add_space(2.0);
                    let b = ui.add_enabled(!s.tuning.busy(), egui::Button::new(x.label()));
                    explain(&b, "Changes the design now. Ctrl+Z takes it back.");
                    if b.clicked() {
                        fix = Some(x.clone());
                    }
                }
            });
        });
        ui.add_space(4.0);
        ui.separator();
    }
    if let Some(f) = fix {
        s.fix(ui.ctx(), &f);
    }
    if s.a.findings.is_empty() {
        note(ui, "Nothing to say about this design.");
    }
}

fn current(s: &State) -> Option<usize> {
    let id = s.lesson.as_ref()?;
    LESSONS.iter().position(|l| l.id == id.0)
}

/// Checks whether the present task of a lesson is done.
pub fn watch(ctx: &egui::Context, s: &mut State) {
    let Some(l) = current(s) else { return };
    let i = s.lesson.as_ref().map_or(0, |x| x.1);
    let lesson = &LESSONS[l];
    let busy = ctx.input(|i| i.pointer.any_down());
    if !busy && i < lesson.tasks.len() && (lesson.tasks[i].done)(s) {
        if let Some(x) = &mut s.lesson {
            x.1 += 1;
        }
        if i + 1 == lesson.tasks.len() && !s.set.lessons.iter().any(|d| d == lesson.id) {
            s.set.lessons.push(lesson.id.into());
        }
    }
}

fn lesson(ui: &mut Ui, s: &mut State, l: usize) {
    let p = pal();
    let at = s.lesson.as_ref().map_or(0, |x| x.1);
    let lesson = &LESSONS[l];
    egui::Frame::new().fill(p.bar).corner_radius(CornerRadius::same(3)).inner_margin(10).show(ui, |ui| {
        ui.label(RichText::new(lesson.title).font(medium(13.5)).color(p.ink));
        for (i, t) in lesson.tasks.iter().enumerate().take(at + 1) {
            ui.add_space(5.0);
            ui.horizontal_top(|ui| {
                dot(ui, if i < at { Mark::Good } else { Mark::Note });
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(t.what).font(text(12.5)).color(if i < at { p.ink3 } else { p.ink })).wrap());
                    if i < at {
                        ui.add(egui::Label::new(RichText::new(t.why).font(text(12.0)).color(p.ink2)).wrap());
                    }
                });
            });
        }
        ui.add_space(6.0);
        if at >= lesson.tasks.len() {
            ui.label(RichText::new("Done. That is all there is to it.").font(medium(12.5)).color(p.ink));
            ui.add_space(4.0);
            let next = LESSONS.iter().position(|x| !s.set.lessons.iter().any(|d| d == x.id));
            if let Some(n) = next
                && main_button(ui, &format!("Next: {}", LESSONS[n].title), true).clicked()
            {
                start(ui.ctx(), s, n);
            }
        }
        if quiet(ui, if at >= lesson.tasks.len() { "Close" } else { "Leave the lesson" }, "Your work stays as it is.").clicked() {
            s.lesson = None;
        }
    });
}

pub fn start(ctx: &egui::Context, s: &mut State, i: usize) {
    (LESSONS[i].start)(ctx, s);
    s.lesson = Some((LESSONS[i].id.into(), 0));
    s.side = Side::Advisor;
    s.set.right = true;
}

fn learn(ui: &mut Ui, s: &mut State) {
    let p = pal();
    section(ui, "Lessons");
    let mut go = None;
    for (i, l) in LESSONS.iter().enumerate() {
        let done = s.set.lessons.iter().any(|d| d == l.id);
        let w = ui.available_width();
        let about = ui.painter().layout(l.about.into(), text(11.5), p.ink3, w - 34.0);
        let (rect, r) = ui.allocate_exact_size(vec2(w, about.size().y + 28.0), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, l.title));
        if r.hovered() || r.has_focus() {
            ui.painter().rect_filled(rect, CornerRadius::same(3), p.bar);
        }
        draw_mark(ui.painter(), rect.min + vec2(12.0, 14.0), if done { Mark::Good } else { Mark::Note });
        ui.painter().text(rect.min + vec2(26.0, 6.0), Align2::LEFT_TOP, l.title, medium(12.5), p.ink);
        ui.painter().galley(rect.min + vec2(26.0, 23.0), about, p.ink3);
        explain(&r, "Starts this lesson. It opens its own machine; Ctrl+Z brings yours back.");
        if r.clicked() {
            go = Some(i);
        }
    }
    if let Some(i) = go {
        start(ui.ctx(), s, i);
    }
    section(ui, "Dictionary");
    ui.add(egui::TextEdit::singleline(&mut s.word).hint_text("Search a word").desired_width(f32::INFINITY));
    ui.add_space(4.0);
    let want = s.word.to_lowercase();
    let mut any = false;
    for (w, t) in WORDS.iter().filter(|(w, t)| want.is_empty() || w.to_lowercase().contains(&want) || t.to_lowercase().contains(&want)) {
        any = true;
        ui.add_space(3.0);
        ui.label(RichText::new(*w).font(medium(12.0)).color(p.ink));
        ui.add(egui::Label::new(RichText::new(*t).font(text(12.0)).color(p.ink2)).wrap());
    }
    if !any {
        note(ui, "This word is not in here.");
    }
}
