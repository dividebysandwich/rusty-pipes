//! The keys of a drawn keyboard.

const SHARPS: [u8; 5] = [1, 3, 6, 8, 10];
const KEYS: u8 = 128;

/// The same as in the desktop window (`src/gui_keyboard.rs`).
const COLORS: [&str; 10] = [
    "#ff0000", "#ffa500", "#ffff00", "#00ff00", "#00ffff", "#0000ff", "#800080", "#ff00ff",
    "#ffc0cb", "#8b4513",
];

/// For what belongs to all manuals.
pub const SHARED_COLOR: &str = "var(--shared)";

pub fn color_of(manual: usize) -> &'static str {
    COLORS.get(manual).copied().unwrap_or("#808898")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnKey {
    pub note: u8,
    pub is_sharp: bool,
    /// Counted in naturals from the left.
    pub position: f64,
}

/// The keys and how many naturals wide they are together.
pub fn list_keys(first_note: u8, key_count: u8) -> (Vec<DrawnKey>, f64) {
    let mut naturals = 0.0;
    let keys: Vec<DrawnKey> = (first_note..first_note.saturating_add(key_count).min(KEYS))
        .map(|note| {
            let is_sharp = SHARPS.contains(&(note % 12));
            let position = naturals;
            naturals += if is_sharp { 0.0 } else { 1.0 };
            DrawnKey {
                note,
                is_sharp,
                position,
            }
        })
        .collect();
    // A sharp lies over the edge of its natural, which may be missing at the right end.
    let overhang = if keys.last().is_some_and(|key| key.is_sharp) {
        0.5
    } else {
        0.0
    };
    (keys, naturals + overhang)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharps_lie_between_their_naturals() {
        let (keys, width) = list_keys(36, 61);
        assert_eq!((keys.len(), width), (61, 36.0));
        let position = |note: u8| keys.iter().find(|key| key.note == note).unwrap().position;
        assert_eq!(
            [36, 37, 38, 40, 41].map(position),
            [0.0, 1.0, 1.0, 2.0, 3.0]
        );
    }

    #[test]
    fn a_keyboard_can_end_with_a_sharp_or_beyond_midi() {
        assert_eq!(list_keys(36, 2).1, 1.5);
        assert_eq!(list_keys(120, 61).0.len(), 8);
        assert_eq!(list_keys(36, 0), (Vec::new(), 0.0));
    }
}
