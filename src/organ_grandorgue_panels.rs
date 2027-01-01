//! Reads the panels of a GrandOrgue definition into the console graphics
//! model.
//!
//! Elements with their own images are placed exactly as the definition says.
//! Elements that rely on GrandOrgue's built-in artwork are placed by the same
//! layout rules (jambs left and right of the keyboards, pistons below the
//! manuals) and drawn generically by the UI.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::console_graphics::{
    ConsoleGraphics, ImageLocator, ImageRef, Panel, PanelButton, PanelElement, PanelEnclosure,
    PanelFill, PanelImage, PanelKey, PanelKeyboard, PanelLabel, PanelRect, PanelTarget, PanelText,
    parse_color,
};
use crate::organ::{ConsoleElement, Organ};
use crate::organ_grandorgue::{Ini, Props, prop, prop_flag, section};

/// A manual of the definition, in the order of `Organ::manuals`.
pub(crate) struct ManualRefs {
    /// Number in the definition (0 is the pedal).
    pub number: usize,
    /// Object numbers, in the order the manual lists them.
    pub stops: Vec<String>,
    pub couplers: Vec<String>,
    pub divisionals: Vec<String>,
    pub first_midi: i32,
    pub key_count: i32,
}

/// What the console model knows about the objects panels refer to.
pub(crate) struct ConsoleRefs {
    pub manuals: Vec<ManualRefs>,
    /// Switch number -> the elements it drives.
    pub switch_users: HashMap<String, Vec<ConsoleElement>>,
}

/// A switch that drives more elements than this is not a control of its
/// own (typically the blower) and is shown without being operable.
const MAX_SWITCH_USERS: usize = 6;

// Sizes of GrandOrgue's built-in artwork.
const DRAWSTOP_SIZE: (i32, i32) = (65, 65);
const PISTON_SIZE: (i32, i32) = (32, 32);
const ENCLOSURE_SIZE: (i32, i32) = (46, 61);
const LABEL_SIZE: (i32, i32) = (80, 25);
const ROW_GAP: i32 = 12;
/// Points to pixels.
const FONT_SCALE: f32 = 96.0 / 72.0;

/// A value that is present, even if empty (`DispLabelText=` means "no text").
fn raw(props: &Props, key: &str) -> Option<String> {
    props
        .get(key)
        .or_else(|| props.get(&key.to_lowercase()))
        .map(|v| v.as_deref().unwrap_or("").trim().replace("__HASH__", "#"))
}

