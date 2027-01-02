//! The picture of a piano that shows which keys are held, and on which MIDI channel.

use eframe::egui;
use egui::{Color32, CornerRadius, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};
use rust_i18n::t;
use std::collections::HashMap;

use crate::gui_theme::{blend, current};

const LOW_NOTE: u8 = 21; // A0
const HIGH_NOTE: u8 = 108; // C8

// The proportions of real keys, in widths of a natural.
const NATURAL_LENGTH: f32 = 6.4;
const SHARP_WIDTH: f32 = 0.58;
/// As a part of the length of a natural.
const SHARP_LENGTH: f32 = 0.63;

const MIN_HEIGHT: f32 = 50.0;
const LABEL_HEIGHT: f32 = 15.0;

// The same as in the web UI.
const NATURAL_COLOR: Color32 = Color32::from_rgb(0xe9, 0xeb, 0xef);
const SHARP_COLOR: Color32 = Color32::from_rgb(0x1b, 0x1d, 0x22);

/// Those of the first channels. The web UI gives them to the manuals (`web/src/shared/keys.rs`).
const CHANNEL_COLORS: [Color32; 10] = [
    Color32::from_rgb(255, 0, 0),     // Red
    Color32::from_rgb(255, 165, 0),   // Orange
    Color32::from_rgb(255, 255, 0),   // Yellow
    Color32::from_rgb(0, 255, 0),     // Lime green
    Color32::from_rgb(0, 255, 255),   // Cyan
    Color32::from_rgb(0, 0, 255),     // Blue
    Color32::from_rgb(128, 0, 128),   // Purple
    Color32::from_rgb(255, 0, 255),   // Magenta
    Color32::from_rgb(255, 192, 203), // Pink
    Color32::from_rgb(139, 69, 19),   // Brown
];
/// That of all channels after them. It has to differ from both kinds of keys.
const OTHER_COLOR: Color32 = Color32::from_rgb(0x80, 0x88, 0x98);

fn channel_color(channel: u8) -> Color32 {
    let color = CHANNEL_COLORS.get(channel as usize);
    color.copied().unwrap_or(OTHER_COLOR)
}

/// Where a key lies, in widths of a natural from the left end of its octave, and whether it
/// is a sharp. As on a real piano, the sharps are not centred between their naturals: they
/// leave the same width free of each natural between C and E, and between F and B.
fn place_in_octave(pitch_class: u8) -> (f32, bool) {
    // The group's first natural, its naturals, and the key's place among all keys of the group
    let (start, naturals, at) = match pitch_class {
        0..=4 => (0.0, 3.0, pitch_class),
        _ => (3.0, 4.0, pitch_class - 5),
    };
    let before = (at / 2) as f32;
    if at % 2 == 0 {
        return (start + before, false);
    }
    let free = (naturals - (naturals - 1.0) * SHARP_WIDTH) / naturals;
    (start + (before + 1.0) * free + before * SHARP_WIDTH, true)
}

/// The left edge of a key in widths of a natural, and whether it is a sharp.
fn place(note: u8) -> (f32, bool) {
    let (x, is_sharp) = place_in_octave(note % 12);
    ((note / 12) as f32 * 7.0 + x, is_sharp)
}

fn key_rect(area: Rect, note: u8) -> (Rect, bool) {
    let (first, _) = place(LOW_NOTE);
    let unit = area.width() / (place(HIGH_NOTE).0 + 1.0 - first);
    let (x, is_sharp) = place(note);
    let (width, length) = if is_sharp {
        (SHARP_WIDTH, SHARP_LENGTH)
    } else {
        (1.0, 1.0)
    };
    let corner = pos2(area.left() + (x - first) * unit, area.top());
    let size = vec2(width * unit, length * area.height());
    (Rect::from_min_size(corner, size), is_sharp)
}

