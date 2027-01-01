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
use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::config;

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

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowTheme {
    /// Changes with the system
    #[default]
    System,
    Light,
    Dark,
}

impl From<WindowTheme> for egui::ThemePreference {
    fn from(theme: WindowTheme) -> Self {
        match theme {
            WindowTheme::System => Self::System,
            WindowTheme::Light => Self::Light,
            WindowTheme::Dark => Self::Dark,
        }
    }
}

/// Gives a new window the colours for both brightnesses and the saved theme.
pub fn apply(ctx: &egui::Context) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false));
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.item_spacing = egui::vec2(8.0, 4.0);
    });
    let theme = config::load_settings().map_or_else(|_| WindowTheme::default(), |s| s.theme);
    ctx.set_theme(theme);
    #[cfg(target_os = "linux")]
    portal::follow_system(ctx);
}

/// Draws the button with the choice of themes.
pub fn draw_theme_button(ui: &mut egui::Ui) {
    let mut preference = ui.ctx().options(|options| options.theme_preference);
    let icon = if ui.visuals().dark_mode {
        "🌙"
    } else {
        "☀"
    };
    let button = ui.menu_button(icon, |ui| {
        for (theme, name) in [
            (WindowTheme::System, t!("gui.theme_system")),
            (WindowTheme::Light, t!("gui.theme_light")),
            (WindowTheme::Dark, t!("gui.theme_dark")),
        ] {
            if ui
                .radio_value(&mut preference, theme.into(), name)
                .clicked()
            {
                ui.ctx().set_theme(theme);
                config::update_settings_later(move |settings| settings.theme = theme);
                ui.close();
            }
        }
    });
    button.response.on_hover_text(t!("gui.theme_title"));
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

// --- Building blocks for forms and dialogs ---

/// A titled card: the unit a form or dialog is laid out in.
pub fn card<R>(
    ui: &mut egui::Ui,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let p = current(ui);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(RADIUS_LARGE))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(
                    egui::RichText::new(title.to_uppercase())
                        .small()
                        .strong()
                        .color(p.accent_text),
                );
                ui.add_space(6.0);
            }
            add_contents(ui)
        })
        .inner
}

/// A form field: a quiet label above its control.
pub fn field<R>(
    ui: &mut egui::Ui,
    label: &str,
    tooltip: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let p = current(ui);
    let text = egui::RichText::new(label.trim_end_matches(':')).color(p.text_muted);
    let response = ui.label(text);
    if !tooltip.is_empty() {
        response.on_hover_text(tooltip);
    }
    let result = add_contents(ui);
    ui.add_space(8.0);
    result
}

/// The one button a screen is about: filled copper.
pub fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let p = current(ui);
    let label = egui::RichText::new(text).strong().size(16.0).color(p.on_accent);
    let button = egui::Button::new(label)
        .fill(p.accent)
        .corner_radius(CornerRadius::same(RADIUS + 2))
        .min_size(egui::vec2(150.0, 36.0));
    ui.add_enabled(enabled, button)
}

/// A secondary button of the same height as the primary one.
pub fn secondary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let button = egui::Button::new(egui::RichText::new(text).size(15.0))
        .corner_radius(CornerRadius::same(RADIUS + 2))
        .min_size(egui::vec2(90.0, 36.0));
    ui.add(button)
}

/// An on/off switch: a pill with a sliding knob, copper when on.
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let p = current(ui);
    let size = egui::vec2(34.0, 18.0);
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(response.id, *on);
        let track = blend(p.surface_active, p.accent, t);
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(255), track);
        if response.hovered() {
            painter.rect_stroke(
                rect,
                CornerRadius::same(255),
                Stroke::new(1.0, p.accent_hover),
                egui::StrokeKind::Inside,
            );
        }
        let radius = rect.height() / 2.0 - 3.0;
        let x = egui::lerp((rect.left() + radius + 3.0)..=(rect.right() - radius - 3.0), t);
        painter.circle_filled(egui::pos2(x, rect.center().y), radius, p.text_strong);
    }
    response
}

/// A switch with its label to the right; clicking the label toggles too.
pub fn labeled_switch(ui: &mut egui::Ui, on: &mut bool, label: &str, tooltip: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= switch(ui, on).changed();
        let response = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
        if response.clicked() {
            *on = !*on;
            changed = true;
        }
        if !tooltip.is_empty() {
            response.on_hover_text(tooltip);
        }
    });
    changed
}

/// A small rounded label for a state or a value (for example a bound MIDI event).
pub fn chip(ui: &mut egui::Ui, text: &str, tone: Option<Tone>) -> egui::Response {
    let p = current(ui);
    let (fill, color) = match tone {
        Some(tone) => (blend(p.surface, tone.color(p), 0.28), p.text_strong),
        None => (p.surface, p.text_muted),
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(255))
        .inner_margin(egui::Margin::symmetric(9, 2))
        .show(ui, |ui| ui.label(egui::RichText::new(text).color(color)))
        .response
}

/// The Rusty Pipes mark: a rank of organ pipes, drawn in copper.
pub fn pipes_mark(ui: &mut egui::Ui, height: f32) {
    let p = current(ui);
    let heights = [0.45, 0.62, 0.8, 1.0, 0.8, 0.62, 0.45];
    let pipe_width = height * 0.16;
    let gap = height * 0.07;
    let width = heights.len() as f32 * (pipe_width + gap) - gap;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();
    for (i, h) in heights.iter().enumerate() {
        let x = rect.left() + i as f32 * (pipe_width + gap);
        let top = rect.bottom() - height * h;
        let pipe = egui::Rect::from_min_max(
            egui::pos2(x, top),
            egui::pos2(x + pipe_width, rect.bottom()),
        );
        let color = if i == 3 { p.accent_hover } else { p.accent };
        painter.rect_filled(
            pipe,
            CornerRadius {
                nw: 3,
                ne: 3,
                sw: 1,
                se: 1,
            },
            color,
        );
        // The mouth of the pipe.
        let mouth_y = rect.bottom() - height * 0.16;
        painter.line_segment(
            [
                egui::pos2(x + pipe_width * 0.2, mouth_y),
                egui::pos2(x + pipe_width * 0.8, mouth_y),
            ],
            Stroke::new(1.5, p.background),
        );
    }
}

