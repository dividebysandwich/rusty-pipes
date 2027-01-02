//! How the stops of a manual stand together on the console.

use std::collections::{BTreeMap, HashMap};

use crate::console_graphics::{Panel, PanelElement, PanelTarget};
use crate::organ::{ConsoleElement, Organ};

/// Where the console shows the knob of a stop. The unit is about a pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Knob {
    pub page: u32,
    pub x: i32,
    pub y: i32,
}

/// Knobs of one column may be off by this much. Less than the size of a knob.
const TOLERANCE: i32 = 24;

/// Sorts the positions and returns the middle of each cluster.
fn find_lines(positions: impl Iterator<Item = i32>) -> Vec<i32> {
    let mut sorted: Vec<i32> = positions.collect();
    sorted.sort_unstable();
    sorted
        .chunk_by(|a, b| b - a <= TOLERANCE)
        .map(|line| (line[0] + line[line.len() - 1]) / 2)
        .collect()
}

/// The place between the two sides of a console, where the player sits.
fn find_middle(lines: &[i32]) -> Option<i32> {
    let mut gaps: Vec<(i32, i32)> = lines
        .windows(2)
        .map(|pair| (pair[1] - pair[0], (pair[0] + pair[1]) / 2))
        .collect();
    gaps.sort_unstable();
    let (widest, middle) = *gaps.last()?;
    (gaps.len() > 1 && widest > 2 * gaps[(gaps.len() - 1) / 2].0).then_some(middle)
}

/// Numbers the columns in which the console shows the stops of each keyboard. They count from the
/// player outwards if both sides of the console are on one page, and otherwise from the left.
/// Keyboards whose knobs aren't in columns, for example in a curved row, get none.
pub fn find_columns(knobs: &[Option<Knob>], keyboards: &[usize]) -> Vec<Option<u16>> {
    let mut groups: BTreeMap<(usize, u32), Vec<(usize, Knob)>> = BTreeMap::new();
    let mut across: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
    for (index, knob) in knobs.iter().enumerate() {
        if let Some(knob) = *knob {
            let group = groups.entry((keyboards[index], knob.page)).or_default();
            group.push((index, knob));
            across.entry(knob.page).or_default().push(knob.x);
        }
    }
    let middles: BTreeMap<u32, Option<i32>> = across
        .into_iter()
        .map(|(page, positions)| (page, find_middle(&find_lines(positions.into_iter()))))
        .collect();

    let mut columns = vec![None; knobs.len()];
    let mut used: HashMap<usize, u16> = HashMap::new();
    for ((keyboard, page), group) in groups {
        let mut lines = find_lines(group.iter().map(|(_, knob)| knob.x));
        let rows = find_lines(group.iter().map(|(_, knob)| knob.y));
        // Such as stop tabs above the manuals
        let is_in_rows = rows.len() < lines.len();
        if is_in_rows {
            lines = rows;
            lines.reverse();
        } else if let Some(middle) = middles[&page] {
            lines.sort_by_key(|line| (line - middle).abs());
        }
        if lines.len() > 1 && lines.len() * 2 > group.len() {
            continue;
        }
        let offset = used.entry(keyboard).or_default();
        for (index, knob) in group {
            let position = if is_in_rows { knob.y } else { knob.x };
            columns[index] = (0..lines.len())
                .min_by_key(|&i| (lines[i] - position).abs())
                .map(|i| *offset + i as u16);
        }
        *offset += lines.len() as u16;
    }
    columns
}

/// Where a panel draws the stop, or the switch that the player uses for it.
fn find_place(panel: &Panel, stop: usize, switch: Option<usize>) -> Option<(i32, i32)> {
    let is_wanted = |element: &ConsoleElement| match element {
        ConsoleElement::Stop(index) => *index == stop,
        ConsoleElement::Switch(index) => Some(*index) == switch,
        _ => false,
    };
    panel.elements.iter().find_map(|element| match element {
        PanelElement::Button(button) => match &button.target {
            PanelTarget::Elements(elements) if elements.iter().any(is_wanted) => {
                let rect = button.rect;
                Some((rect.x + rect.w / 2, rect.y + rect.h / 2))
            }
            _ => None,
        },
        _ => None,
    })
}

