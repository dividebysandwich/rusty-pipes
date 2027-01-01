//! The look of the desktop UI.
//!
//! The colours follow rusty-pipes.com: a deep navy background, neutral
//! slate surfaces and a copper accent, with a steel blue as the second
//! signal colour. Copper marks what sounds (drawn stops, assigned channels),
//! blue marks what connects or modifies (couplers, tremulants).
//!
//! Shapes: ordinary buttons are softly rounded; on/off chips are pills; and
//! stop tabs are square on the left with a rounded right edge and an accent
//! bar when drawn, like the tab of a stop key.

use eframe::egui;
use egui::{Color32, CornerRadius, Stroke};

/// The theme's colours for one brightness.
#[derive(Clone, Copy)]
pub struct Palette {
    /// Window background.
    pub background: Color32,
    /// Side and bottom panels.
    pub panel: Color32,
    /// Recessed areas: text fields, logs, the keyboard strip.
    pub sunken: Color32,
    /// Resting buttons and chips.
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_active: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_strong: Color32,
    pub text_muted: Color32,
    /// Copper: what sounds.
    pub accent: Color32,
    pub accent_hover: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    /// Copper that is readable as text on the background.
    pub accent_text: Color32,
    /// Steel blue: what connects or modifies.
    pub blue: Color32,
    pub on_blue: Color32,
    /// Recording, errors, overload.
    pub danger: Color32,
    pub warn: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub const DARK: Palette = Palette {
    background: rgb(0x0b, 0x12, 0x20),
    panel: rgb(0x0f, 0x18, 0x2a),
    sunken: rgb(0x07, 0x0c, 0x17),
    surface: rgb(0x1a, 0x25, 0x3b),
    surface_hover: rgb(0x23, 0x32, 0x50),
    surface_active: rgb(0x2b, 0x3e, 0x63),
    border: rgb(0x2a, 0x38, 0x55),
    text: rgb(0xd8, 0xdd, 0xe6),
    text_strong: rgb(0xf4, 0xf6, 0xfa),
    text_muted: rgb(0x93, 0x9d, 0xb0),
    accent: rgb(0xcd, 0x7f, 0x32),
    accent_hover: rgb(0xdb, 0x92, 0x4a),
    on_accent: rgb(0x1c, 0x10, 0x04),
    accent_text: rgb(0xe6, 0xa0, 0x5c),
    blue: rgb(0x4a, 0x7f, 0xd6),
    on_blue: rgb(0x05, 0x10, 0x24),
    danger: rgb(0xd6, 0x4b, 0x45),
    warn: rgb(0xe0, 0xb0, 0x4a),
};

pub const LIGHT: Palette = Palette {
    background: rgb(0xf3, 0xf5, 0xf9),
    panel: rgb(0xe9, 0xed, 0xf4),
    sunken: rgb(0xff, 0xff, 0xff),
    surface: rgb(0xdd, 0xe3, 0xee),
    surface_hover: rgb(0xcf, 0xd8, 0xe8),
    surface_active: rgb(0xbf, 0xcb, 0xe0),
    border: rgb(0xc2, 0xcb, 0xdb),
    text: rgb(0x24, 0x2c, 0x3c),
    text_strong: rgb(0x10, 0x1a, 0x33),
    text_muted: rgb(0x66, 0x70, 0x85),
    accent: rgb(0xc4, 0x74, 0x26),
    accent_hover: rgb(0xb0, 0x66, 0x1f),
    on_accent: rgb(0xff, 0xff, 0xff),
    accent_text: rgb(0x9a, 0x55, 0x12),
    blue: rgb(0x1e, 0x3a, 0x8a),
    on_blue: rgb(0xff, 0xff, 0xff),
    danger: rgb(0xc0, 0x39, 0x2b),
    warn: rgb(0xa8, 0x6a, 0x00),
};

/// Corner radius of ordinary buttons and fields.
pub const RADIUS: u8 = 6;
/// Corner radius of groups, windows and menus.
pub const RADIUS_LARGE: u8 = 10;

/// A stop tab: square towards the accent bar, rounded away from it.
pub const TAB_SHAPE: CornerRadius = CornerRadius {
    nw: 2,
    sw: 2,
    ne: 9,
    se: 9,
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

/// The palette matching what `ui` currently shows.
pub fn current(ui: &egui::Ui) -> &'static Palette {
    palette(ui.visuals().dark_mode)
}

/// `color` laid over `base` with the given strength (0 = base, 1 = color).
pub fn blend(base: Color32, color: Color32, strength: f32) -> Color32 {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * strength).round() as u8;
    Color32::from_rgb(
        mix(base.r(), color.r()),
        mix(base.g(), color.g()),
        mix(base.b(), color.b()),
    )
}