fn int(props: &Props, key: &str, default: i32) -> i32 {
    prop(props, key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn flag(props: &Props, key: &str, default: bool) -> bool {
    match prop(props, key) {
        Some(v) => v.eq_ignore_ascii_case("Y"),
        None => default,
    }
}

fn font_size(props: &Props, key: &str, default: f32) -> f32 {
    let points = match prop(props, key) {
        Some(v) => match v.to_uppercase().as_str() {
            "SMALL" => 6.0,
            "NORMAL" => 7.0,
            "LARGE" => 10.0,
            other => other.parse().unwrap_or(default),
        },
        None => default,
    };
    points * FONT_SCALE
}

fn color(props: &Props, key: &str, default: [u8; 3]) -> [u8; 3] {
    prop(props, key)
        .and_then(|v| parse_color(&v))
        .unwrap_or(default)
}

fn screen_size(props: &Props, key: &str, horizontal: bool) -> i32 {
    let Some(value) = prop(props, key) else {
        return if horizontal { 1007 } else { 663 };
    };
    let named = match value.to_uppercase().as_str() {
        "SMALL" => Some((800, 500)),
        "MEDIUM" => Some((1007, 663)),
        "MEDIUM LARGE" => Some((1263, 855)),
        "LARGE" => Some((1583, 1095)),
        _ => None,
    };
    match named {
        Some((w, h)) => {
            if horizontal {
                w
            } else {
                h
            }
        }
        None => value.parse().unwrap_or(if horizontal { 1007 } else { 663 }),
    }
}

/// Display metrics of a panel (`[Organ]` or `[PanelNNN]`).
struct Metrics {
    width: i32,
    height: i32,
    drawstop_background: i32,
    console_background: i32,
    key_horiz_background: i32,
    key_vert_background: i32,
    inset_background: i32,
    drawstop_cols: i32,
    drawstop_rows: i32,
    cols_offset: bool,
    outer_col_offset_up: bool,
    pair_cols: bool,
    extra_drawstop_rows: i32,
    extra_drawstop_cols: i32,
    button_cols: i32,
    extra_button_rows: i32,
    extra_pedal_button_row: bool,
    extra_pedal_button_row_offset: bool,
    buttons_above_manuals: bool,
    trim_above_manuals: bool,
    trim_below_manuals: bool,
    trim_above_extra_rows: bool,
    extra_drawstop_rows_above_extra_button_rows: bool,
    drawstop_w: i32,
    drawstop_h: i32,
    button_w: i32,
    button_h: i32,
    enclosure_w: i32,
    enclosure_h: i32,
    pedal_h: i32,
    pedal_key_w: i32,
    manual_h: i32,
    manual_key_w: i32,
}

impl Metrics {
    fn read(sec: &Props) -> Self {
        let cols_offset = prop_flag(sec, "DispDrawstopColsOffset");
        let extra_pedal_button_row = prop_flag(sec, "DispExtraPedalButtonRow");
        Self {
            width: screen_size(sec, "DispScreenSizeHoriz", true).max(1),
            height: screen_size(sec, "DispScreenSizeVert", false).max(1),
            drawstop_background: int(sec, "DispDrawstopBackgroundImageNum", 1),
            console_background: int(sec, "DispConsoleBackgroundImageNum", 1),
            key_horiz_background: int(sec, "DispKeyHorizBackgroundImageNum", 1),
            key_vert_background: int(sec, "DispKeyVertBackgroundImageNum", 1),
            inset_background: int(sec, "DispDrawstopInsetBackgroundImageNum", 1),
            drawstop_cols: int(sec, "DispDrawstopCols", 2).clamp(2, 12),
            drawstop_rows: int(sec, "DispDrawstopRows", 1).clamp(1, 20),
            cols_offset,
            outer_col_offset_up: flag(sec, "DispDrawstopOuterColOffsetUp", cols_offset),
            pair_cols: prop_flag(sec, "DispPairDrawstopCols"),
            extra_drawstop_rows: int(sec, "DispExtraDrawstopRows", 0).clamp(0, 99),
            extra_drawstop_cols: int(sec, "DispExtraDrawstopCols", 0).clamp(0, 40),
            button_cols: int(sec, "DispButtonCols", 1).clamp(1, 32),
            extra_button_rows: int(sec, "DispExtraButtonRows", 0).clamp(0, 99),
            extra_pedal_button_row,
            extra_pedal_button_row_offset: flag(
                sec,
                "DispExtraPedalButtonRowOffset",
                extra_pedal_button_row,
            ),
            buttons_above_manuals: prop_flag(sec, "DispButtonsAboveManuals"),
            trim_above_manuals: prop_flag(sec, "DispTrimAboveManuals"),
            trim_below_manuals: prop_flag(sec, "DispTrimBelowManuals"),
            trim_above_extra_rows: prop_flag(sec, "DispTrimAboveExtraRows"),
            extra_drawstop_rows_above_extra_button_rows: prop_flag(
                sec,
                "DispExtraDrawstopRowsAboveExtraButtonRows",
            ),
            drawstop_w: int(sec, "DispDrawstopWidth", 78).clamp(1, 150),
            drawstop_h: int(sec, "DispDrawstopHeight", 69).clamp(1, 150),
            button_w: int(sec, "DispPistonWidth", 44).clamp(1, 150),
            button_h: int(sec, "DispPistonHeight", 40).clamp(1, 150),
            enclosure_w: int(sec, "DispEnclosureWidth", 52).clamp(1, 150),
            enclosure_h: int(sec, "DispEnclosureHeight", 63).clamp(1, 150),
            pedal_h: int(sec, "DispPedalHeight", 40).clamp(1, 500),
            pedal_key_w: int(sec, "DispPedalKeyWidth", 7).clamp(1, 500),
            manual_h: int(sec, "DispManualHeight", 32).clamp(1, 500),
            manual_key_w: int(sec, "DispManualKeyWidth", 12).clamp(1, 500),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ManualPlace {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    keys_y: i32,
    piston_y: i32,
}

/// Places the elements that have no position of their own, the way
/// GrandOrgue's layout engine does.
struct Layout<'a> {
    m: &'a Metrics,
    /// Per manual slot (0 is the pedal): which keys are sharps.
    manuals: Vec<Option<Vec<bool>>>,
    enclosures: i32,
    places: Vec<ManualPlace>,
    hack_y: i32,
    enclosure_y: i32,
    center_y: i32,
    center_width: i32,
}

impl<'a> Layout<'a> {
    fn new(m: &'a Metrics) -> Self {
        Self {
            m,
            manuals: Vec::new(),
            enclosures: 0,
            places: Vec::new(),
            hack_y: 0,
            enclosure_y: 0,
            center_y: 0,
            center_width: 0,
        }
    }

    fn jamb_widths(&self) -> (i32, i32) {
        let m = self.m;
        let left_cols = m.drawstop_cols >> 1;
        let left = left_cols * m.drawstop_w;
        let right = (m.drawstop_cols - left_cols) * m.drawstop_w;
        let nudge = if m.pair_cols {
            (m.drawstop_cols >> 2) * (m.drawstop_w / 4) - 8
        } else {
            0
        };
        (left + nudge, right + nudge)
    }

    fn center_x(&self) -> i32 {
        (self.m.width - self.center_width) >> 1
    }

    fn jamb_xs(&self) -> (i32, i32) {
        let (left_w, right_w) = self.jamb_widths();
        let center_x = self.center_x();
        let mut left_x = (center_x - left_w) >> 1;
        if self.m.pair_cols {
            left_x += 5;
        }
        let mut right_x = left_x + center_x + self.center_width + (left_w - right_w) / 2;
        if self.m.pair_cols {
            right_x += 5;
        }
        (left_x, right_x)
    }

    fn jamb_left_right_height(&self) -> i32 {
        (self.m.drawstop_rows + 1) * self.m.drawstop_h
    }

    fn jamb_left_right_y(&self) -> i32 {
        let offset = if self.m.cols_offset {
            self.m.drawstop_h / 2
        } else {
            0
        };
        (self.m.height - self.jamb_left_right_height() - offset) / 2
    }

    fn jamb_top_height(&self) -> i32 {
        self.m.extra_drawstop_rows * self.m.drawstop_h
    }

    fn jamb_top_width(&self) -> i32 {
        self.m.extra_drawstop_cols * self.m.drawstop_w
    }

    fn jamb_top_x(&self) -> i32 {
        (self.m.width - self.jamb_top_width()) >> 1
    }

    fn jamb_top_y(&self) -> i32 {
        if self.m.trim_above_extra_rows {
            self.center_y + 8
        } else {
            self.center_y
        }
    }

    fn piston_top_height(&self) -> i32 {
        self.m.extra_button_rows * self.m.button_h
    }

    fn piston_width(&self) -> i32 {
        self.m.button_cols * self.m.button_w
    }

    fn piston_x(&self) -> i32 {
        (self.m.width - self.piston_width()) >> 1
    }

    fn enclosure_position(&self, slot: i32, width: i32, height: i32) -> (i32, i32) {
        let m = self.m;
        let area_x = (m.width - self.enclosures * m.enclosure_w + 6) >> 1;
        (
            area_x + slot * m.enclosure_w + m.enclosure_w / 2 - width / 2,
            self.enclosure_y + m.enclosure_h / 2 - height / 2,
        )
    }

    fn drawstop_position(&self, row: i32, col: i32) -> (i32, i32) {
        let m = self.m;
        if row > 99 {
            let x = self.jamb_top_x() + (col - 1) * m.drawstop_w + 6;
            let mut y = self.jamb_top_y() + (row - 100) * m.drawstop_h + 2;
            if !m.extra_drawstop_rows_above_extra_button_rows {
                y += self.piston_top_height();
            }
            return (x, y);
        }
        let half = (m.drawstop_cols >> 1).max(1);
        let (left_x, right_x) = self.jamb_xs();
        let mut x = if col <= half {
            left_x + (col - 1) * m.drawstop_w + 6
        } else {
            right_x + (col - 1 - half) * m.drawstop_w + 6
        };
        let mut y = self.jamb_left_right_y() + (row - 1) * m.drawstop_h + 32;
        if m.pair_cols {
            x += (((col - 1) % half) >> 1) * (m.drawstop_w / 4);
        }
        let from_outside = if col <= half {
            col
        } else {
            m.drawstop_cols - col + 1
        };
        if m.cols_offset && ((from_outside & 1) == 1) != m.outer_col_offset_up {
            y += m.drawstop_h / 2;
        }
        (x, y)
    }

    fn piston_position(&self, row: i32, col: i32) -> (i32, i32) {
        let m = self.m;
        let mut x = self.piston_x() + (col - 1) * m.button_w + 6;
        let y;
        if row > 99 {
            let mut top = self.jamb_top_y() + (row - 100) * m.button_h + 5;
            if m.extra_drawstop_rows_above_extra_button_rows {
                top += self.jamb_top_height();
            }
            y = top;
        } else {
            let i = if row == 99 { 0 } else { row };
            let mut top = if i >= self.manuals.len() as i32 {
                let rows = i - self.manuals.len() as i32 + 1;
                self.hack_y - rows * (m.manual_h + m.button_h) + m.manual_h + 5
            } else {
                self.places[i.max(0) as usize].piston_y + 5
            };
            if m.extra_pedal_button_row && row == 0 {
                top += m.button_h;
            }
            if m.extra_pedal_button_row_offset && row == 99 {
                x -= m.button_w / 2 + 2;
            }
            y = top;
        }
        (x, y)
    }

    fn update(&mut self) {
        let m = self.m;
        if self.manuals.is_empty() {
            self.manuals.push(None);
        }
        self.places = vec![ManualPlace::default(); self.manuals.len()];
        self.center_y = m.height - m.pedal_h;
        self.center_width = self.jamb_top_width().max(self.piston_width());
        let enclosure_area_w = self.enclosures * m.enclosure_w;
        let enclosure_area_h = m.enclosure_h;
        let count = self.manuals.len();
        for i in 0..count {
            let has_manual = self.manuals[i].is_some();
            if i == 0 && has_manual {
                self.places[0].height = m.pedal_h;
                self.places[0].keys_y = self.center_y;
                self.places[0].y = self.center_y;
                self.center_y -= m.pedal_h;
                if m.extra_pedal_button_row {
                    self.center_y -= m.button_h;
                }
                self.places[0].piston_y = self.center_y;
                self.center_width = self.center_width.max(enclosure_area_w);
                self.center_y -= ROW_GAP + enclosure_area_h;
                self.enclosure_y = self.center_y;
                self.center_y -= ROW_GAP;
            }
            if i == 0 && !has_manual && self.enclosures > 0 {
                self.center_y -= ROW_GAP + enclosure_area_h;
                self.enclosure_y = self.center_y;
                self.center_y -= ROW_GAP;
            }
            let Some(sharps) = self.manuals[i].clone() else {
                continue;
            };
            if i > 0 {
                if !m.buttons_above_manuals {
                    self.center_y -= m.button_h;
                    self.places[i].piston_y = self.center_y;
                }
                self.places[i].height = m.manual_h;
                if m.trim_below_manuals && i == 1 {
                    self.places[i].height += 8;
                    self.center_y -= 8;
                }
                self.center_y -= m.manual_h;
                self.places[i].keys_y = self.center_y;
                if m.trim_above_manuals && i + 1 == count {
                    self.center_y -= 8;
                    self.places[i].height += 8;
                }
                if m.buttons_above_manuals {
                    self.center_y -= m.button_h;
                    self.places[i].piston_y = self.center_y;
                }
                self.places[i].y = self.center_y;
            }
            let mut width = 1;
            if i > 0 {
                width += sharps.iter().filter(|s| !**s).count() as i32 * m.manual_key_w;
            } else {
                for j in 0..sharps.len() {
                    width += m.pedal_key_w;
                    if j > 0 && !sharps[j - 1] && !sharps[j] {
                        width += m.pedal_key_w;
                    }
                }
            }
            self.places[i].x = (m.width - width) >> 1;
            self.places[i].width = width + 16;
            self.center_width = self.center_width.max(self.places[i].width);
        }
        self.hack_y = self.center_y;
        let (left_w, right_w) = self.jamb_widths();
        let free = m.width - self.center_width - 2 * left_w.max(right_w);
        if free > 0 {
            self.center_width += free / 3;
        }
        self.center_y -= self.piston_top_height() + self.jamb_top_height();
        if m.trim_above_extra_rows {
            self.center_y -= 8;
        }
    }
}

/// An element whose position may still depend on the layout (-1 = not set).
enum Draft {
    Image(PanelImage),
    Button {
        button: PanelButton,
        row: i32,
        col: i32,
        key_label_left: bool,
    },
    Enclosure {
        enclosure: PanelEnclosure,
        slot: i32,
    },
    Manual {
        keyboard: PanelKeyboard,
        slot: usize,
        x: i32,
        y: i32,
    },
    Label {
        label: PanelLabel,
        /// Placement relative to the jambs, used when there is no position.
        jamb_x: i32,
        at_top: bool,
    },
}

/// One of the plain colours that stand in for GrandOrgue's wood textures.
fn wood(number: i32) -> [u8; 3] {
    const TONES: [[u8; 3]; 8] = [
        [112, 74, 44],
        [92, 58, 34],
        [134, 92, 56],
        [74, 48, 30],
        [150, 110, 72],
        [60, 42, 30],
        [120, 84, 60],
        [100, 70, 50],
    ];
    TONES[(number.max(1) as usize - 1) % TONES.len()]
}

struct Builder<'a> {
    conf: &'a Ini,
    organ: &'a Organ,
    refs: &'a ConsoleRefs,
    locator: ImageLocator,
    new_format: bool,
}

impl<'a> Builder<'a> {
    /// The named section; a missing one reads as empty, so that every
    /// setting takes its default.
    fn sec(&self, name: &str) -> &'a Props {
        static EMPTY: LazyLock<Props> = LazyLock::new(Props::new);
        section(self.conf, name).unwrap_or(&EMPTY)
    }

    fn image(&mut self, file: Option<String>, mask: Option<String>) -> Option<(ImageRef, (i32, i32))> {
        let file = file?;
        let found = self.locator.image(&file, mask.as_deref());
        if found.is_none() {
            log::warn!("Console image not found or unreadable: {}", file);
        }
        found
    }

    fn manual_refs(&self, number: i32) -> Option<(usize, &'a ManualRefs)> {
        self.refs
            .manuals
            .iter()
            .enumerate()
            .find(|(_, m)| m.number as i32 == number)
    }

    fn fixed(sec: &Props) -> PanelTarget {
        PanelTarget::Fixed(prop_flag(sec, "DefaultToEngaged"))
    }

    fn stop_target(&self, id: &str) -> PanelTarget {
        match self.organ.stops.iter().position(|s| s.id_str == id) {
            Some(index) => PanelTarget::Elements(vec![ConsoleElement::Stop(index)]),
            None => Self::fixed(self.sec(&format!("Stop{}", id))),
        }
    }

    fn coupler_target(&self, id: &str) -> PanelTarget {
        match self.organ.couplers.iter().position(|c| c.id == id) {
            Some(index) => PanelTarget::Elements(vec![ConsoleElement::Coupler(index)]),
            None => Self::fixed(self.sec(&format!("Coupler{}", id))),
        }
    }

    fn tremulant_target(&self, id: &str) -> PanelTarget {
        if self.organ.tremulants.contains_key(id) {
            PanelTarget::Elements(vec![ConsoleElement::Tremulant(id.to_string())])
        } else {
            PanelTarget::Fixed(false)
        }
    }

    fn switch_target(&self, id: &str) -> PanelTarget {
        match self.refs.switch_users.get(id) {
            Some(users) if !users.is_empty() && users.len() <= MAX_SWITCH_USERS => {
                PanelTarget::Elements(users.clone())
            }
            _ => Self::fixed(self.sec(&format!("Switch{}", id))),
        }
    }

    fn combination_target(&self, id: &str) -> PanelTarget {
        match self.organ.combinations.iter().position(|c| c.id == id) {
            Some(index) => PanelTarget::Combination(index),
            None => PanelTarget::Fixed(false),
        }
    }

    fn object_name(&self, section_name: &str, fallback: &str) -> String {
        prop(self.sec(section_name), "Name").unwrap_or_else(|| fallback.to_string())
    }

    /// A drawstop or piston described by `sec`.
    fn button(&mut self, sec: &Props, name: String, piston: bool, target: PanelTarget) -> Draft {
        let piston = flag(sec, "DisplayAsPiston", piston);
        let (row, col) = if piston {
            (int(sec, "DispButtonRow", 1), int(sec, "DispButtonCol", 1))
        } else {
            (int(sec, "DispDrawstopRow", 1), int(sec, "DispDrawstopCol", 1))
        };
        let mask_on = prop(sec, "MaskOn");
        let mask_off = prop(sec, "MaskOff").or_else(|| mask_on.clone());
        let on = self.image(prop(sec, "ImageOn"), mask_on);
        let off = self.image(prop(sec, "ImageOff"), mask_off);
        let builtin = if piston { PISTON_SIZE } else { DRAWSTOP_SIZE };
        let size = on.as_ref().or(off.as_ref()).map(|i| i.1).unwrap_or(builtin);
        let w = int(sec, "Width", size.0).max(1);
        let h = int(sec, "Height", size.1).max(1);
        let rect = PanelRect::new(int(sec, "PositionX", -1), int(sec, "PositionY", -1), w, h);

        let mouse_x = int(sec, "MouseRectLeft", 0).clamp(0, w - 1);
        let mouse_y = int(sec, "MouseRectTop", 0).clamp(0, h - 1);
        let mouse_w = int(sec, "MouseRectWidth", w - mouse_x).clamp(1, w - mouse_x);
        let mouse_h = int(sec, "MouseRectHeight", h - mouse_y).clamp(1, h - mouse_y);
        let hit_radius = int(sec, "MouseRadius", (mouse_w / 2).min(mouse_h / 2)).max(0);

        let text_x = int(sec, "TextRectLeft", 1).clamp(0, w - 1);
        let text_y = int(sec, "TextRectTop", 1).clamp(0, h - 1);
        let text_w = int(sec, "TextRectWidth", w - text_x).clamp(1, w - text_x);
        let text_h = int(sec, "TextRectHeight", h - text_y).clamp(1, h - text_y);
        let label = raw(sec, "DispLabelText").unwrap_or_else(|| name.clone());
        let default_wrap = if label.is_empty() {
            0
        } else {
            text_w - if text_w < 50 { 4 } else { 14 }
        };
        let wrap = int(sec, "TextBreakWidth", default_wrap);
        let text = (wrap > 0 && !label.is_empty()).then(|| PanelText {
            text: label,
            rect: PanelRect::new(text_x, text_y, text_w, text_h),
            color: color(sec, "DispLabelColour", [128, 0, 0]),
            size: font_size(sec, "DispLabelFontSize", 7.0),
            wrap,
        });
        Draft::Button {
            button: PanelButton {
                name,
                rect,
                image_on: on.map(|i| i.0),
                image_off: off.map(|i| i.0),
                piston,
                hit: PanelRect::new(mouse_x, mouse_y, mouse_w, mouse_h),
                hit_radius,
                target,
                text,
            },
            row,
            col,
            key_label_left: flag(sec, "DispKeyLabelOnLeft", true),
        }
    }

    fn enclosure(&mut self, sec: &Props, name: String, index: Option<usize>, slot: i32) -> Draft {
        let count = int(sec, "BitmapCount", 16).clamp(1, 128);
        let mut frames: Vec<(ImageRef, (i32, i32))> = Vec::new();
        for i in 1..=count {
            let file = prop(sec, &format!("Bitmap{:03}", i));
            if file.is_none() {
                frames.clear(); // built-in artwork
                break;
            }
            match self.image(file, prop(sec, &format!("Mask{:03}", i))) {
                Some(frame) => frames.push(frame),
                None => {
                    frames.clear();
                    break;
                }
            }
        }
        let size = frames.first().map(|f| f.1).unwrap_or(ENCLOSURE_SIZE);
        let w = int(sec, "Width", size.0).max(1);
        let h = int(sec, "Height", size.1).max(1);
        let text_x = int(sec, "TextRectLeft", 0).clamp(0, w - 1);
        let text_y = int(sec, "TextRectTop", 0).clamp(0, h - 1);
        let text_w = int(sec, "TextRectWidth", w - text_x).clamp(1, w - text_x);
        let text_h = int(sec, "TextRectHeight", h - text_y).clamp(1, h - text_y);
        let label = raw(sec, "DispLabelText").unwrap_or_else(|| name.clone());
        let wrap = int(sec, "TextBreakWidth", text_w);
        let text = (wrap > 0 && !label.is_empty()).then(|| PanelText {
            text: label,
            rect: PanelRect::new(text_x, text_y, text_w, text_h),
            color: color(sec, "DispLabelColour", [255, 255, 255]),
            size: font_size(sec, "DispLabelFontSize", 7.0),
            wrap,
        });
        let mouse_x = int(sec, "MouseRectLeft", 0).clamp(0, w - 1);
        let mouse_y = int(sec, "MouseRectTop", 13).clamp(0, h - 1);
        let mouse_w = int(sec, "MouseRectWidth", w - mouse_x).clamp(1, w - mouse_x);
        let mouse_h = int(sec, "MouseRectHeight", h - mouse_y - 3).clamp(1, h - mouse_y);
        Draft::Enclosure {
            enclosure: PanelEnclosure {
                name,
                rect: PanelRect::new(int(sec, "PositionX", -1), int(sec, "PositionY", -1), w, h),
                frames: frames.into_iter().map(|f| f.0).collect(),
                hit: PanelRect::new(mouse_x, mouse_y, mouse_w, mouse_h),
                enclosure: index,
                text,
            },
            slot,
        }
    }

    fn label(&mut self, sec: &Props, m: &Metrics) -> Draft {
        let mut x = -1;
        let mut y = -1;
        let mut jamb_x = 0;
        let mut at_top = true;
        if flag(sec, "FreeXPlacement", true) {
            x = int(sec, "DispXpos", 0);
        } else {
            let col = int(sec, "DispDrawstopCol", 1);
            let half = m.drawstop_cols >> 1;
            jamb_x = if prop_flag(sec, "DispSpanDrawstopColToRight") {
                39
            } else {
                0
            };
            jamb_x = if col <= half {
                jamb_x + (col - 1) * 78 + 1
            } else {
                -(jamb_x + (col - 1 - half) * 78 + 1)
            };
        }
        if flag(sec, "FreeYPlacement", true) {
            y = int(sec, "DispYpos", 0);
        } else {
            at_top = prop_flag(sec, "DispAtTopOfDrawstopCol");
        }
        x = int(sec, "PositionX", x);
        y = int(sec, "PositionY", y);

        let image = self.image(prop(sec, "Image"), prop(sec, "Mask"));
        let plate = image.is_none() && int(sec, "DispImageNum", 1) > 0;
        let size = image.as_ref().map(|i| i.1).unwrap_or(LABEL_SIZE);
        let w = match int(sec, "Width", 0) {
            0 => size.0,
            w => w,
        }
        .max(1);
        let h = match int(sec, "Height", 0) {
            0 => size.1,
            h => h,
        }
        .max(1);
        let text_x = int(sec, "TextRectLeft", 1).clamp(0, w - 1);
        let text_y = int(sec, "TextRectTop", 1).clamp(0, h - 1);
        let text_w = int(sec, "TextRectWidth", w - text_x).clamp(1, w - text_x);
        let text_h = int(sec, "TextRectHeight", h - text_y).clamp(1, h - text_y);
        let wrap = int(sec, "TextBreakWidth", text_w);
        let content = raw(sec, "Name").unwrap_or_default();
        let text = (wrap > 0 && !content.is_empty()).then(|| PanelText {
            text: content,
            rect: PanelRect::new(text_x, text_y, text_w, text_h),
            color: color(sec, "DispLabelColour", [0, 0, 0]),
            size: font_size(sec, "DispLabelFontSize", 7.0),
            wrap,
        });
        Draft::Label {
            label: PanelLabel {
                rect: PanelRect::new(x, y, w, h),
                image: image.map(|i| i.0),
                plate,
                text,
            },
            jamb_x,
            at_top,
        }
    }

    fn picture(&mut self, sec: &Props) -> Option<Draft> {
        let (image, size) = self.image(prop(sec, "Image"), prop(sec, "Mask"))?;
        Some(Draft::Image(PanelImage {
            rect: PanelRect::new(
                int(sec, "PositionX", 0),
                int(sec, "PositionY", 0),
                int(sec, "Width", size.0).max(1),
                int(sec, "Height", size.1).max(1),
            ),
            image,
            tile_offset: (int(sec, "TileOffsetX", 0), int(sec, "TileOffsetY", 0)),
        }))
    }

    /// The keyboard of manual `number`, drawn as `sec` says. `slot` is its
    /// place in the layout (0 is the pedal).
    fn manual(&mut self, sec: &Props, number: i32, slot: usize, m: &Metrics) -> Option<(Draft, Vec<bool>)> {
        const KEY_NAMES: [&str; 12] = [
            "C", "Cis", "D", "Dis", "E", "F", "Fis", "G", "Gis", "A", "Ais", "B",
        ];
        let (manual_index, refs) = self.manual_refs(number)?;
        let first_note = int(sec, "DisplayFirstNote", refs.first_midi).clamp(0, 127);
        let count = int(sec, "DisplayKeys", refs.key_count).clamp(1, refs.key_count.max(1)) as usize;
        let is_sharp = |note: i32| matches!(note.rem_euclid(12), 1 | 3 | 6 | 8 | 10);

        let mut notes = Vec::with_capacity(count);
        let mut shapes = Vec::with_capacity(count);
        for i in 0..count {
            let natural = first_note + i as i32;
            notes.push(int(sec, &format!("DisplayKey{:03}", i + 1), natural).clamp(0, 127));
            shapes.push(int(sec, &format!("DisplayKey{:03}Note", i + 1), natural).clamp(0, 127));
        }
        let sharps: Vec<bool> = shapes.iter().map(|&n| is_sharp(n)).collect();

        let mut keys = Vec::with_capacity(count);
        let mut x = 0;
        for i in 0..count {
            let mut base = KEY_NAMES[shapes[i].rem_euclid(12) as usize].to_string();
            if i == 0 {
                base = format!("First{}", base);
            } else if i + 1 == count {
                base = format!("Last{}", base);
            }
            let next_is_sharp = sharps.get(i + 1).copied().unwrap_or(false);
            let key = format!("Key{:03}", i + 1);
            // A setting of the key itself wins over the one of its key type.
            let setting = |what: &str| {
                prop(sec, &format!("{}{}", key, what))
                    .or_else(|| prop(sec, &format!("{}_{}", what, base)))
            };
            let mask_on = setting("MaskOn");
            let mask_off = setting("MaskOff").or_else(|| mask_on.clone());
            let on_file = setting("ImageOn");
            let off_file = setting("ImageOff");
            let on = self.image(on_file, mask_on);
            let off = self.image(off_file, mask_off);

            // Sizes of the built-in keys when there is no image.
            let builtin = match (slot == 0, sharps[i]) {
                (true, true) => (m.pedal_key_w, m.pedal_h * 5 / 8),
                (true, false) => (m.pedal_key_w, m.pedal_h),
                (false, true) => ((m.manual_key_w * 2 / 3).max(3), m.manual_h * 5 / 8),
                (false, false) => (m.manual_key_w, m.manual_h),
            };
            let size = on.as_ref().or(off.as_ref()).map(|i| i.1).unwrap_or(builtin);
            let mut width = size.0;
            let mut offset = 0;
            if sharps[i] && slot != 0 {
                width = 0;
                offset = -size.0 / 2;
            } else if slot == 0 && !next_is_sharp && !sharps[i] {
                width *= 2;
            }
            width = int(sec, &format!("Width_{}", base), width);
            offset = int(sec, &format!("Offset_{}", base), offset);
            let mut y_offset = int(sec, &format!("YOffset_{}", base), 0);
            width = int(sec, &format!("{}Width", key), width);
            offset = int(sec, &format!("{}Offset", key), offset);
            y_offset = int(sec, &format!("{}YOffset", key), y_offset);

            let rect = PanelRect::new(x + offset, y_offset, size.0, size.1);
            let mouse_x = int(sec, &format!("{}MouseRectLeft", key), 0).clamp(0, size.0 - 1);
            let mouse_y = int(sec, &format!("{}MouseRectTop", key), 0).clamp(0, size.1 - 1);
            let mouse_w = int(sec, &format!("{}MouseRectWidth", key), size.0 - mouse_x)
                .clamp(1, size.0 - mouse_x);
            let mouse_h = int(sec, &format!("{}MouseRectHeight", key), size.1 - mouse_y)
                .clamp(1, size.1 - mouse_y);
            keys.push(PanelKey {
                note: notes[i] as u8,
                rect,
                hit: PanelRect::new(rect.x + mouse_x, rect.y + mouse_y, mouse_w, mouse_h),
                sharp: sharps[i],
                image_on: on.map(|i| i.0),
                image_off: off.map(|i| i.0),
            });
            x += width.max(0);
        }
        Some((
            Draft::Manual {
                keyboard: PanelKeyboard {
                    manual: manual_index,
                    keys,
                },
                slot,
                x: int(sec, "PositionX", -1),
                y: int(sec, "PositionY", -1),
            },
            sharps,
        ))
    }

    /// An element named by a setter type ("Set", "GC", "Swell", ...).
    fn setter_element(&mut self, sec: &Props, m: &Metrics, enclosure_slot: &mut i32) -> Draft {
        let kind = prop(sec, "Type").unwrap_or_default();
        if kind.eq_ignore_ascii_case("Swell") {
            let slot = *enclosure_slot;
            *enclosure_slot += 1;
            return self.enclosure(sec, "Crescendo".to_string(), None, slot);
        }
        if kind.to_lowercase().ends_with("label") {
            return self.label(sec, m);
        }
        let (name, target) = match kind.to_uppercase().as_str() {
            "SET" => ("Set".to_string(), PanelTarget::Set),
            "GC" => ("G.C.".to_string(), PanelTarget::Cancel),
            _ => (kind.clone(), PanelTarget::Fixed(false)),
        };
        self.button(sec, name, true, target)
    }

    /// Builds the main panel (`group` empty) or `PanelNNN`.
    fn panel(&mut self, group: &str) -> Option<Panel> {
        let is_main = group.is_empty();
        let (panel_group, prefix) = if is_main {
            if self.new_format {
                ("Panel000".to_string(), "Panel000".to_string())
            } else {
                ("Organ".to_string(), String::new())
            }
        } else {
            (group.to_string(), group.to_string())
        };
        let panel_sec = section(self.conf, &panel_group)?;
        let organ_sec = self.sec("Organ");
        let name = if is_main {
            prop(panel_sec, "Name")
                .filter(|_| self.new_format)
                .or_else(|| prop(organ_sec, "ChurchName"))
                .unwrap_or_else(|| self.organ.name.clone())
        } else {
            prop(panel_sec, "Name").unwrap_or_else(|| group.to_string())
        };
        let metrics = Metrics::read(panel_sec);
        let m = &metrics;

        let mut drafts: Vec<Draft> = Vec::new();
        // Manual slots of the layout; slot 0 is reserved for the pedal.
        let mut manual_slots: Vec<Option<Vec<bool>>> = Vec::new();
        if !prop_flag(panel_sec, "HasPedals") {
            manual_slots.push(None);
        }
        let mut enclosure_slot = 0;

        for i in 1..=int(panel_sec, "NumberOfImages", 0) {
            let sec = self.sec(&format!("{}Image{:03}", prefix, i));
            drafts.extend(self.picture(sec));
        }

        if is_main {
            // Objects that ask to be displayed in their own section.
            let organ = self.organ;
            for (index, enclosure) in organ.enclosures.iter().enumerate() {
                let sec = self.sec(&format!("Enclosure{}", enclosure.id));
                if flag(sec, "Displayed", !self.new_format) {
                    drafts.push(self.enclosure(sec, enclosure.name.clone(), Some(index), enclosure_slot));
                    enclosure_slot += 1;
                }
            }
            if !self.new_format {
                for i in 1..=int(panel_sec, "NumberOfSetterElements", 0) {
                    let sec = self.sec(&format!("SetterElement{:03}", i));
                    drafts.push(self.setter_element(sec, m, &mut enclosure_slot));
                }
            }
            let own_buttons: [(&str, &str, bool); 5] = [
                ("Tremulant", "NumberOfTremulants", false),
                ("DivisionalCoupler", "NumberOfDivisionalCouplers", false),
                ("General", "NumberOfGenerals", true),
                ("ReversiblePiston", "NumberOfReversiblePistons", true),
                ("Switch", "NumberOfSwitches", false),
            ];
            for (kind, count_key, piston) in own_buttons {
                for i in 1..=int(organ_sec, count_key, 0) {
                    let id = format!("{:03}", i);
                    let sec_name = format!("{}{}", kind, id);
                    let sec = self.sec(&sec_name);
                    if !prop_flag(sec, "Displayed") {
                        continue;
                    }
                    let target = match kind {
                        "Tremulant" => self.tremulant_target(&id),
                        "General" => self.combination_target(&format!("G{}", id)),
                        "Switch" => self.switch_target(&id),
                        _ => PanelTarget::Fixed(false),
                    };
                    let name = self.object_name(&sec_name, &sec_name);
                    drafts.push(self.button(sec, name, piston, target));
                }
            }
            let all_refs = self.refs;
            for refs in all_refs.manuals.iter() {
                let manual_group = format!("Manual{:03}", refs.number);
                let sec = self.sec(&manual_group);
                if prop_flag(sec, "Displayed") {
                    let slot = manual_slots.len();
                    if let Some((draft, sharps)) = self.manual(sec, refs.number as i32, slot, m) {
                        manual_slots.push(Some(sharps));
                        drafts.push(draft);
                    }
                }
                let lists: [(&str, &Vec<String>, bool); 3] = [
                    ("Coupler", &refs.couplers, false),
                    ("Stop", &refs.stops, false),
                    ("Divisional", &refs.divisionals, true),
                ];
                for (kind, ids, piston) in lists {
                    for id in ids {
                        let sec_name = format!("{}{}", kind, id);
                        let sec = self.sec(&sec_name);
                        if !prop_flag(sec, "Displayed") {
                            continue;
                        }
                        let target = match kind {
                            "Coupler" => self.coupler_target(id),
                            "Stop" => self.stop_target(id),
                            _ => self.combination_target(&format!("D{}", id)),
                        };
                        let name = self.object_name(&sec_name, &sec_name);
                        drafts.push(self.button(sec, name, piston, target));
                    }
                }
            }
        } else if !self.new_format {
            // Old-style extra panel: lists of references to the objects.
            let number = |value: Option<String>| -> Option<String> {
                let n: u32 = value?.trim().parse().ok()?;
                Some(format!("{:03}", n))
            };
            for i in 1..=int(panel_sec, "NumberOfEnclosures", 0) {
                let Some(id) = number(prop(panel_sec, &format!("Enclosure{:03}", i))) else {
                    continue;
                };
                let sec = self.sec(&format!("{}Enclosure{}", prefix, id));
                let index = self.organ.enclosures.iter().position(|e| e.id == id);
                let name = self.object_name(&format!("Enclosure{}", id), "Enclosure");
                drafts.push(self.enclosure(sec, name, index, enclosure_slot));
                enclosure_slot += 1;
            }
            for i in 1..=int(panel_sec, "NumberOfSetterElements", 0) {
                let sec = self.sec(&format!("{}SetterElement{:03}", prefix, i));
                drafts.push(self.setter_element(sec, m, &mut enclosure_slot));
            }
            let by_number: [(&str, &str, bool); 5] = [
                ("Tremulant", "NumberOfTremulants", false),
                ("DivisionalCoupler", "NumberOfDivisionalCouplers", false),
                ("General", "NumberOfGenerals", true),
                ("ReversiblePiston", "NumberOfReversiblePistons", true),
                ("Switch", "NumberOfSwitches", false),
            ];
            for (kind, count_key, piston) in by_number {
                for i in 1..=int(panel_sec, count_key, 0) {
                    let Some(id) = number(prop(panel_sec, &format!("{}{:03}", kind, i))) else {
                        continue;
                    };
                    let sec = self.sec(&format!("{}{}{}", prefix, kind, id));
                    let own = format!("{}{}", kind, id);
                    let target = match kind {
                        "Tremulant" => self.tremulant_target(&id),
                        "General" => self.combination_target(&format!("G{}", id)),
                        "Switch" => self.switch_target(&id),
                        _ => PanelTarget::Fixed(false),
                    };
                    let name = self.object_name(&own, &own);
                    drafts.push(self.button(sec, name, piston, target));
                }
            }
            let first_manual = manual_slots.len() as i32;
            for i in first_manual..=int(panel_sec, "NumberOfManuals", 0) {
                let Some(manual_nb) = prop(panel_sec, &format!("Manual{:03}", i))
                    .and_then(|v| v.trim().parse::<i32>().ok())
                else {
                    continue;
                };
                let sec = self.sec(&format!("{}Manual{:03}", prefix, manual_nb));
                let slot = manual_slots.len();
                if let Some((draft, sharps)) = self.manual(sec, manual_nb, slot, m) {
                    manual_slots.push(Some(sharps));
                    drafts.push(draft);
                }
            }
            let by_manual: [(&str, &str, bool); 3] = [
                ("Coupler", "NumberOfCouplers", false),
                ("Stop", "NumberOfStops", false),
                ("Divisional", "NumberOfDivisionals", true),
            ];
            for (kind, count_key, piston) in by_manual {
                for j in 1..=int(panel_sec, count_key, 0) {
                    let manual_nb = int(panel_sec, &format!("{}{:03}Manual", kind, j), -1);
                    let position = int(panel_sec, &format!("{}{:03}", kind, j), 0);
                    let sec = self.sec(&format!("{}{}{:03}", prefix, kind, j));
                    if let Some(draft) = self.manual_object(sec, kind, manual_nb, position, piston) {
                        drafts.push(draft);
                    }
                }
            }
        }

        if !self.new_format {
            for i in 1..=int(panel_sec, "NumberOfLabels", 0) {
                let sec = self.sec(&format!("{}Label{:03}", prefix, i));
                drafts.push(self.label(sec, m));
            }
        } else {
            for i in 1..=int(panel_sec, "NumberOfGUIElements", 0) {
                let Some(sec) = section(self.conf, &format!("{}Element{:03}", panel_group, i))
                else {
                    continue;
                };
                let kind = prop(sec, "Type").unwrap_or_default();
                let object = |key: &str| -> Option<String> {
                    let n: u32 = prop(sec, key)?.trim().parse().ok()?;
                    Some(format!("{:03}", n))
                };
                let draft = match kind.as_str() {
                    "Divisional" | "Coupler" | "Stop" => self.manual_object(
                        sec,
                        &kind,
                        int(sec, "Manual", -1),
                        int(sec, &kind, 0),
                        kind == "Divisional",
                    ),
                    "Enclosure" => object("Enclosure").map(|id| {
                        let index = self.organ.enclosures.iter().position(|e| e.id == id);
                        let name = self.object_name(&format!("Enclosure{}", id), "Enclosure");
                        let slot = enclosure_slot;
                        enclosure_slot += 1;
                        self.enclosure(sec, name, index, slot)
                    }),
                    "Tremulant" => object("Tremulant").map(|id| {
                        let name = self.object_name(&format!("Tremulant{}", id), "Tremulant");
                        let target = self.tremulant_target(&id);
                        self.button(sec, name, false, target)
                    }),
                    "General" => object("General").map(|id| {
                        let name = self.object_name(&format!("General{}", id), "General");
                        let target = self.combination_target(&format!("G{}", id));
                        self.button(sec, name, true, target)
                    }),
                    "Switch" => object("Switch").map(|id| {
                        let name = self.object_name(&format!("Switch{}", id), "Switch");
                        let target = self.switch_target(&id);
                        self.button(sec, name, false, target)
                    }),
                    "DivisionalCoupler" | "ReversiblePiston" => object(&kind).map(|id| {
                        let name = self.object_name(&format!("{}{}", kind, id), &kind);
                        self.button(sec, name, kind == "ReversiblePiston", PanelTarget::Fixed(false))
                    }),
                    "Label" => Some(self.label(sec, m)),
                    "Manual" => {
                        let slot = manual_slots.len();
                        match self.manual(sec, int(sec, "Manual", -1), slot, m) {
                            Some((draft, sharps)) => {
                                manual_slots.push(Some(sharps));
                                Some(draft)
                            }
                            None => None,
                        }
                    }
                    _ => Some(self.setter_element(sec, m, &mut enclosure_slot)),
                };
                drafts.extend(draft);
            }
        }

        Some(finish_panel(name, m, drafts, manual_slots, enclosure_slot))
    }

    /// A stop, coupler or divisional given by its position in a manual's list.
    fn manual_object(
        &mut self,
        sec: &Props,
        kind: &str,
        manual_nb: i32,
        position: i32,
        piston: bool,
    ) -> Option<Draft> {
        let (_, refs) = self.manual_refs(manual_nb)?;
        let list = match kind {
            "Coupler" => &refs.couplers,
            "Stop" => &refs.stops,
            _ => &refs.divisionals,
        };
        let id = list.get(usize::try_from(position).ok()?.checked_sub(1)?)?;
        let target = match kind {
            "Coupler" => self.coupler_target(id),
            "Stop" => self.stop_target(id),
            _ => self.combination_target(&format!("D{}", id)),
        };
        let own = format!("{}{}", kind, id);
        let name = self.object_name(&own, &own);
        Some(self.button(sec, name, piston, target))
    }
}

/// Runs the layout and turns the drafts into placed elements.
fn finish_panel(
    name: String,
    m: &Metrics,
    drafts: Vec<Draft>,
    manual_slots: Vec<Option<Vec<bool>>>,
    enclosures: i32,
) -> Panel {
    let mut layout = Layout::new(m);
    layout.manuals = manual_slots;
    layout.enclosures = enclosures;
    layout.update();

    // The built-in background is only needed where the panel does not
    // bring a picture that covers it.
    let covered = drafts.iter().any(|d| match d {
        Draft::Image(i) => {
            i.rect.x <= 0 && i.rect.y <= 0 && i.rect.w >= m.width && i.rect.h >= m.height
        }
        _ => false,
    });
    let mut elements: Vec<PanelElement> = Vec::new();
    let mut fill = |x: i32, y: i32, w: i32, h: i32, tone: i32| {
        if w > 0 && h > 0 {
            elements.push(PanelElement::Fill(PanelFill {
                rect: PanelRect::new(x, y, w, h),
                color: wood(tone),
            }));
        }
    };
    if !covered {
        let center_x = layout.center_x();
        let center_w = layout.center_width;
        fill(0, 0, center_x, m.height, m.drawstop_background);
        fill(
            center_x + center_w,
            0,
            m.width - center_x - center_w,
            m.height,
            m.drawstop_background,
        );
        fill(center_x, 0, center_w, m.height, m.console_background + 2);
        if m.pair_cols {
            let (left_x, right_x) = layout.jamb_xs();
            for i in 0..(m.drawstop_cols >> 2) {
                for jamb_x in [left_x, right_x] {
                    fill(
                        i * (2 * m.drawstop_w + 18) + jamb_x - 5,
                        layout.jamb_left_right_y(),
                        2 * m.drawstop_w + 10,
                        layout.jamb_left_right_height(),
                        m.inset_background + 4,
                    );
                }
            }
        }
        if layout.jamb_top_height() + layout.piston_top_height() > 0 {
            fill(
                center_x,
                layout.jamb_top_y(),
                center_w,
                layout.jamb_top_height() + layout.piston_top_height(),
                m.key_horiz_background + 6,
            );
        }
        for (slot, place) in layout.places.iter().enumerate() {
            if layout.manuals[slot].is_none() {
                continue;
            }
            fill(center_x, place.y, center_w, place.height, m.key_vert_background + 3);
            let rows = if slot == 0 && m.extra_pedal_button_row { 2 } else { 1 };
            fill(
                center_x,
                place.piston_y,
                center_w,
                rows * m.button_h,
                m.key_horiz_background + 6,
            );
        }
    }

    for draft in drafts {
        match draft {
            Draft::Image(image) => elements.push(PanelElement::Image(image)),
            Draft::Button {
                mut button,
                row,
                col,
                key_label_left,
            } => {
                let (mut x, y) = if button.piston {
                    layout.piston_position(row, col)
                } else {
                    layout.drawstop_position(row, col)
                };
                if button.piston && !key_label_left {
                    x -= 13;
                }
                if button.rect.x == -1 {
                    button.rect.x = x;
                }
                if button.rect.y == -1 {
                    button.rect.y = y;
                }
                button.hit = button.hit.moved(button.rect.x, button.rect.y);
                if let Some(text) = &mut button.text {
                    text.rect = text.rect.moved(button.rect.x, button.rect.y);
                }
                elements.push(PanelElement::Button(button));
            }
            Draft::Enclosure { mut enclosure, slot } => {
                let (x, y) = layout.enclosure_position(slot, enclosure.rect.w, enclosure.rect.h);
                if enclosure.rect.x == -1 {
                    enclosure.rect.x = x;
                }
                if enclosure.rect.y == -1 {
                    enclosure.rect.y = y;
                }
                enclosure.hit = enclosure.hit.moved(enclosure.rect.x, enclosure.rect.y);
                if let Some(text) = &mut enclosure.text {
                    text.rect = text.rect.moved(enclosure.rect.x, enclosure.rect.y);
                }
                elements.push(PanelElement::Enclosure(enclosure));
            }
            Draft::Manual {
                mut keyboard,
                slot,
                x,
                y,
            } => {
                let place = layout.places.get(slot).copied().unwrap_or_default();
                let x = if x == -1 { place.x + 1 } else { x };
                let y = if y == -1 { place.keys_y } else { y };
                for key in &mut keyboard.keys {
                    key.rect = key.rect.moved(x, y);
                    key.hit = key.hit.moved(x, y);
                }
                elements.push(PanelElement::Keyboard(keyboard));
            }
            Draft::Label {
                mut label,
                jamb_x,
                at_top,
            } => {
                let (left_x, right_x) = layout.jamb_xs();
                let x = if jamb_x >= 0 {
                    left_x + jamb_x
                } else {
                    right_x - jamb_x
                };
                let mut y = layout.jamb_left_right_y() + 1;
                if !at_top {
                    y += layout.jamb_left_right_height() - 32;
                }
                if label.rect.x == -1 {
                    label.rect.x = x;
                }
                if label.rect.y == -1 {
                    label.rect.y = y;
                }
                if let Some(text) = &mut label.text {
                    text.rect = text.rect.moved(label.rect.x, label.rect.y);
                }
                elements.push(PanelElement::Label(label));
            }
        }
    }
    Panel {
        name,
        width: m.width,
        height: m.height,
        elements,
    }
}

/// Reads all panels of the definition. Returns `None` when there is nothing
/// to show.
pub(crate) fn build_panels(conf: &Ini, organ: &Organ, refs: &ConsoleRefs) -> Option<ConsoleGraphics> {
    let organ_sec = section(conf, "Organ")?;
    let new_format = section(conf, "Panel000")
        .is_some_and(|sec| prop(sec, "NumberOfGUIElements").is_some());
    let mut builder = Builder {
        conf,
        organ,
        refs,
        locator: ImageLocator::new(&organ.base_path),
        new_format,
    };
    let mut panels = Vec::new();
    panels.extend(builder.panel(""));
    for i in 1..=int(organ_sec, "NumberOfPanels", 0) {
        panels.extend(builder.panel(&format!("Panel{:03}", i)));
    }
    // A panel without any element is of no use.
    panels.retain(|p: &Panel| {
        p.elements
            .iter()
            .any(|e| !matches!(e, PanelElement::Fill(_)))
    });
    // Without a single control or keyboard the definition does not really
    // draw a console (a swell pedal is shown by default, which is not enough).
    let draws_console = panels.iter().any(|p| {
        p.elements
            .iter()
            .any(|e| matches!(e, PanelElement::Button(_) | PanelElement::Keyboard(_)))
    });
    if !draws_console {
        return None;
    }
    Some(ConsoleGraphics {
        panels,
        default_panel: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::{Combination, CombinationKind, Coupler, Enclosure, Stop};
    use crate::test_support::TempDir;

    fn png(dir: &TempDir, name: &str, width: u32, height: u32) {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbaImage::new(width, height).save(path).unwrap();
    }

    /// An organ with one manual of five keys, two stops, a coupler, an
    /// enclosure and a general, as the console model would hold it.
    fn organ(dir: &TempDir) -> (Organ, ConsoleRefs) {
        let stop = |id: &str| Stop {
            name: format!("Stop {}", id),
            id_str: id.to_string(),
            ..Default::default()
        };
        let organ = Organ {
            name: "Test".to_string(),
            base_path: dir.path().to_path_buf(),
            stops: vec![stop("001"), stop("002")],
            couplers: vec![Coupler {
                id: "001".to_string(),
                name: "Octave".to_string(),
                ..Default::default()
            }],
            enclosures: vec![Enclosure {
                id: "001".to_string(),
                name: "Swell".to_string(),
                min_level: 0.2,
            }],
            combinations: vec![Combination {
                id: "G001".to_string(),
                name: "Tutti".to_string(),
                kind: CombinationKind::General,
                elements: vec![(ConsoleElement::Stop(0), true)],
            }],
            ..Default::default()
        };
        let refs = ConsoleRefs {
            manuals: vec![ManualRefs {
                number: 1,
                stops: vec!["001".to_string(), "002".to_string()],
                couplers: vec!["001".to_string()],
                divisionals: Vec::new(),
                first_midi: 36,
                key_count: 5,
            }],
            switch_users: HashMap::from([
                ("001".to_string(), vec![ConsoleElement::Stop(1)]),
                (
                    "002".to_string(),
                    (0..8).map(ConsoleElement::Stop).collect::<Vec<_>>(),
                ),
            ]),
        };
        (organ, refs)
    }

    fn button(panel: &Panel, name: &str) -> PanelButton {
        panel
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Button(b) if b.name == name => Some(b.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no button {}", name))
    }

    const OLD_STYLE: &str = r#"
[Organ]
ChurchName=Test Church
DispScreenSizeHoriz=800
DispScreenSizeVert=500
DispDrawstopCols=2
DispDrawstopRows=1
DispButtonCols=1
HasPedals=N
NumberOfManuals=1
NumberOfEnclosures=1
NumberOfSwitches=2
NumberOfGenerals=1
NumberOfPanels=1
NumberOfImages=1
NumberOfLabels=1

[Image001]
Image=img\Back.png
PositionX=10
PositionY=20

[Label001]
Name=Great
DispXpos=300
DispYpos=40
DispLabelColour=Blue

[Manual001]
Name=Great
Displayed=Y
NumberOfStops=2
Stop001=001
Stop002=002
NumberOfCouplers=1
Coupler001=001

[Stop001]
Name=Principal 8
Displayed=Y
DispDrawstopRow=1
DispDrawstopCol=1

[Stop002]
Name=Hidden
Displayed=N

[Coupler001]
Name=Octave
Displayed=Y
DispDrawstopRow=1
DispDrawstopCol=2
DisplayAsPiston=N

[Enclosure001]
Name=Swell
BitmapCount=2
Bitmap001=img\shoe1.png
Bitmap002=IMG\SHOE2.PNG
PositionX=400
PositionY=300
MouseRectTop=2

[Switch001]
Name=Flute switch
Displayed=Y
DispLabelText=
ImageOn=img\on.png
ImageOff=img\off.png
PositionX=50
PositionY=60
MouseRadius=0
MouseRectLeft=4
MouseRectTop=5
MouseRectWidth=20
MouseRectHeight=10

[Switch002]
Name=Blower
Displayed=Y
DefaultToEngaged=Y
PositionX=1
PositionY=2

[General001]
Name=Tutti
Displayed=Y
DispButtonRow=1
DispButtonCol=1

[Panel001]
Name=Jamb
DispScreenSizeHoriz=300
DispScreenSizeVert=200
DispDrawstopCols=2
DispDrawstopRows=1
DispButtonCols=1
HasPedals=N
NumberOfManuals=0
NumberOfEnclosures=0
NumberOfTremulants=0
NumberOfSwitches=1
Switch001=001
NumberOfGenerals=0
NumberOfStops=1
Stop001Manual=001
Stop001=002
NumberOfCouplers=0
NumberOfDivisionals=0
NumberOfImages=0
NumberOfLabels=0

[Panel001Switch001]
ImageOn=img\on.png
ImageOff=img\off.png
PositionX=7
PositionY=8

[Panel001Stop001]
PositionX=100
PositionY=90
"#;

    #[test]
    fn reads_an_old_style_definition() {
        let dir = TempDir::new("go-panels");
        png(&dir, "img/Back.png", 120, 80);
        png(&dir, "img/on.png", 40, 30);
        png(&dir, "img/off.png", 40, 30);
        png(&dir, "img/shoe1.png", 20, 50);
        png(&dir, "img/shoe2.png", 20, 50);
        let (organ, refs) = organ(&dir);
        let conf = ini::inistr!(OLD_STYLE);
        let graphics = build_panels(&conf, &organ, &refs).unwrap();
        assert_eq!(graphics.panels.len(), 2);

        let main = &graphics.panels[0];
        assert_eq!((main.name.as_str(), main.width, main.height), ("Test Church", 800, 500));
        // The picture does not cover the panel, so the built-in background
        // is drawn below it.
        assert!(matches!(main.elements[0], PanelElement::Fill(_)));
        let picture = main
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Image(i) => Some(i),
                _ => None,
            })
            .unwrap();
        assert_eq!(picture.rect, PanelRect::new(10, 20, 120, 80));
        assert!(picture.image.path.ends_with("img/Back.png"));

        // A switch with images sits where the definition puts it.
        let switch = button(main, "Flute switch");
        assert_eq!(switch.rect, PanelRect::new(50, 60, 40, 30));
        assert_eq!(switch.hit, PanelRect::new(54, 65, 20, 10));
        assert_eq!(switch.hit_radius, 0);
        assert_eq!(switch.target, PanelTarget::Elements(vec![ConsoleElement::Stop(1)]));
        assert!(switch.image_on.is_some() && switch.image_off.is_some());
        assert_eq!(switch.text, None); // "DispLabelText=" means no text

        // A switch that drives most of the organ is only shown.
        let blower = button(main, "Blower");
        assert_eq!(blower.target, PanelTarget::Fixed(true));
        assert_eq!((blower.rect.x, blower.rect.y), (1, 2));

        // Elements without a position are placed by the layout: the jambs
        // left and right of the keyboard, pistons below the manual, which
        // stands above the row kept free for the swell pedals.
        let stop = button(main, "Principal 8");
        assert_eq!(stop.rect, PanelRect::new(104, 213, 65, 65));
        assert!(!stop.piston && stop.image_off.is_none());
        assert_eq!(stop.target, PanelTarget::Elements(vec![ConsoleElement::Stop(0)]));
        let text = stop.text.unwrap();
        assert_eq!((text.text.as_str(), text.color, text.wrap), ("Principal 8", [128, 0, 0], 50));
        assert_eq!(text.rect, PanelRect::new(105, 214, 64, 64));
        let coupler = button(main, "Octave");
        assert_eq!((coupler.rect.x, coupler.rect.y), (629, 213));
        assert_eq!(coupler.target, PanelTarget::Elements(vec![ConsoleElement::Coupler(0)]));
        let general = button(main, "Tutti");
        assert!(general.piston);
        assert_eq!(general.rect, PanelRect::new(384, 338, 32, 32));
        assert_eq!(general.target, PanelTarget::Combination(0));
        assert!(!main.elements.iter().any(|e| matches!(e, PanelElement::Button(b) if b.name == "Hidden")));

        let keyboard = main
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Keyboard(k) => Some(k),
                _ => None,
            })
            .unwrap();
        assert_eq!(keyboard.manual, 0);
        let keys: Vec<(u8, bool, PanelRect)> =
            keyboard.keys.iter().map(|k| (k.note, k.sharp, k.rect)).collect();
        assert_eq!(
            keys,
            vec![
                (36, false, PanelRect::new(382, 301, 12, 32)),
                (37, true, PanelRect::new(390, 301, 8, 20)),
                (38, false, PanelRect::new(394, 301, 12, 32)),
                (39, true, PanelRect::new(402, 301, 8, 20)),
                (40, false, PanelRect::new(406, 301, 12, 32)),
            ]
        );

        let enclosure = main
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Enclosure(e) => Some(e),
                _ => None,
            })
            .unwrap();
        assert_eq!(enclosure.rect, PanelRect::new(400, 300, 20, 50));
        assert_eq!(enclosure.hit, PanelRect::new(400, 302, 20, 45));
        assert_eq!(enclosure.frames.len(), 2);
        assert!(enclosure.frames[1].path.ends_with("img/shoe2.png"));
        assert_eq!(enclosure.enclosure, Some(0));

        let label = main
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Label(l) => Some(l),
                _ => None,
            })
            .unwrap();
        assert_eq!(label.rect, PanelRect::new(300, 40, 80, 25));
        assert!(label.plate);
        let text = label.text.as_ref().unwrap();
        assert_eq!((text.text.as_str(), text.color), ("Great", [0, 0, 255]));

        // The extra panel refers to the same objects, with its own looks.
        let jamb = &graphics.panels[1];
        assert_eq!((jamb.name.as_str(), jamb.width, jamb.height), ("Jamb", 300, 200));
        let switch = button(jamb, "Flute switch");
        assert_eq!(switch.rect, PanelRect::new(7, 8, 40, 30));
        assert_eq!(switch.target, PanelTarget::Elements(vec![ConsoleElement::Stop(1)]));
        let stop = button(jamb, "Hidden");
        assert_eq!(stop.rect, PanelRect::new(100, 90, 65, 65));
        assert_eq!(stop.target, PanelTarget::Elements(vec![ConsoleElement::Stop(1)]));
    }

    const NEW_STYLE: &str = r#"