/// The column of each stop among those of its manual. None for all if the organ definition
/// doesn't draw a console.
pub fn list_stop_columns(organ: &Organ) -> Vec<Option<u16>> {
    let Some(graphics) = &organ.console_graphics else {
        return vec![None; organ.stops.len()];
    };
    let mut panels: Vec<&Panel> = graphics.panels.iter().collect();
    if graphics.default_panel < panels.len() {
        panels[..=graphics.default_panel].rotate_right(1);
    }
    let mut manuals = vec![usize::MAX; organ.stops.len()];
    for (index, manual) in organ.manuals.iter().enumerate().rev() {
        let divisions = manual.division_indices.iter();
        for division in divisions.filter_map(|&d| organ.divisions.get(d)) {
            division
                .stop_indices
                .iter()
                .for_each(|&s| manuals[s] = index);
        }
    }
    let to_knob = |(index, stop): (usize, &crate::organ::Stop)| {
        let mut pages = (0..).zip(&panels).filter(|_| !stop.is_key_noise);
        pages.find_map(|(page, panel)| {
            let (x, y) = find_place(panel, index, stop.knob)?;
            Some(Knob { page, x, y })
        })
    };
    let knobs: Vec<_> = organ.stops.iter().enumerate().map(to_knob).collect();
    find_columns(&knobs, &manuals)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knob(x: i32, y: i32) -> Option<Knob> {
        Some(Knob { page: 1, x, y })
    }

    #[test]
    fn numbers_columns_from_the_player_outwards() {
        // Two columns on the left and two on the right, not quite straight and staggered
        let knobs = [
            knob(100, 10),
            knob(104, 110),
            knob(200, 60),
            knob(198, 160),
            None,
            knob(900, 10),
            knob(900, 110),
            knob(1000, 60),
            knob(1000, 160),
        ];
        let keyboards = [1, 1, 1, 1, 1, 2, 2, 2, 2];
        let (a, b) = (Some(0), Some(1));
        assert_eq!(
            find_columns(&knobs, &keyboards),
            [b, b, a, a, None, a, a, b, b]
        );
    }

    #[test]
    fn wide_consoles_still_have_columns() {
        // Four keyboards side by side, each with two columns of five knobs next to each other
        let (mut knobs, mut keyboards) = (Vec::new(), Vec::new());
        for (i, keyboard) in [1, 2, 3, 4].into_iter().enumerate() {
            for n in 0..10 {
                knobs.push(knob((i as i32 * 2 + n / 5) * 100, n % 5 * 100));
                keyboards.push(keyboard);
            }
        }
        let columns = find_columns(&knobs, &keyboards);
        for keyboard in columns.chunks(10) {
            assert_eq!(keyboard[..5], [Some(0); 5]);
            assert_eq!(keyboard[5..], [Some(1); 5]);
        }
    }

    #[test]
    fn reads_rows_above_the_manuals() {
        let knobs = [
            knob(0, 0),
            knob(100, 3),
            knob(200, 0),
            knob(50, 120),
            knob(150, 120),
            knob(250, 120),
        ];
        let (near, far) = (Some(0), Some(1));
        assert_eq!(
            find_columns(&knobs, &[1; 6]),
            [far, far, far, near, near, near]
        );
    }

    #[test]
    fn gives_every_page_its_own_columns() {
        let on = |page| Some(Knob { page, x: 0, y: 0 });
        assert_eq!(find_columns(&[on(1), on(2)], &[1, 1]), [Some(0), Some(1)]);
    }

    #[test]
    fn ignores_knobs_that_are_not_in_columns() {
        let knobs = [
            knob(0, 0),
            knob(100, 50),
            knob(200, 100),
            knob(900, 0),
            knob(900, 100),
        ];
        assert_eq!(
            find_columns(&knobs, &[1, 1, 1, 2, 2]),
            [None, None, None, Some(0), Some(0)]
        );
    }
}