/// One MIDI-learn slot. Shows "learn" when empty, the bound event as a
/// tinted chip, or a red "listening" state. Clicking it starts learning.
pub fn learn_slot(
    ui: &mut egui::Ui,
    bound: Option<&str>,
    listening: bool,
    learn_text: &str,
    listening_text: &str,
    tone: Tone,
) -> egui::Response {
    let p = current(ui);
    let pill_shape = CornerRadius::same(255);
    let width = 170.0;
    let button = if listening {
        egui::Button::new(
            egui::RichText::new(format!("● {}", listening_text))
                .strong()
                .color(p.text_strong),
        )
        .fill(blend(p.surface, p.danger, 0.55))
        .stroke(Stroke::new(1.0, p.danger))
    } else if let Some(event) = bound {
        egui::Button::new(egui::RichText::new(event).color(p.text_strong))
            .fill(blend(p.surface, tone.color(p), 0.3))
            .stroke(Stroke::new(1.0, blend(p.border, tone.color(p), 0.7)))
    } else {
        egui::Button::new(egui::RichText::new(learn_text).color(p.text_muted))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, p.border))
    };
    ui.add_sized(
        [width, 24.0],
        button
            .corner_radius(pill_shape)
            .wrap_mode(egui::TextWrapMode::Truncate),
    )
}

/// A quiet round button for a secondary action in a row (remove, clear).
pub fn icon_button(ui: &mut egui::Ui, icon: &str, tooltip: &str) -> egui::Response {
    let p = current(ui);
    ui.add(
        egui::Button::new(egui::RichText::new(icon).color(p.text_muted))
            .fill(Color32::TRANSPARENT)
            .corner_radius(CornerRadius::same(255))
            .min_size(egui::vec2(24.0, 24.0)),
    )
    .on_hover_text(tooltip)
}

/// egui doesn't know the theme of the system on Linux, the desktop portal does.
#[cfg(target_os = "linux")]
mod portal {
    use eframe::egui;
    use std::sync::{Mutex, Once};
    use zbus::{
        blocking::{Connection, Proxy},
        zvariant::{OwnedValue, Value},
    };

    const NAMESPACE: &str = "org.freedesktop.appearance";
    const KEY: &str = "color-scheme";

    struct Followed {
        window: Option<egui::Context>,
        theme: Option<egui::Theme>,
    }

    static FOLLOWED: Mutex<Followed> = Mutex::new(Followed {
        window: None,
        theme: None,
    });

    impl Followed {
        fn apply(&self) {
            if let (Some(ctx), Some(theme)) = (&self.window, self.theme) {
                ctx.options_mut(|options| options.fallback_theme = theme);
                ctx.request_repaint();
            }
        }
    }

    pub fn follow_system(ctx: &egui::Context) {
        let mut followed = FOLLOWED.lock().unwrap();
        followed.window = Some(ctx.clone());
        followed.apply();
        drop(followed);

        static WATCHER: Once = Once::new();
        WATCHER.call_once(|| {
            // The portal may have to start first, which the window doesn't wait for
            std::thread::spawn(|| {
                if let Err(e) = watch() {
                    log::info!("The theme of the system is unknown: {}", e);
                }
            });
        });
    }

    fn watch() -> zbus::Result<()> {
        let connection = Connection::session()?;
        let settings = Proxy::new(
            &connection,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )?;
        let changes = settings.receive_signal("SettingChanged")?;
        // Older portals only have "Read", which packs the value twice
        let current: zbus::Result<OwnedValue> = settings
            .call("ReadOne", &(NAMESPACE, KEY))
            .or_else(|_| settings.call("Read", &(NAMESPACE, KEY)));
        match current {
            Ok(value) => use_scheme(&value),
            // It can still tell about a change later
            Err(e) => log::info!("The theme of the system is unknown: {}", e),
        }
        for change in changes {
            let body = change.body();
            if let Ok((NAMESPACE, KEY, value)) = body.deserialize::<(&str, &str, Value)>() {
                use_scheme(&value);
            }
        }
        Ok(())
    }

    fn use_scheme(value: &Value) {
        if let Some(theme) = to_theme(value) {
            let mut followed = FOLLOWED.lock().unwrap();
            followed.theme = Some(theme);
            followed.apply();
        }
    }

    pub(super) fn to_theme(value: &Value) -> Option<egui::Theme> {
        match value {
            Value::Value(inner) => to_theme(inner),
            Value::U32(1) => Some(egui::Theme::Dark),
            // 2 is light, 0 no preference, which browsers show as light too
            Value::U32(_) => Some(egui::Theme::Light),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn the_scheme_of_the_portal_becomes_a_theme() {
        use super::portal::to_theme;
        use eframe::egui::Theme;
        use zbus::zvariant::Value;

        assert_eq!(to_theme(&Value::U32(1)), Some(Theme::Dark));
        assert_eq!(to_theme(&Value::U32(2)), Some(Theme::Light));
        assert_eq!(to_theme(&Value::U32(0)), Some(Theme::Light));
        let packed = Value::Value(Box::new(Value::U32(1)));
        assert_eq!(to_theme(&packed), Some(Theme::Dark));
        assert_eq!(to_theme(&Value::from("dark")), None);
    }
}