/// Tells which channel each color stands for, from right to left.
pub fn draw_legend(ui: &mut egui::Ui) {
    let muted = current(ui).text_muted;
    let border = current(ui).border;
    let named = CHANNEL_COLORS.iter().enumerate();
    let mut entries: Vec<_> = named.map(|(i, &c)| (c, (i + 1).to_string())).collect();
    entries.push((OTHER_COLOR, format!("{}–16", CHANNEL_COLORS.len() + 1)));

    ui.spacing_mut().item_spacing.x = 4.0;
    for (color, text) in entries.into_iter().rev() {
        ui.label(egui::RichText::new(text).small().color(muted));
        let (swatch, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
        let stroke = Stroke::new(1.0, border);
        let radius = CornerRadius::same(2);
        ui.painter().rect(swatch, radius, color, stroke, StrokeKind::Outside);
        ui.add_space(5.0);
    }
    let title = egui::RichText::new(t!("console.channel")).small().color(muted);
    ui.add(egui::Label::new(title).truncate());
}

/// Draws the piano in the space that is left. `active_notes` has the channels that hold
/// each note.
pub fn draw_piano(ui: &mut egui::Ui, active_notes: &HashMap<u8, Vec<u8>>) {
    let width = ui.available_width();
    let naturals = place(HIGH_NOTE).0 + 1.0 - place(LOW_NOTE).0;
    let longest = (width / naturals * NATURAL_LENGTH).max(MIN_HEIGHT);
    let height = (ui.available_height() - LABEL_HEIGHT).clamp(MIN_HEIGHT, longest);
    let (response, painter) =
        ui.allocate_painter(vec2(width, height + LABEL_HEIGHT), egui::Sense::hover());
    let area = Rect::from_min_size(response.rect.min, vec2(width, height));
    let label_color = current(ui).text_muted;

    // The sharps lie on top of the naturals.
    for draws_sharps in [false, true] {
        for note in LOW_NOTE..=HIGH_NOTE {
            let (rect, is_sharp) = key_rect(area, note);
            if is_sharp != draws_sharps {
                continue;
            }
            let rest = if is_sharp { SHARP_COLOR } else { NATURAL_COLOR };
            let radius = CornerRadius {
                sw: 2,
                se: 2,
                ..CornerRadius::ZERO
            };
            painter.rect_filled(rect, radius, rest);
            let channels = active_notes.get(&note).map_or(&[][..], Vec::as_slice);
            let slice = vec2(rect.width(), rect.height() / channels.len().max(1) as f32);
            for (i, &channel) in channels.iter().enumerate() {
                let corner: Pos2 = rect.min + vec2(0.0, i as f32 * slice.y);
                let is_last = i + 1 == channels.len();
                let radius = if is_last { radius } else { CornerRadius::ZERO };
                painter.rect_filled(Rect::from_min_size(corner, slice), radius, channel_color(channel));
            }
            let edge = if is_sharp {
                Color32::BLACK
            } else {
                blend(NATURAL_COLOR, SHARP_COLOR, 0.75)
            };
            painter.rect_stroke(rect, radius, Stroke::new(1.0, edge), StrokeKind::Middle);

            if note % 12 == 0 {
                painter.text(
                    pos2(rect.center().x, area.bottom() + 8.0),
                    egui::Align2::CENTER_CENTER,
                    format!("C{}", note / 12 - 1),
                    egui::FontId::proportional(10.0),
                    label_color,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect::from_min_size(pos2(10.0, 0.0), vec2(1040.0, 100.0)) // 20 for each natural
    }

    #[test]
    fn the_naturals_fill_the_width_evenly() {
        let all = (LOW_NOTE..=HIGH_NOTE).map(|note| key_rect(area(), note));
        let naturals: Vec<Rect> = all.filter(|key| !key.1).map(|key| key.0).collect();
        assert_eq!(naturals.len(), 52);
        for (i, rect) in naturals.iter().enumerate() {
            assert!((rect.left() - (10.0 + i as f32 * 20.0)).abs() < 0.01);
            assert!((rect.width() - 20.0).abs() < 0.01);
        }
    }

    #[test]
    fn the_sharps_lie_over_the_edge_of_their_naturals() {
        // How far the middle of C#, D#, F#, G# and A# is from the edge below it
        let offsets = [61, 63, 66, 68, 70].map(|note| {
            let (sharp, is_sharp) = key_rect(area(), note);
            let (natural, _) = key_rect(area(), note - 1);
            assert!(is_sharp && sharp.height() < natural.height());
            sharp.center().x - natural.right()
        });
        assert!(offsets[0] < -1.0 && offsets[2] < -1.0);
        assert!((offsets[0] + offsets[1]).abs() < 0.01);
        assert!((offsets[2] + offsets[4]).abs() < 0.01);
        assert!(offsets[3].abs() < 0.01);
    }

    #[test]
    fn every_channel_has_a_color_of_the_legend() {
        assert_eq!(channel_color(0), CHANNEL_COLORS[0]);
        assert_eq!(channel_color(9), CHANNEL_COLORS[9]);
        assert!((10..16).all(|channel| channel_color(channel) == OTHER_COLOR));
    }
}
