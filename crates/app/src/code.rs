//! The step Code: the controller as source text for a chip, a PLC or a computer.

use crate::kit::{code_font, explain, fact, main_button, note, problem, quiet, section};
use crate::state::State;
use crate::theme::{pal, text};
use egui::text::{LayoutJob, TextFormat};
use egui::{CornerRadius, Id, Rect, RichText, Stroke, Ui, pos2, vec2};
use polecat_core::advice::duration;
use polecat_core::codegen::Language;

pub fn about(l: Language) -> &'static str {
    match l {
        Language::Arduino => "A complete sketch with a steady sample clock. Fill in your pins at the top.",
        Language::C => "Plain C99 for any chip, without dynamic memory. Call it from a timer interrupt.",
        Language::Rust => "A no_std struct for embedded Rust.",
        Language::Python => "A small class for a Raspberry Pi or a simulation.",
        Language::StructuredText => "A function block for PLCs after IEC 61131-3.",
        Language::PythonCheck => "Repeats the analysis with python-control, so you can check Polecat's results.",
        Language::Matlab => "Repeats the analysis with the Control System Toolbox.",
    }
}

pub fn panel(ui: &mut Ui, s: &mut State) {
    section(ui, "Language");
    for l in Language::ALL {
        let on = s.set.language == l;
        let r = ui.add_sized([ui.available_width(), 23.0], egui::Button::selectable(on, RichText::new(l.name()).font(text(12.5))).right_text(RichText::new("").small()));
        explain(&r, about(l));
        if r.clicked() {
            s.set.language = l;
        }
    }
    ui.add_space(4.0);
    note(ui, about(s.set.language));
    ui.add_space(6.0);
    let code = s.code(s.set.language);
    match &code {
        Ok(code) => {
            if main_button(ui, &format!("Save {}…", file_name(s)), true).clicked() {
                crate::files::save(ui.ctx(), s, &file_name(s), code.as_bytes(), "Source code");
            }
            ui.add_space(2.0);
            let r = ui.add_sized([ui.available_width(), 25.0], egui::Button::new("Copy"));
            explain(&r, "Puts the whole text on the clipboard.");
            if r.clicked() {
                ui.ctx().copy_text(code.clone());
                s.tell(ui.ctx(), "Copied");
            }
        }
        Err(e) => problem(ui, e),
    }
    section(ui, "What is in it");
    if let Ok(r) = &s.a.recipe {
        let c = &s.project.controller;
        fact(ui, "Runs every", &duration(r.ts), "The controller has to be called this often, evenly. Change it in the step Reality.");
        fact(ui, "Controller", if c.pid_on { c.pid.name() } else { "filters only" }, "Form of the controller.");
        fact(ui, "Filter sections", &r.sections.len().to_string(), "Second order sections for the blocks of the design.");
        let limits = if r.u_min.is_finite() { format!("{} … {}", crate::kit::show_number(r.u_min), crate::kit::show_number(r.u_max)) } else { "none".into() };
        fact(ui, "Limits", &limits, "The output never leaves this range.");
        let bytes = 4 * (17 + 7 * r.sections.len());
        fact(ui, "Memory", &format!("about {bytes} bytes"), "State and coefficients in single precision.");
    }
    note(ui, "Exactly this calculation also runs in the simulation, so the chip does what the charts show.");
}

pub fn file_name(s: &State) -> String {
    s.set.language.file().to_string()
}

pub fn chart(ui: &mut Ui, s: &mut State, rect: Rect, id: Id) {
    let p = pal();
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.plot);
    let code = match s.code(s.set.language) {
        Ok(c) => c,
        Err(e) => return crate::charts::empty(ui, rect, "This design cannot become code yet", &e),
    };
    let job = highlight(&code, s.set.language);
    let lines = code.lines().count();
    ui.scope_builder(egui::UiBuilder::new().id_salt(id).max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let numbers: String = (1..=lines).map(|i| format!("{i}\n")).collect();
            let g = ui.painter().layout(numbers, code_font(), p.ink3, f32::INFINITY);
            let text = ui.painter().layout_job(job);
            let gutter = g.size().x + 18.0;
            let (r, _) = ui.allocate_exact_size(vec2(gutter + text.size().x + 24.0, text.size().y + 20.0), egui::Sense::hover());
            let numbers_at = pos2(r.left() + 8.0, r.top() + 8.0);
            ui.painter().galley(numbers_at, g, p.ink3);
            ui.painter().vline(r.left() + gutter - 2.0, r.top()..=r.bottom().max(rect.bottom()), Stroke::new(1.0, p.line));
            ui.painter().galley(pos2(r.left() + gutter + 8.0, r.top() + 8.0), text, p.ink);
        });
    });
}

