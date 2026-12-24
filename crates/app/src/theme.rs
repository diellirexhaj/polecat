//! Colours, fonts and spacing. Colour always means data; the frame around it stays neutral.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, Style, TextStyle, Visuals};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    #[default]
    Dark,
    Light,
    Contrast,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::Dark, Look::Light, Look::Contrast];

    pub fn name(self) -> &'static str {
        match self {
            Look::Dark => "Dark",
            Look::Light => "Light",
            Look::Contrast => "High contrast",
        }
    }
}

pub struct Palette {
    pub dark: bool,
    /// Behind everything.
    pub back: Color32,
    /// Panels.
    pub panel: Color32,
    /// Title strips and bars.
    pub bar: Color32,
    /// Buttons and fields.
    pub field: Color32,
    pub hover: Color32,
    /// Area of a chart.
    pub plot: Color32,
    pub grid: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub ink2: Color32,
    pub ink3: Color32,
    /// Fixed order: see [`Role`].
    pub series: [Color32; 8],
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
}

const fn c(x: u32) -> Color32 {
    Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8)
}

static DARK: Palette = Palette {
    dark: true,
    back: c(0x070a0c),
    panel: c(0x0e1317),
    bar: c(0x141b20),
    field: c(0x1b242b),
    hover: c(0x26323b),
    plot: c(0x0a0e11),
    grid: c(0x182026),
    line: c(0x232d35),
    ink: c(0xe3eaef),
    ink2: c(0xa9b6c0),
    ink3: c(0x7e8c97),
    series: [c(0x338ced), c(0xe76624), c(0x00a888), c(0xd28e05), c(0xe24d8b), c(0x0aac23), c(0x9887ef), c(0xeb6263)],
    good: c(0x0aac23),
    warn: c(0xfbb315),
    bad: c(0xf0595a),
};

static LIGHT: Palette = Palette {
    dark: false,
    back: c(0xd5dade),
    panel: c(0xf6f8f9),
    bar: c(0xe9edf0),
    field: c(0xffffff),
    hover: c(0xdfe5e9),
    plot: c(0xffffff),
    grid: c(0xe9edf0),
    line: c(0xcdd4d9),
    ink: c(0x12181c),
    ink2: c(0x3f4b54),
    ink3: c(0x5f6c76),
    series: [c(0x257de0), c(0xf47230), c(0x00b894), c(0xf2a600), c(0xee7fac), c(0x008a17), c(0x6a4ce2), c(0xec4647)],
    good: c(0x008a17),
    warn: c(0xb87700),
    bad: c(0xc92a2b),
};

static CONTRAST: Palette = Palette {
    dark: true,
    back: c(0x000000),
    panel: c(0x000000),
    bar: c(0x101010),
    field: c(0x1c1c1c),
    hover: c(0x3a3a3a),
    plot: c(0x000000),
    grid: c(0x2c2c2c),
    line: c(0x7a7a7a),
    ink: c(0xffffff),
    ink2: c(0xf0f0f0),
    ink3: c(0xd0d0d0),
    series: [c(0x5aa9ff), c(0xff8a4a), c(0x1fd9b4), c(0xffc53d), c(0xff86b8), c(0x4be362), c(0xb9acff), c(0xff8f90)],
    good: c(0x4be362),
    warn: c(0xffc53d),
    bad: c(0xff8f90),
};

static NOW: AtomicU8 = AtomicU8::new(0);

/// The palette in use.
pub fn pal() -> &'static Palette {
    match NOW.load(Ordering::Relaxed) {
        1 => &LIGHT,
        2 => &CONTRAST,
        _ => &DARK,
    }
}

/// What a line stands for. The colour belongs to the meaning and is the same in every chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The design as calculated.
    Ideal,
    /// The same design on a chip, with all the limits.
    Real,
    /// Measured on the machine.
    Measured,
    /// Kept designs, in the order they were kept.
    Kept(usize),
    /// The machine without a controller.
    Plant,
    /// Wanted value.
    Reference,
    /// Complementary sensitivity, only next to the sensitivity.
    Second,
}