[Organ]
ChurchName=Test Church
HasPedals=N
NumberOfManuals=1
NumberOfEnclosures=1
NumberOfGenerals=1
NumberOfPanels=1

[Manual001]
Name=Great

[Stop001]
Name=Principal 8

[Enclosure001]
Name=Swell

[General001]
Name=Tutti

[Panel000]
Name=Main
DispScreenSizeHoriz=640
DispScreenSizeVert=480
DispDrawstopCols=2
DispDrawstopRows=1
DispButtonCols=1
HasPedals=N
NumberOfGUIElements=6

[Panel000Element001]
Type=Manual
Manual=001
PositionX=100
PositionY=400
DisplayKeys=2
ImageOn_FirstC=img\key_down.png
ImageOff_FirstC=img\key.png
ImageOn_LastCis=img\key_down.png
ImageOff_LastCis=img\key.png
Offset_LastCis=-3
Key002MouseRectHeight=15

[Panel000Element002]
Type=Stop
Manual=001
Stop=002
ImageOn=img\on.png
ImageOff=img\off.png
PositionX=30
PositionY=40
DispLabelText=Flute
TextBreakWidth=30
DispLabelFontSize=12
DispLabelColour=#102030

[Panel000Element003]
Type=Enclosure
Enclosure=001
PositionX=300
PositionY=200

