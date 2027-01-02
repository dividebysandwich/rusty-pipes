use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::Result;
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::console_state::SavedRegistration;
use crate::json_file;

/// The highest number that three digits can call.
pub const MAX_NUMBER: u16 = 999;
/// The most buttons for the numbers from 1 on, and for the combinations of a manual.
pub const MAX_BUTTONS: u8 = 20;
/// The function keys call the combinations from 1 on.
pub const FUNCTION_KEY_COUNT: usize = 12;

/// Older versions kept twelve presets per organ in this file.
const PRESET_FILE_NAME: &str = "rusty-pipes.presets.json";
/// What older versions called the registrations of the stepper in the console settings,
/// followed by their number.
const STEPPER_PREFIX: &str = "stepper ";

type PresetBank = [Option<SavedCombination>; FUNCTION_KEY_COUNT];

/// A registration that the player saved under a number.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SavedCombination {
    pub name: String,
    /// The MIDI channels that played the stops in older versions
    pub stop_channels: HashMap<usize, BTreeSet<u8>>,
    /// Only missing if an older version saved the channels instead
    #[serde(default)]
    pub console: Option<SavedRegistration>,
}

/// The combinations of an organ.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Combinations {
    pub numbered: BTreeMap<u16, SavedCombination>,
    /// Only for the stops, couplers and tremulants of one manual, by its ID and the number of
    /// the button.
    pub divisionals: BTreeMap<String, BTreeMap<u8, SavedCombination>>,
    /// How many buttons the page shows for the numbers from 1 on.
    pub general_count: u8,
    /// The same for the divisionals, by the ID of the manual.
    pub divisional_counts: BTreeMap<String, u8>,
}

/// A button that has to do with the combinations.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CombinationButton {
    /// Saves on the button that is pressed next instead of calling it
    Set,
    Previous,
    Next,
    /// Everything off
    Cancel,
    /// Erases the last typed digit
    Backspace,
    Digit {
        digit: u8,
    },
    Number {
        number: u16,
    },
    /// A combination of one manual, given by its ID.
    Divisional {
        manual: String,
        number: u8,
    },
}

/// The button that a function key presses.
pub fn function_key_button(slot: usize) -> CombinationButton {
    CombinationButton::Number {
        number: slot as u16 + 1,
    }
}

/// How the button is called where the player learns an event for it.
impl std::fmt::Display for CombinationButton {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Set => write!(f, "{}", t!("console.set")),
            Self::Previous => write!(f, "{}", t!("combinations.previous")),
            Self::Next => write!(f, "{}", t!("combinations.next")),
            Self::Cancel => write!(f, "{}", t!("combinations.cancel")),
            Self::Backspace => write!(f, "⌫"),
            Self::Digit { digit } => write!(f, "{}", digit),
            Self::Number { number } => write!(f, "{:03}", number),
            Self::Divisional { manual, number } => write!(f, "{} {}", manual, number),
        }
    }
}

/// What the user interfaces draw.
#[derive(Serialize, ToSchema, Clone, Debug, Default, PartialEq)]
pub struct CombinationsView {
    pub is_setting: bool,
    /// The digits that were typed so far
    pub typed: String,
    /// The number that was called or saved last
    pub current: Option<u16>,
    /// The registration is not the one of the current number any more
    pub is_changed: bool,
    pub numbered: Vec<CombinationItem>,
    /// How many buttons there are for the numbers from 1 on.
    pub general_count: u8,
    /// One for each manual.
    pub divisionals: Vec<DivisionalsView>,
}

/// The combinations of one manual.
#[derive(Serialize, ToSchema, Clone, Debug, PartialEq)]
pub struct DivisionalsView {
    /// The ID of the manual.
    pub manual: String,
    /// How many buttons there are.
    pub count: u8,
    /// The numbers of the buttons with something on them.
    pub saved: Vec<u8>,
    /// The one that was called or saved last
    pub current: Option<u8>,
    /// The manual is not as saved there any more
    pub is_changed: bool,
}

#[derive(Serialize, ToSchema, Clone, Debug, PartialEq)]
pub struct CombinationItem {
    pub number: u16,
    pub name: String,
}

pub fn get_settings_path(file_name: &str) -> PathBuf {
    let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")
        .expect("Could not get configuration file path");
    let parent = config_path.parent().expect("Could not get config parent");
    parent.join(file_name)
}

impl Combinations {
    pub fn get_file_path(organ_id: &str) -> PathBuf {
        get_settings_path(&format!("{}.combinations.json", organ_id))
    }

