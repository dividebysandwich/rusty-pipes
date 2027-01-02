use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::combinations::get_settings_path;

/// A part of a piece that needs its own registration.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Section {
    /// 0 for a new one
    pub id: u32,
    pub name: String,
    /// Of the combination, which can still be empty
    pub number: u16,
}

/// Several concerts can have the same piece.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Piece {
    pub id: u32,
    pub name: String,
    pub sections: Vec<Section>,
}

/// Links a concert to a piece. An encore can be in the same program twice.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ProgramEntry {
    /// 0 for a new one
    pub id: u32,
    /// ID of the piece
    pub piece: u32,
}

#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Concert {
    pub id: u32,
    pub name: String,
    pub program: Vec<ProgramEntry>,
}

/// A section of a concert. It stays the same if others are moved.
#[derive(Serialize, Deserialize, ToSchema, Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    /// ID of the concert
    pub concert: u32,
    /// ID of the entry in its program
    pub entry: u32,
    /// ID of the section
    pub section: u32,
}

/// The programs for one organ. Its combinations have the registrations.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Concerts {
    pub pieces: Vec<Piece>,
    pub concerts: Vec<Concert>,
    /// Where the running concert is. "Next" follows its program.
    pub place: Option<Place>,
    /// The section that was played is gone. It came after the one at the place, or first if the
    /// place has no section.
    pub is_after: bool,
    /// IDs are never used again. Another device may still show what was removed.
    last_id: u32,
}

impl Concerts {
    pub fn get_file_path(organ_id: &str) -> PathBuf {
        get_settings_path(&format!("{}.concerts.json", organ_id))
    }