/// In the title of the chart, where it covers no text.
pub fn copy_button(ui: &mut Ui, s: &mut State) {
    let clicked = quiet(ui, "Copy", "Puts the whole text on the clipboard.").clicked();
    if clicked && let Ok(t) = s.code(s.set.language) {
        ui.ctx().copy_text(t);
        s.tell(ui.ctx(), "Copied");
    }
}

const WORDS: &[&str] = &[
    "if", "else", "return", "for", "while", "static", "const", "float", "double", "void", "int", "bool", "struct", "typedef", "unsigned", "long", "fn", "let", "mut", "pub", "impl", "self",
    "Self", "use", "f32", "f64", "u32", "def", "class", "import", "from", "as", "in", "not", "and", "or", "None", "True", "False", "true", "false", "FUNCTION_BLOCK", "END_FUNCTION_BLOCK",
    "VAR", "VAR_INPUT", "VAR_OUTPUT", "END_VAR", "IF", "THEN", "ELSIF", "ELSE", "END_IF", "REAL", "LREAL", "BOOL", "INT", "ARRAY", "OF", "FOR", "TO", "DO", "END_FOR", "uint8_t", "uint16_t", "uint32_t",
    "end", "function", "new", "match", "break", "TIME", "CONSTANT",
];

/// Colours for comments, words and numbers. The same simple rules fit all the languages here.
pub fn highlight(code: &str, l: Language) -> LayoutJob {
    let p = pal();
    let font = code_font();
    let mut job = LayoutJob::default();
    let mut add = |s: &str, c: egui::Color32| job.append(s, 0.0, TextFormat { font_id: font.clone(), color: c, ..Default::default() });
    let (comment, word, number, plain) = (p.ink3, p.series[6], p.series[2], p.ink);
    let hash = matches!(l, Language::Python | Language::PythonCheck);
    let percent = l == Language::Matlab;
    let mut block: Option<&str> = None;
    for line in code.split_inclusive('\n') {
        if let Some(end) = block {
            add(line, comment);
            if line.contains(end) {
                block = None;
            }
            continue;
        }
        let t = line.trim_start();
        let opens = [("/*", "*/"), ("(*", "*)"), ("\"\"\"", "\"\"\"")].into_iter().find(|(a, _)| t.starts_with(a));
        if let Some((a, b)) = opens {
            add(line, comment);
            if !t[a.len()..].contains(b) {
                block = Some(b);
            }
            continue;
        }
        let cut = if hash {
            line.find('#')
        } else if percent {
            line.find('%')
        } else {
            line.find("//").or(line.find("(*")).or(line.find("/*"))
        };
        let (code, rest) = line.split_at(cut.unwrap_or(line.len()));
        if !hash && code.starts_with('#') {
            add(code, p.series[3]);
        } else {
            let mut word_start = 0;
            let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
            let bytes: Vec<(usize, char)> = code.char_indices().collect();
            let mut i = 0;
            while i < bytes.len() {
                let (at, c) = bytes[i];
                if is_word(c) {
                    word_start = at;
                    while i < bytes.len() && (is_word(bytes[i].1) || (matches!(bytes[i].1, '-' | '+') && i > 0 && matches!(bytes[i - 1].1, 'e' | 'E') && c.is_ascii_digit())) {
                        i += 1;
                    }
                    let end = bytes.get(i).map_or(code.len(), |b| b.0);
                    let w = &code[word_start..end];
                    add(w, if c.is_ascii_digit() { number } else if WORDS.contains(&w) { word } else { plain });
                } else {
                    add(&code[at..at + c.len_utf8()], p.ink2);
                    i += 1;
                }
            }
            let _ = word_start;
        }
        if !rest.is_empty() {
            add(rest, comment);
        }
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colouring_never_loses_a_character() {
        let s = State::new(Default::default(), Default::default());
        for l in Language::ALL {
            let code = s.code(l).unwrap();
            assert_eq!(highlight(&code, l).text, code, "{l:?}");
        }
        for odd in ["", "a", "/* x\ny */ b", "1e-5+x // ω", "\"\"\"doc\"\"\"\nx = 1.5e+3 # é"] {
            assert_eq!(highlight(odd, Language::C).text, odd);
            assert_eq!(highlight(odd, Language::Python).text, odd);
        }
    }
}