    /// Takes over what older versions saved as presets and in the stepper if there is no file yet.
    pub fn load(
        organ_id: &str,
        organ_name: &str,
        captured: &HashMap<String, SavedRegistration>,
    ) -> Self {
        let path = Self::get_file_path(organ_id);
        if let Some(saved) = json_file::read(&path) {
            return saved;
        }
        let presets = load_presets(&get_settings_path(PRESET_FILE_NAME), organ_id, organ_name);
        let combinations = Self::from_older(presets, captured);
        if !combinations.numbered.is_empty()
            && let Err(e) = json_file::write(&path, &combinations)
        {
            log::error!("Failed to save {:?}: {}", path, e);
        }
        combinations
    }

    /// The presets keep their numbers. The frames of the stepper keep theirs as well, or all
    /// move up by hundreds if a preset is in the way.
    fn from_older(presets: PresetBank, captured: &HashMap<String, SavedRegistration>) -> Self {
        let numbered: BTreeMap<u16, SavedCombination> = (1..)
            .zip(presets)
            .filter_map(|(number, preset)| Some((number, preset?)))
            .collect();
        let frames = captured.iter().filter_map(|(id, registration)| {
            let frame: u16 = id.strip_prefix(STEPPER_PREFIX)?.parse().ok()?;
            Some((frame, registration))
        });
        let frames: BTreeMap<u16, _> = frames.collect();
        let fits = |offset: &u16| {
            let mut numbers = frames.keys().map(|frame| frame.saturating_add(*offset));
            numbers.all(|number| number <= MAX_NUMBER && !numbered.contains_key(&number))
        };
        let offset = (0..MAX_NUMBER).step_by(100).find(fits);
        let mut combinations = Self {
            numbered,
            ..Default::default()
        };
        for (frame, registration) in frames {
            let number = match offset {
                Some(offset) => Some(frame + offset),
                None if frame <= MAX_NUMBER && !combinations.numbered.contains_key(&frame) => {
                    Some(frame)
                }
                None => combinations.find_free(Some(frame.min(MAX_NUMBER))),
            };
            let Some(number) = number else {
                log::warn!("No number is left for frame {} of the stepper", frame);
                continue;
            };
            let combination = SavedCombination {
                console: Some(registration.clone()),
                ..Default::default()
            };
            combinations.numbered.insert(number, combination);
        }
        combinations
    }

    /// Forgets the combinations of a manual.
    pub fn remove_manual(&mut self, id: &str) {
        self.divisionals.remove(id);
        self.divisional_counts.remove(id);
    }

    /// The saved numbers after or before the current one, the nearest first. Without a current
    /// one, all are after it.
    pub fn list_from(&self, current: Option<u16>, is_after: bool) -> Vec<u16> {
        let numbers = self.numbered.keys().copied();
        match current {
            Some(current) if is_after => numbers.filter(|&n| n > current).collect(),
            Some(current) => numbers.rev().filter(|&n| n < current).collect(),
            None if is_after => numbers.collect(),
            None => Vec::new(),
        }
    }

    /// The number for a new combination after the current one, or after all if there is none.
    pub fn find_free(&self, current: Option<u16>) -> Option<u16> {
        let last = || self.numbered.keys().next_back().copied();
        let first = current.or_else(last).map_or(1, |number| number + 1);
        let mut numbers = (first..=MAX_NUMBER).chain(1..first.min(MAX_NUMBER));
        numbers.find(|number| !self.numbered.contains_key(number))
    }
}

/// Presets of the oldest versions are saved under the name of the organ. The prefix makes sure
/// that an ID is never mistaken for a name.
fn load_presets(path: &Path, organ_id: &str, organ_name: &str) -> PresetBank {
    let Ok(file) = File::open(path) else {
        return PresetBank::default();
    };
    let banks: Result<HashMap<String, PresetBank>, _> =
        serde_json::from_reader(BufReader::new(file));
    match banks {
        Ok(mut banks) => {
            let bank = banks.remove(&format!("id:{}", organ_id));
            bank.or_else(|| banks.remove(organ_name))
                .unwrap_or_default()
        }
        Err(e) => {
            log::error!("Could not read the presets in {:?}: {}", path, e);
            PresetBank::default()
        }
    }
}

/// Collects the digits of a number that is typed on the buttons 0 to 9.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypedNumber(String);

impl TypedNumber {
    /// Returns the number once it has three digits, and starts again.
    pub fn push(&mut self, digit: u8) -> Option<u16> {
        self.0.push(char::from(b'0' + digit.min(9)));
        if self.0.len() < 3 {
            return None;
        }
        std::mem::take(&mut self.0).parse().ok()
    }

    pub fn erase_last(&mut self) {
        self.0.pop();
    }

