//! Pieces and concerts: what comes when, and how changes are saved.

use crate::shared::api;
use crate::shared::api::{Concert, Concerts, Piece, PieceSection, Place, ProgramEntry};
use crate::shared::connection::{Resource, epoch, refresh};
use crate::shared::store::{attempt, store};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::RangeInclusive;

const MAX_NUMBER: u16 = 999;
/// More than this was a typing mistake.
const MAX_ADDED: usize = 200;

/// A section in the program of a concert.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub place: Place,
    pub piece: Piece,
    pub section: PieceSection,
}

/// Where the running concert is.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// None if it was just removed.
    pub current: Option<Step>,
    pub previous: Option<Step>,
    pub next: Option<Step>,
}

pub fn format_number(number: u16) -> String {
    format!("{number:03}")
}

/// The sections of a piece in one line.
pub fn describe_sections(piece: &Piece) -> String {
    let describe = |section: &PieceSection| {
        let text = format!("{} {}", section.name, format_number(section.number));
        text.trim().to_string()
    };
    let sections: Vec<_> = piece.sections.iter().map(describe).collect();
    match sections.is_empty() {
        true => "—".to_string(),
        false => sections.join(" · "),
    }
}

impl Concerts {
    pub fn find_concert(&self, id: u32) -> Option<&Concert> {
        self.concerts.iter().find(|concert| concert.id == id)
    }

    pub fn find_piece(&self, id: u32) -> Option<&Piece> {
        self.pieces.iter().find(|piece| piece.id == id)
    }

    /// All sections of a concert in the order in which they are played.
    pub fn list_steps(&self, concert: u32) -> Vec<Step> {
        let program = self.find_concert(concert).map(|concert| &concert.program);
        let mut steps = Vec::new();
        for entry in program.into_iter().flatten() {
            let Some(piece) = self.find_piece(entry.piece) else {
                continue;
            };
            steps.extend(piece.sections.iter().map(|section| Step {
                place: Place {
                    concert,
                    entry: entry.id,
                    section: section.id,
                },
                piece: piece.clone(),
                section: section.clone(),
            }));
        }
        steps
    }

    pub fn find_progress(&self) -> Option<Progress> {
        let place = self.place?;
        let steps = self.list_steps(place.concert);
        let index = steps.iter().position(|step| step.place == place);
        let at = |index: Option<usize>| steps.get(index?).cloned();
        let next = at(Some(index.map_or(0, |index| index + 1)));
        if self.is_after {
            return Some(Progress {
                current: None,
                previous: at(index),
                next,
            });
        }
        let index = index?;
        Some(Progress {
            current: at(Some(index)),
            previous: at(index.checked_sub(1)),
            next,
        })
    }
}

fn parse_range(part: &str) -> Option<RangeInclusive<u16>> {
    let parse = |text: &str| {
        let is_number = (1..=3).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
        is_number.then(|| text.parse::<u16>().ok()).flatten()
    };
    let (first, last) = part.split_once('-').unwrap_or((part, part));
    let (first, last) = (parse(first)?, parse(last)?);
    (first <= last && last <= MAX_NUMBER).then_some(first..=last)
}

/// "100-102, 100" are four numbers. None if something else was typed.
pub fn parse_numbers(text: &str) -> Option<Vec<u16>> {
    let text = text.replace(['–', '—'], "-");
    // Spaces around a dash don't separate
    let parts: Vec<_> = text.split('-').map(str::trim).collect();
    let text = parts.join("-");
    let parts = text.split(|c: char| c.is_whitespace() || c == ',' || c == ';');
    let mut numbers = Vec::new();
    for part in parts.filter(|part| !part.is_empty()) {
        numbers.extend(parse_range(part)?);
    }
    (1..=MAX_ADDED).contains(&numbers.len()).then_some(numbers)
}

/// A, B … Z, AA, AB …
fn letters(index: usize) -> String {
    let last = char::from(b'A' + (index % 26) as u8);
    match index / 26 {
        0 => last.to_string(),
        more => letters(more - 1) + &last.to_string(),
    }
}

/// New sections are named A, B, C. One that returns gets the same name again.
pub fn name_sections(mut named: Vec<(String, u16)>, numbers: &[u16]) -> Vec<(String, u16)> {
    let count = named.len();
    for &number in numbers {
        let same = named.iter().find(|(_, other)| *other == number);
        let name = same.map(|(name, _)| name.clone()).unwrap_or_else(|| {
            let is_free = |name: &String| named.iter().all(|(other, _)| other != name);
            (0..).map(letters).find(is_free).unwrap_or_default()
        });
        named.push((name, number));
    }
    named.split_off(count)
}

thread_local! {
    /// Changed concerts by the epoch and their ID, as another organ can have the same one. While
    /// one is being saved, its next change waits here.
    static UNSAVED: RefCell<HashMap<(u32, u32), Option<Concert>>> = RefCell::new(HashMap::new());
}

/// While concerts are being saved, an answer is out of date.
pub fn is_saving() -> bool {
    UNSAVED.with_borrow(|unsaved| unsaved.keys().any(|(asked_in, _)| *asked_in == epoch()))
}