fn visuals(dark: bool) -> egui::Visuals {
    let p = palette(dark);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let radius = CornerRadius::same(RADIUS);
    let large = CornerRadius::same(RADIUS_LARGE);

    v.panel_fill = p.background;
    v.window_fill = p.panel;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = large;
    v.menu_corner_radius = large;
    v.extreme_bg_color = p.sunken;
    v.faint_bg_color = blend(p.background, p.surface, 0.5);
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.danger;
    v.slider_trailing_fill = true;

    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.on_accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.surface;
    w.inactive.weak_bg_fill = p.surface;
    // A faint outline keeps empty checkboxes and resting buttons legible.
    w.inactive.bg_stroke = Stroke::new(1.0, blend(p.surface, p.border, 0.6));
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = radius;

    w.hovered.bg_fill = p.surface_hover;
    w.hovered.weak_bg_fill = p.surface_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, blend(p.border, p.accent, 0.6));
    w.hovered.fg_stroke = Stroke::new(1.5, p.text_strong);
    w.hovered.corner_radius = radius;

    w.active.bg_fill = p.surface_active;
    w.active.weak_bg_fill = p.surface_active;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(2.0, p.text_strong);
    w.active.corner_radius = radius;

    w.open.bg_fill = p.surface_hover;
    w.open.weak_bg_fill = p.surface_hover;
    w.open.bg_stroke = Stroke::new(1.0, p.border);
    w.open.fg_stroke = Stroke::new(1.0, p.text_strong);
    w.open.corner_radius = radius;

    v
}

/// Installs the theme for both brightnesses and switches to `dark` or light.
pub fn apply(ctx: &egui::Context, dark: bool) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false));
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.item_spacing = egui::vec2(8.0, 4.0);
    });
}

/// Which signal colour a toggle uses.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    /// Copper: it sounds.
    Sounding,
    /// Blue: it connects or modifies.
    Linking,
    /// Red: armed or recording.
    Alert,
}

impl Tone {
    fn color(self, p: &Palette) -> Color32 {
        match self {
            Tone::Sounding => p.accent,
            Tone::Linking => p.blue,
            Tone::Alert => p.danger,
        }
    }
}

/// A full-width stop tab: quiet when off, and when on tinted in its tone
/// with an accent bar along the square edge.
pub fn tab_toggle(ui: &mut egui::Ui, text: &str, on: bool, tone: Tone) -> egui::Response {
    let p = current(ui);
    let size = egui::vec2(ui.available_width(), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let color = tone.color(p);
    let base = if response.is_pointer_button_down_on() {
        p.surface_active
    } else if response.hovered() {
        p.surface_hover
    } else {
        p.surface
    };
    let fill = if on { blend(base, color, 0.28) } else { base };
    let painter = ui.painter();
    painter.rect_filled(rect, TAB_SHAPE, fill);
    if on {
        let bar = egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + 3.0, rect.max.y));
        painter.rect_filled(bar, CornerRadius::same(1), color);
    }
    let text_color = if on { p.text_strong } else { p.text };
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = painter.layout_no_wrap(text.to_owned(), font, text_color);
    let text_pos = egui::pos2(rect.min.x + 11.0, rect.center().y - galley.size().y / 2.0);
    painter
        .with_clip_rect(rect.shrink2(egui::vec2(6.0, 0.0)))
        .galley(text_pos, galley, text_color);
    response
}

/// A compact pill that is filled in its tone when on (pistons, Set, mode).
pub fn pill(ui: &mut egui::Ui, text: &str, on: bool, tone: Tone) -> egui::Response {
    let p = current(ui);
    let color = tone.color(p);
    let label = if on {
        egui::RichText::new(text)
            .strong()
            .color(if tone == Tone::Linking { p.on_blue } else { p.on_accent })
    } else {
        egui::RichText::new(text)
    };
    let mut button = egui::Button::new(label).corner_radius(CornerRadius::same(255));
    if on {
        button = button.fill(color);
    }
    ui.add(button)
}