    pub fn digits(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use crate::test_support::TempDir;

    fn named(name: &str) -> SavedCombination {
        SavedCombination {
            name: name.to_string(),
            ..Default::default()
        }
    }

    fn with_numbers(numbers: &[u16]) -> Combinations {
        let numbered = numbers.iter().map(|&n| (n, named(""))).collect();
        Combinations {
            numbered,
            ..Default::default()
        }
    }

    fn frames(numbers: &[u16]) -> HashMap<String, SavedRegistration> {
        let ids = numbers.iter().map(|n| format!("stepper {}", n));
        ids.chain(["general 1".to_string()])
            .map(|id| (id, SavedRegistration::default()))
            .collect()
    }

    #[test]
    fn new_combinations_never_replace_others() {
        assert_eq!(with_numbers(&[]).find_free(None), Some(1));
        let saved = with_numbers(&[1, 2, 4]);
        assert_eq!(saved.find_free(None), Some(5));
        assert_eq!(saved.find_free(Some(1)), Some(3));
        assert_eq!(saved.find_free(Some(MAX_NUMBER)), Some(3));
        assert_eq!(with_numbers(&[MAX_NUMBER]).find_free(None), Some(1));
        let all: Vec<u16> = (1..=MAX_NUMBER).collect();
        assert_eq!(with_numbers(&all).find_free(Some(5)), None);
    }

    #[test]
    fn steps_through_the_saved_numbers() {
        assert!(with_numbers(&[]).list_from(None, true).is_empty());
        let saved = with_numbers(&[1, 5, 23]);
        assert_eq!(saved.list_from(None, true), [1, 5, 23]);
        assert_eq!(saved.list_from(Some(1), true), [5, 23]);
        assert_eq!(saved.list_from(Some(7), true), [23]);
        assert!(saved.list_from(Some(23), true).is_empty());
        assert_eq!(saved.list_from(Some(23), false), [5, 1]);
        assert!(saved.list_from(Some(1), false).is_empty());
        assert!(saved.list_from(None, false).is_empty());
    }

    #[test]
    fn three_digits_make_a_number() {
        let mut typed = TypedNumber::default();
        assert_eq!((typed.push(0), typed.push(2)), (None, None));
        assert_eq!(typed.digits(), "02");
        assert_eq!(typed.push(3), Some(23));
        assert!(typed.digits().is_empty());
        assert_eq!([9, 9, 9].map(|d| typed.push(d))[2], Some(MAX_NUMBER));
    }

    #[test]
    fn presets_and_the_stepper_of_older_versions_become_numbers() {
        let mut presets = PresetBank::default();
        presets[0] = Some(named("Tutti"));
        presets[11] = Some(named("Flutes"));
        let numbers = |presets: &PresetBank, steps: &[u16]| {
            let all = Combinations::from_older(presets.clone(), &frames(steps));
            all.numbered.keys().copied().collect::<Vec<_>>()
        };
        assert_eq!(numbers(&presets, &[]), [1, 12]);
        assert_eq!(numbers(&presets, &[0, 2]), [0, 1, 2, 12]);
        assert_eq!(numbers(&presets, &[0, 1]), [1, 12, 100, 101]);
        // They can't all move up
        assert_eq!(numbers(&presets, &[1, 999]), [1, 2, 12, 999]);

        let all = Combinations::from_older(presets, &frames(&[1]));
        assert_eq!(all.numbered[&1].name, "Tutti");
        assert!(all.numbered[&1].console.is_none() && all.numbered[&101].console.is_some());
    }

    #[test]
    fn finds_the_presets_of_an_organ() {
        let dir = TempDir::new("presets");
        let path = dir.path().join("presets.json");
        let preset = r#"{"name": "Tutti", "stop_channels": {"3": [0, 9]}}"#;
        let bank = format!("[{}{}]", preset, ", null".repeat(11));
        fs::write(&path, format!(r#"{{"Organ": {0}, "id:b": {0}}}"#, bank)).unwrap();
        for (id, name) in [("a", "Organ"), ("b", "Other")] {
            let presets = load_presets(&path, id, name);
            let tutti = presets[0].as_ref().unwrap();
            assert_eq!(tutti.stop_channels[&3], BTreeSet::from([0, 9]));
            assert!(presets[1].is_none());
        }
        assert!(load_presets(&path, "a", "Other")[0].is_none());
    }

    #[test]
    fn files_that_cannot_be_read_are_kept() {
        let dir = TempDir::new("combinations");
        let path = dir.path().join("a.combinations.json");
        let mut saved = with_numbers(&[0, 23]);
        saved.numbered.insert(5, named("Plenum"));
        json_file::write(&path, &saved).unwrap();
        assert_eq!(json_file::read(&path), Some(saved));

        let aside = dir.path().join("a.combinations.json.unreadable");
        for unreadable in [
            br#"{"numbered": {"1": {"stops": []}}}"#.as_slice(),
            b"{\xff}",
        ] {
            fs::write(&path, unreadable).unwrap();
            assert_eq!(json_file::read::<Combinations>(&path), None);
            assert!(!path.exists() && fs::read(&aside).unwrap() == unreadable);
        }
    }
}