    fn create_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    /// Keeps the IDs that were there before, each only once.
    fn complete_ids<'a>(&mut self, ids: impl Iterator<Item = &'a mut u32>, mut known: Vec<u32>) {
        for id in ids {
            match known.iter().position(|other| other == id) {
                Some(index) => drop(known.swap_remove(index)),
                None => *id = self.create_id(),
            }
        }
    }

    fn find_piece(&self, id: u32) -> Option<&Piece> {
        self.pieces.iter().find(|piece| piece.id == id)
    }

    /// All sections of a concert in the order in which they are played.
    fn list_places(&self, concert_id: u32) -> Vec<Place> {
        let concert = self.concerts.iter().find(|c| c.id == concert_id);
        let program = concert.map_or(&[][..], |concert| &concert.program);
        let to_places = |entry: &ProgramEntry| {
            let sections = self.find_piece(entry.piece).map(|piece| &piece.sections);
            let to_place = |section: &Section| Place {
                concert: concert_id,
                entry: entry.id,
                section: section.id,
            };
            sections
                .into_iter()
                .flatten()
                .map(to_place)
                .collect::<Vec<_>>()
        };
        program.iter().flat_map(to_places).collect()
    }

    pub fn find_first(&self, concert_id: u32) -> Option<Place> {
        self.list_places(concert_id).first().copied()
    }

    pub fn find_section(&self, place: Place) -> Option<&Section> {
        let concert = self.concerts.iter().find(|c| c.id == place.concert)?;
        let entry = concert
            .program
            .iter()
            .find(|entry| entry.id == place.entry)?;
        let sections = &self.find_piece(entry.piece)?.sections;
        sections.iter().find(|section| section.id == place.section)
    }

    /// The section that is so many steps away, or the last one in this direction. None if there
    /// is no other.
    pub fn find_step(&self, steps: i32) -> Option<Place> {
        let current = self.place?;
        let places = self.list_places(current.concert);
        let index = places.iter().position(|place| *place == current);
        let from = match index {
            // Between this one and the next one
            Some(index) if self.is_after && steps < 0 => index as i64 + 1,
            Some(index) => index as i64,
            None if self.is_after && steps > 0 => -1,
            None => return None,
        };
        let to = (from + i64::from(steps)).clamp(0, (places.len() as i64 - 1).max(0));
        let place = places.get(to as usize).copied();
        place.filter(|_| to != from)
    }

    /// Goes to a section. Returns false if there is no such one.
    pub fn go_to(&mut self, place: Place) -> bool {
        let is_known = self.find_section(place).is_some();
        if is_known {
            self.place = Some(place);
            self.is_after = false;
        }
        is_known
    }

    pub fn end(&mut self) {
        self.place = None;
        self.is_after = false;
    }

    /// Returns the ID of the new piece.
    pub fn add_piece(&mut self, name: String, mut sections: Vec<Section>) -> u32 {
        let id = self.create_id();
        self.complete_ids(
            sections.iter_mut().map(|section| &mut section.id),
            Vec::new(),
        );
        self.pieces.push(Piece { id, name, sections });
        id
    }

    /// Returns false if there is no such piece.
    pub fn change_piece(&mut self, id: u32, name: String, mut sections: Vec<Section>) -> bool {
        let Some(index) = self.pieces.iter().position(|piece| piece.id == id) else {
            return false;
        };
        let known = self.pieces[index].sections.iter().map(|s| s.id).collect();
        self.complete_ids(sections.iter_mut().map(|section| &mut section.id), known);
        self.keep_place(|concerts| concerts.pieces[index] = Piece { id, name, sections });
        true
    }

    pub fn remove_piece(&mut self, id: u32) {
        self.keep_place(|concerts| {
            concerts.pieces.retain(|piece| piece.id != id);
            for concert in &mut concerts.concerts {
                concert.program.retain(|entry| entry.piece != id);
            }
        });
    }

    /// Returns the ID of the new concert.
    pub fn add_concert(&mut self, name: String) -> u32 {
        let id = self.create_id();
        let program = Vec::new();
        self.concerts.push(Concert { id, name, program });
        id
    }

    /// Returns false if the concert or one of the pieces doesn't exist.
    pub fn change_concert(
        &mut self,
        id: u32,
        name: String,
        mut program: Vec<ProgramEntry>,
    ) -> bool {
        let is_known = |entry: &ProgramEntry| self.find_piece(entry.piece).is_some();
        let index = self.concerts.iter().position(|concert| concert.id == id);
        let Some(index) = index.filter(|_| program.iter().all(is_known)) else {
            return false;
        };
        let known = self.concerts[index].program.iter().map(|e| e.id).collect();
        self.complete_ids(program.iter_mut().map(|entry| &mut entry.id), known);
        self.keep_place(|concerts| concerts.concerts[index] = Concert { id, name, program });
        true
    }

    pub fn remove_concert(&mut self, id: u32) {
        self.keep_place(|concerts| concerts.concerts.retain(|concert| concert.id != id));
    }

    /// If the change removes the current section, "Next" goes on with what comes after it.
    fn keep_place(&mut self, change: impl FnOnce(&mut Self)) {
        let Some(old) = self.place else {
            return change(self);
        };
        let before = self.list_places(old.concert);
        change(self);
        let places = self.list_places(old.concert);
        if places.is_empty() {
            return self.end();
        }
        if places.contains(&old) || !before.contains(&old) {
            return;
        }
        let played = before.iter().take_while(|place| **place != old);
        let last_played = played.filter(|place| places.contains(place)).last();
        self.place = Some(last_played.copied().unwrap_or(Place {
            concert: old.concert,
            ..Default::default()
        }));
        self.is_after = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections(numbers: &[u16]) -> Vec<Section> {
        let to_section = |&number: &u16| Section {
            number,
            ..Default::default()
        };
        numbers.iter().map(to_section).collect()
    }

    /// Bach has A B A, and is played again after Franck. The one without sections is in between.
    struct Example {
        concerts: Concerts,
        concert: u32,
        bach: u32,
        franck: u32,
    }

    fn create_example() -> Example {
        let mut concerts = Concerts::default();
        let bach = concerts.add_piece("Bach".into(), sections(&[100, 101, 100]));
        let franck = concerts.add_piece("Franck".into(), sections(&[150, 151, 152]));
        let speech = concerts.add_piece("Speech".into(), Vec::new());
        let concert = concerts.add_concert("Christmas".into());
        let other = concerts.add_concert("Easter".into());
        assert!(concerts.change_concert(
            concert,
            "Christmas".into(),
            entries(&[bach, speech, bach, franck])
        ));
        assert!(concerts.change_concert(other, "Easter".into(), entries(&[franck])));
        concerts.place = concerts.find_first(concert);
        Example {
            concerts,
            concert,
            bach,
            franck,
        }
    }

    fn entries(pieces: &[u32]) -> Vec<ProgramEntry> {
        pieces
            .iter()
            .map(|&piece| ProgramEntry { id: 0, piece })
            .collect()
    }

    impl Example {
        /// Goes on as "Next" and "Previous" do. Returns the number that is called.
        fn step(&mut self, is_forward: bool) -> Option<u16> {
            self.step_by(if is_forward { 1 } else { -1 })
        }

        fn step_by(&mut self, steps: i32) -> Option<u16> {
            let place = self.concerts.find_step(steps)?;
            assert!(self.concerts.go_to(place));
            Some(self.concerts.find_section(place).unwrap().number)
        }

        fn walk(&mut self, is_forward: bool) -> Vec<u16> {
            std::iter::from_fn(|| self.step(is_forward)).collect()
        }

        fn go(&mut self, steps: usize) {
            (0..steps).for_each(|_| assert!(self.step(true).is_some()));
        }

        fn change_program(&mut self, change: impl FnOnce(&mut Vec<ProgramEntry>)) {
            let mut program = self.concerts.concerts[0].program.clone();
            change(&mut program);
            assert!(
                self.concerts
                    .change_concert(self.concert, "Christmas".into(), program)
            );
        }

        fn change_bach(&mut self, change: impl FnOnce(&mut Vec<Section>)) {
            let mut sections = self.concerts.pieces[0].sections.clone();
            change(&mut sections);
            assert!(
                self.concerts
                    .change_piece(self.bach, "Bach".into(), sections)
            );
        }
    }

    #[test]
    fn walks_through_the_program() {
        let mut example = create_example();
        assert_eq!(example.walk(true), [101, 100, 100, 101, 100, 150, 151, 152]);
        assert_eq!(
            example.walk(false),
            [151, 150, 100, 101, 100, 100, 101, 100]
        );
        // Several steps end at the last section
        assert_eq!(example.step_by(7), Some(151));
        assert_eq!(example.step_by(10), Some(152));
        assert_eq!(example.step_by(10), None);
        assert_eq!(example.step_by(-10), Some(100));
        example.concerts.place = None;
        assert_eq!(example.step(true), None);
    }

    #[test]
    fn stays_in_the_piece_when_the_program_changes() {
        let mut example = create_example();
        example.go(4);
        let place = example.concerts.place;
        // The second Bach comes first now, and the first one is gone
        example.change_program(|program| {
            program.swap(0, 2);
            program.pop();
            program.pop();
        });
        assert_eq!(example.concerts.place, place);
        assert_eq!(example.walk(true), [100]);
    }

    #[test]
    fn goes_on_after_a_piece_that_was_removed() {
        let mut example = create_example();
        example.go(1);
        example.change_program(|program| drop(program.drain(..2)));
        assert_eq!(example.walk(true), [100, 101, 100, 150, 151, 152]);

        let mut example = create_example();
        example.go(4);
        example.concerts.remove_piece(example.bach);
        assert!(example.concerts.is_after);
        assert_eq!(example.walk(true), [150, 151, 152]);
        example.concerts.remove_piece(example.franck);
        assert_eq!(example.concerts.place, None);
        assert!(example.concerts.concerts[1].program.is_empty());
    }

    #[test]
    fn stays_in_the_section_when_the_piece_changes() {
        let mut example = create_example();
        example.go(2);
        let place = example.concerts.place;
        example.change_bach(|sections| {
            sections[2].number = 105;
            sections.insert(0, Section::default());
        });
        assert_eq!(example.concerts.place, place);
        assert_eq!(example.step(false), Some(101));
        assert_eq!(example.step(false), Some(100));
        assert_eq!(example.step(false), Some(0));
    }

    #[test]
    fn next_calls_what_comes_after_a_removed_section() {
        let mut example = create_example();
        example.go(1);
        example.change_bach(|sections| drop(sections.remove(1)));
        assert_eq!(example.step(true), Some(100));
        assert_eq!(example.step(false), Some(100));
        // Also if it was replaced, or if it was the first one
        example.change_bach(|sections| {
            sections[0] = Section {
                number: 7,
                ..Default::default()
            }
        });
        assert_eq!(example.step(true), Some(7));
        // Nothing comes after the last one
        example.walk(true);
        example.concerts.remove_piece(example.franck);
        assert_eq!(example.step(true), None);
        assert_eq!(example.step(false), Some(100));
    }

    #[test]
    fn a_section_can_be_replaced_in_two_steps() {
        let mut example = create_example();
        example.go(1);
        example.change_bach(|sections| drop(sections.remove(1)));
        let new = |number| Section {
            number,
            ..Default::default()
        };
        example.change_bach(|sections| sections.insert(1, new(7)));
        assert_eq!(example.step(true), Some(7));
        // The same for the first one, and if what was before it goes as well
        example.step(false);
        example.change_bach(|sections| drop(sections.remove(0)));
        assert_eq!(example.step(false), None);
        example.change_bach(|sections| sections.insert(0, new(8)));
        assert_eq!(example.step(true), Some(8));
        example.go(1);
        example.change_bach(|sections| drop(sections.remove(1)));
        example.change_bach(|sections| drop(sections.remove(0)));
        assert_eq!(example.step(true), Some(100));
    }

    #[test]
    fn never_uses_an_id_again() {
        let mut example = create_example();
        let id = example.concerts.add_piece("New".into(), Vec::new());
        example.concerts.remove_piece(id);
        assert!(example.concerts.add_piece("Other".into(), Vec::new()) > id);
        assert!(!example.concerts.change_piece(id, "New".into(), Vec::new()));
        // Neither one that the client makes up or sends twice
        example.change_bach(|sections| {
            sections[1].id = sections[0].id;
            sections[2].id = 999;
        });
        let mut ids: Vec<u32> = example.concerts.pieces[0]
            .sections
            .iter()
            .map(|s| s.id)
            .collect();
        ids.dedup();
        assert!(ids.len() == 3 && !ids.contains(&999));
        assert!(
            !example
                .concerts
                .change_concert(example.concert, String::new(), entries(&[id]))
        );
    }
}