impl Role {
    pub fn color(self) -> Color32 {
        let p = pal();
        match self {
            Role::Ideal => p.series[0],
            Role::Real => p.series[1],
            Role::Measured => p.series[2],
            Role::Kept(i) => p.series[3 + i.min(4)],
            Role::Second => p.series[4],
            Role::Plant => p.ink3,
            Role::Reference => p.ink2,
        }
    }
}

/// How many kept designs can be drawn at once. More would need colours that look alike.
pub const MOST_KEPT: usize = 4;

pub fn fade(c: Color32, part: f32) -> Color32 {
    c.gamma_multiply(part)
}

pub fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::empty();
    let mut add = |name: &str, bytes: &'static [u8]| {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add("Inter", include_bytes!("../assets/Inter-Regular.ttf"));
    add("Inter Medium", include_bytes!("../assets/Inter-Medium.ttf"));
    add("Hack", include_bytes!("../assets/Hack-Regular.ttf"));
    f.families.insert(FontFamily::Proportional, vec!["Inter".into(), "Hack".into()]);
    f.families.insert(FontFamily::Monospace, vec!["Hack".into(), "Inter".into()]);
    f.families.insert(FontFamily::Name("medium".into()), vec!["Inter Medium".into(), "Hack".into()]);
    f
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn text(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn apply(ctx: &egui::Context, look: Look) {
    NOW.store(look as u8, Ordering::Relaxed);
    let p = pal();
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| style(s, p));
}

fn style(s: &mut Style, p: &Palette) {
    s.text_styles = [
        (TextStyle::Small, text(11.0)),
        (TextStyle::Body, text(12.5)),
        (TextStyle::Button, text(12.5)),
        (TextStyle::Heading, medium(16.0)),
        (TextStyle::Monospace, mono(11.5)),
    ]
    .into();
    let sp = &mut s.spacing;
    sp.item_spacing = egui::vec2(6.0, 4.0);
    sp.button_padding = egui::vec2(8.0, 3.0);
    sp.interact_size = egui::vec2(28.0, 22.0);
    sp.menu_margin = Margin::same(6);
    sp.window_margin = Margin::same(14);
    sp.combo_width = 60.0;
    sp.tooltip_width = 320.0;
    sp.icon_width = 14.0;
    sp.icon_width_inner = 8.0;
    sp.slider_rail_height = 3.0;
    sp.scroll = egui::style::ScrollStyle::thin();
    s.interaction.selectable_labels = false;
    s.interaction.tooltip_delay = 0.35;
    s.animation_time = 0.08;

    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.override_text_color = None;
    v.weak_text_color = Some(p.ink3);
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = CornerRadius::same(4);
    v.window_shadow = Shadow { offset: [0, 10], blur: 34, spread: 0, color: Color32::from_black_alpha(if p.dark { 150 } else { 50 }) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if p.dark { 130 } else { 40 }) };
    v.extreme_bg_color = p.plot;
    v.text_edit_bg_color = Some(p.plot);
    v.faint_bg_color = p.bar;
    v.hyperlink_color = p.series[0];
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    v.selection.bg_fill = fade(p.ink, if p.dark { 0.24 } else { 0.16 });
    v.selection.stroke = Stroke::new(1.0, p.ink);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.45 };
    let r = CornerRadius::same(3);
    let set = |w: &mut egui::style::WidgetVisuals, fill: Color32, line: Color32, ink: Color32| {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, line);
        w.fg_stroke = Stroke::new(1.0, ink);
        w.corner_radius = r;
        w.expansion = 0.0;
    };
    let w = &mut v.widgets;
    set(&mut w.noninteractive, p.panel, p.line, p.ink2);
    set(&mut w.inactive, p.field, if p.dark { p.field } else { p.line }, p.ink);
    set(&mut w.hovered, p.hover, p.ink3, p.ink);
    set(&mut w.active, p.hover, p.ink, p.ink);
    set(&mut w.open, p.hover, p.line, p.ink);
    s.visuals = v;
}

/// Drawn by `tools/icon.py`.
#[cfg(not(target_arch = "wasm32"))]
pub fn window_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default()
}