[Panel000Element004]
Type=General
General=001
PositionX=5
PositionY=6

[Panel000Element005]
Type=Set
PositionX=50
PositionY=6

[Panel000Element006]
Type=GC
PositionX=90
PositionY=6

[Panel001]
Name=Empty
DispScreenSizeHoriz=640
DispScreenSizeVert=480
DispDrawstopCols=2
DispDrawstopRows=1
DispButtonCols=1
HasPedals=N
NumberOfGUIElements=0
"#;

    #[test]
    fn reads_a_new_style_definition() {
        let dir = TempDir::new("go-panels");
        png(&dir, "img/on.png", 40, 30);
        png(&dir, "img/off.png", 40, 30);
        png(&dir, "img/key.png", 10, 60);
        png(&dir, "img/key_down.png", 10, 60);
        let (organ, refs) = organ(&dir);
        // As the loader does, since "#" starts a comment in an INI file.
        let sanitized = NEW_STYLE.replace('#', "__HASH__");
        let conf = ini::inistr!(&sanitized);
        let graphics = build_panels(&conf, &organ, &refs).unwrap();
        // The panel without elements is left out.
        assert_eq!(graphics.panels.len(), 1);
        let main = &graphics.panels[0];
        assert_eq!((main.name.as_str(), main.width, main.height), ("Main", 640, 480));

        let keyboard = main
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Keyboard(k) => Some(k),
                _ => None,
            })
            .unwrap();
        assert_eq!(keyboard.keys.len(), 2);
        // The natural advances by its width; the sharp is shifted as asked.
        assert_eq!(keyboard.keys[0].rect, PanelRect::new(100, 400, 10, 60));
        assert_eq!(keyboard.keys[1].rect, PanelRect::new(107, 400, 10, 60));
        assert_eq!(keyboard.keys[1].hit, PanelRect::new(107, 400, 10, 15));
        assert!(keyboard.keys[1].sharp && keyboard.keys[0].image_on.is_some());

        let stop = button(main, "Stop002");
        assert_eq!(stop.rect, PanelRect::new(30, 40, 40, 30));
        assert_eq!(stop.target, PanelTarget::Elements(vec![ConsoleElement::Stop(1)]));
        let text = stop.text.unwrap();
        assert_eq!((text.text.as_str(), text.color, text.wrap), ("Flute", [16, 32, 48], 30));
        assert_eq!(text.size, 16.0);

        let enclosure = main
            .elements
            .iter()
            .find_map(|e| match e {
                PanelElement::Enclosure(e) => Some(e),
                _ => None,
            })
            .unwrap();
        // Without bitmaps the generic pedal is drawn in the built-in size.
        assert!(enclosure.frames.is_empty());
        assert_eq!(enclosure.rect, PanelRect::new(300, 200, 46, 61));
        assert_eq!(enclosure.enclosure, Some(0));

        assert_eq!(button(main, "Tutti").target, PanelTarget::Combination(0));
        assert_eq!(button(main, "Set").target, PanelTarget::Set);
        assert_eq!(button(main, "G.C.").target, PanelTarget::Cancel);
    }

    #[test]
    fn a_definition_without_anything_to_show_has_no_graphics() {
        let dir = TempDir::new("go-panels");
        let (organ, refs) = organ(&dir);
        let conf = ini::inistr!("[Organ]\nHasPedals=N\nNumberOfManuals=1\n[Manual001]\nName=Great\n");
        assert_eq!(build_panels(&conf, &organ, &refs), None);
    }
}