/// Shows the changed concert at once and saves it, one change after the other.
fn save_concert(concert: Concert) {
    let id = concert.id;
    store().concerts.update(|all| {
        let concerts = all.iter_mut().flat_map(|all| &mut all.concerts);
        concerts
            .filter(|other| other.id == id)
            .for_each(|other| *other = concert.clone());
    });
    let key = (epoch(), id);
    let is_running = UNSAVED.with_borrow_mut(|all| all.insert(key, Some(concert)).is_some());
    if is_running {
        return;
    }
    spawn_local(async move {
        let take = || UNSAVED.with_borrow_mut(|all| all.get_mut(&key).and_then(Option::take));
        while epoch() == key.0
            && let Some(Concert { name, program, .. }) = take()
        {
            let body = json!({ "name": name, "program": program });
            attempt(
                api::put(format!("/concerts/{id}"), body),
                "err_save_fmt",
                None,
            )
            .await;
        }
        UNSAVED.with_borrow_mut(|all| all.remove(&key));
        refresh(Resource::Concerts);
    });
}

/// Changes a concert as it is now, which may differ from when its dialog was opened.
pub fn change_concert(id: u32, change: impl FnOnce(&mut Concert)) {
    let found = store()
        .concerts
        .with_untracked(|all| all.as_ref()?.find_concert(id).cloned());
    if let Some(mut concert) = found {
        change(&mut concert);
        save_concert(concert);
    }
}

pub fn add_to_program(concert: u32, piece: u32) {
    change_concert(concert, |concert| {
        concert.program.push(ProgramEntry { id: 0, piece })
    });
}

/// Sends anything else and shows what came of it.
pub fn change_concerts(
    request: impl Future<Output = Result<(), String>> + 'static,
    error_key: &'static str,
) {
    spawn_local(async move {
        attempt(request, error_key, None).await;
        refresh(Resource::Concerts);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(id: u32, name: &str, number: u16) -> PieceSection {
        PieceSection {
            id,
            name: name.to_string(),
            number,
        }
    }

    fn concerts() -> Concerts {
        let piece = |id, name: &str, sections| Piece {
            id,
            name: name.to_string(),
            sections,
        };
        let bach = vec![section(11, "A", 100), section(12, "B", 101)];
        let pieces = [1, 3, 2, 1].into_iter().zip(20..);
        Concerts {
            pieces: vec![
                piece(1, "Bach", bach),
                piece(2, "Franck", vec![section(13, "A", 150)]),
                piece(3, "Speech", Vec::new()),
            ],
            concerts: vec![Concert {
                id: 7,
                name: "Easter".to_string(),
                program: pieces
                    .map(|(piece, id)| ProgramEntry { id, piece })
                    .collect(),
            }],
            place: Some(Place {
                concert: 7,
                entry: 20,
                section: 12,
            }),
            is_after: false,
        }
    }

    fn number(step: &Option<Step>) -> Option<u16> {
        step.as_ref().map(|step| step.section.number)
    }

    #[test]
    fn a_program_goes_from_piece_to_piece() {
        let steps = concerts().list_steps(7);
        let numbers: Vec<_> = steps.iter().map(|step| step.section.number).collect();
        assert_eq!(numbers, [100, 101, 150, 100, 101]);
        assert!(concerts().list_steps(8).is_empty());
    }

    #[test]
    fn knows_the_sections_around_the_current_one() {
        let mut all = concerts();
        let found = all.find_progress().unwrap();
        assert_eq!(number(&found.current), Some(101));
        assert_eq!(number(&found.previous), Some(100));
        assert_eq!(found.next.unwrap().piece.name, "Franck");

        // Between two sections, and before the first one
        all.is_after = true;
        let found = all.find_progress().unwrap();
        assert_eq!(number(&found.current), None);
        assert_eq!(number(&found.previous), Some(101));
        assert_eq!(number(&found.next), Some(150));
        all.place.as_mut().unwrap().section = 0;
        let found = all.find_progress().unwrap();
        assert!(found.current.is_none() && found.previous.is_none());
        assert_eq!(number(&found.next), Some(100));

        all.place.as_mut().unwrap().section = 12;
        all.is_after = false;
        all.place.as_mut().unwrap().entry = 23;
        assert!(all.find_progress().unwrap().next.is_none());
        all.place = None;
        assert!(all.find_progress().is_none());
    }

    #[test]
    fn reads_numbers_lists_and_ranges() {
        assert_eq!(parse_numbers("123"), Some(vec![123]));
        let several = Some(vec![100, 101, 102, 100]);
        assert_eq!(parse_numbers("100 – 102, 100"), several);
        assert_eq!(parse_numbers("7 8"), Some(vec![7, 8]));
        for wrong in [
            "", "abc", "107-100", "1000", "1-2-3", "-5", "5-", "+5", "0-999",
        ] {
            assert_eq!(parse_numbers(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn sections_are_named_by_letters() {
        let names = |named: &[(&str, u16)], numbers: &[u16]| {
            let named = named.iter().map(|(name, n)| (name.to_string(), *n));
            let added = name_sections(named.collect(), numbers);
            added.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
        };
        assert_eq!(names(&[], &[100, 101, 100, 102]), ["A", "B", "A", "C"]);
        assert_eq!(names(&[("bar 88", 5)], &[5, 6]), ["bar 88", "A"]);
        let many: Vec<u16> = (0..28).collect();
        assert_eq!(names(&[], &many)[25..], ["Z", "AA", "AB"]);
    }
}
