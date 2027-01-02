use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;

use crate::combinations::{ButtonBinding, CombinationButton, function_key_button};
use crate::config::MidiEventSpec;

// Defines how a control (Stop channel or Tremulant) is toggled
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StopChannelControl {
    pub enable_event: Option<MidiEventSpec>,
    pub disable_event: Option<MidiEventSpec>,
}

/// Unified action type returned when checking events
#[derive(Debug, PartialEq)]
pub enum ControlAction {
    SetStop {
        index: usize,
        internal_channel: u8,
        active: bool,
    },
    SetTremulant {
        id: String,
        active: bool,
    },
    PressButton(CombinationButton),
    /// Organ mode: switch a stop on or off, or toggle it (`active` None).
    ConsoleStop {
        id: String,
        active: Option<bool>,
    },
    /// Organ mode: switch a coupler on or off, or toggle it (`active` None).
    ConsoleCoupler {
        id: String,
        active: Option<bool>,
    },
    /// Organ mode: press a combination.
    ConsoleCombination {
        id: String,
    },
    /// Organ mode: turn a switch on or off, or toggle or press it (`active` None).
    ConsoleSwitch {
        id: String,
        active: Option<bool>,
    },
}

/// What a console binding is attached to. Ids come from the organ
/// definition, so bindings survive changes in the order of stops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConsoleTargetKind {
    Stop,
    Coupler,
    Combination,
    /// A button or knob of the console apart from those of the stops and couplers.
    Switch,
    /// The real keyboard that plays a manual, which is kept with the console settings.
    Manual,
    /// The real pedal that moves a swell box, kept there as well.
    Enclosure,
}

impl ConsoleTargetKind {
    /// Stops and couplers can have one event to switch them on and another one for off.
    pub fn has_off_event(&self) -> bool {
        matches!(self, Self::Stop | Self::Coupler | Self::Switch)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct MidiControlMap {
    // Map<StopIndex, Map<InternalChannel, Control>>
    pub stops: HashMap<usize, HashMap<u8, StopChannelControl>>,

    // Map<TremulantID, Control>
    #[serde(default)]
    pub tremulants: HashMap<String, StopChannelControl>,

    /// Those of older versions, for the presets from 0 to 11
    #[serde(default, skip_serializing)]
    presets: HashMap<usize, Option<MidiEventSpec>>,
    /// For the numbered combinations, with one event per button
    #[serde(default)]
    buttons: Vec<(CombinationButton, MidiEventSpec)>,

    // --- Organ mode (keyed by the ids of the organ definition) ---
    #[serde(default)]
    pub console_stops: HashMap<String, StopChannelControl>,
    #[serde(default)]
    pub console_couplers: HashMap<String, StopChannelControl>,
    #[serde(default)]
    pub console_combinations: HashMap<String, MidiEventSpec>,
    #[serde(default)]
    pub console_switches: HashMap<String, StopChannelControl>,
}

impl MidiControlMap {
    pub fn new() -> Self {
        Self {
            stops: HashMap::new(),
            tremulants: HashMap::new(),
            presets: HashMap::new(),
            buttons: Vec::new(),
            console_stops: HashMap::new(),
            console_couplers: HashMap::new(),
            console_combinations: HashMap::new(),
            console_switches: HashMap::new(),
        }
    }

    /// Binds a MIDI event to a console element. Combinations only have a
    /// trigger; for them `is_enable_action` is ignored.
    pub fn learn_console(
        &mut self,
        kind: &ConsoleTargetKind,
        id: &str,
        event: MidiEventSpec,
        is_enable_action: bool,
    ) {
        let controls = match kind {
            ConsoleTargetKind::Stop => &mut self.console_stops,
            ConsoleTargetKind::Coupler => &mut self.console_couplers,
            ConsoleTargetKind::Switch => &mut self.console_switches,
            ConsoleTargetKind::Combination => {
                self.console_combinations.insert(id.to_string(), event);
                return;
            }
            ConsoleTargetKind::Manual | ConsoleTargetKind::Enclosure => return,
        };
        let entry = controls.entry(id.to_string()).or_default();
        if is_enable_action {
            entry.enable_event = Some(event);
        } else {
            entry.disable_event = Some(event);
        }
    }

    pub fn clear_console(&mut self, kind: &ConsoleTargetKind, id: &str) {
        match kind {
            ConsoleTargetKind::Stop => {
                self.console_stops.remove(id);
            }
            ConsoleTargetKind::Coupler => {
                self.console_couplers.remove(id);
            }
            ConsoleTargetKind::Combination => {
                self.console_combinations.remove(id);
            }
            ConsoleTargetKind::Switch => {
                self.console_switches.remove(id);
            }
            ConsoleTargetKind::Manual | ConsoleTargetKind::Enclosure => {}
        }
    }

    /// A short description of what is bound to a console element, if anything.
    pub fn describe_console(&self, kind: &ConsoleTargetKind, id: &str) -> Option<String> {
        let control = match kind {
            ConsoleTargetKind::Stop => self.console_stops.get(id)?,
            ConsoleTargetKind::Coupler => self.console_couplers.get(id)?,
            ConsoleTargetKind::Switch => self.console_switches.get(id)?,
            ConsoleTargetKind::Combination => {
                return self.console_combinations.get(id).map(|e| e.to_string());
            }
            ConsoleTargetKind::Manual | ConsoleTargetKind::Enclosure => return None,
        };
        match (&control.enable_event, &control.disable_event) {
            (Some(on), Some(off)) => Some(format!("{} / {}", on, off)),
            (Some(on), None) => Some(on.to_string()),
            (None, Some(off)) => Some(format!("- / {}", off)),
            (None, None) => None,
        }
    }

    /// Checks incoming MIDI against the organ-mode bindings. An element with
    /// only an "on" event is toggled by it, which suits a single push button.
    pub fn check_console_event(&self, incoming: &MidiEventSpec) -> Vec<ControlAction> {
        let mut actions = Vec::new();
        let mut check = |controls: &HashMap<String, StopChannelControl>,
                         make: &dyn Fn(String, Option<bool>) -> ControlAction| {
            for (id, control) in controls {
                if control.enable_event.as_ref() == Some(incoming) {
                    let active = control.disable_event.is_some().then_some(true);
                    actions.push(make(id.clone(), active));
                } else if control.disable_event.as_ref() == Some(incoming) {
                    actions.push(make(id.clone(), Some(false)));
                }
            }
        };
        check(&self.console_stops, &|id, active| ControlAction::ConsoleStop { id, active });
        check(&self.console_couplers, &|id, active| ControlAction::ConsoleCoupler {
            id,
            active,
        });
        check(&self.console_switches, &|id, active| ControlAction::ConsoleSwitch {
            id,
            active,
        });
        for (id, trigger) in &self.console_combinations {
            if trigger == incoming {
                actions.push(ControlAction::ConsoleCombination { id: id.clone() });
            }
        }
        actions
    }

    pub fn get_file_path(organ_id: &str) -> PathBuf {
        let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")
            .expect("Could not get configuration file path");
        let parent = config_path.parent().expect("Could not get config parent");
        parent.join(format!("{}.midi.json", organ_id))
    }

    /// Older versions used the name of the organ instead of its ID, and another
    /// extension. That one isn't written anymore, because an ID can only differ
    /// from a name by its case, which some file systems ignore.
    pub fn load(organ_id: &str, organ_name: &str) -> Self {
        let mut path = Self::get_file_path(organ_id);
        if !path.exists() {
            let safe_name: String = organ_name
                .chars()
                .map(|x| if x.is_alphanumeric() { x } else { '_' })
                .collect();
            path.set_file_name(format!("{}.midi_map.json", safe_name));
        }
        if path.exists() {
            if let Ok(file) = File::open(&path) {
                let reader = BufReader::new(file);
                if let Ok(map) = serde_json::from_reader::<_, Self>(reader) {
                    return map.with_buttons_of_presets();
                }
            }
        }
        Self::new()
    }

    fn with_buttons_of_presets(mut self) -> Self {
        for (slot, event) in std::mem::take(&mut self.presets) {
            let button = function_key_button(slot);
            if let Some(event) = event.filter(|_| self.find_button_event(&button).is_none()) {
                self.learn_button(button, event);
            }
        }
        self
    }

    pub fn save(&self, organ_id: &str) -> Result<()> {
        let path = Self::get_file_path(organ_id);
        let file = File::create(path)?;
        let writer = BufWriter::new(file);
        serde_json::to_writer_pretty(writer, self)?;
        Ok(())
    }

    pub fn learn_stop(
        &mut self,
        stop_index: usize,
        internal_channel: u8,
        event: MidiEventSpec,
        is_enable_action: bool,
    ) {
        let stop_entry = self.stops.entry(stop_index).or_default();
        let ch_entry = stop_entry.entry(internal_channel).or_default();

        if is_enable_action {
            ch_entry.enable_event = Some(event);
        } else {
            ch_entry.disable_event = Some(event);
        }
    }

    pub fn learn_tremulant(
        &mut self,
        trem_id: String,
        event: MidiEventSpec,
        is_enable_action: bool,
    ) {
        let entry = self.tremulants.entry(trem_id).or_default();
        if is_enable_action {
            entry.enable_event = Some(event);
        } else {
            entry.disable_event = Some(event);
        }
    }

    pub fn learn_button(&mut self, button: CombinationButton, event: MidiEventSpec) {
        self.clear_button(&button);
        self.buttons.push((button, event));
    }

    pub fn list_button_events(&self) -> Vec<ButtonBinding> {
        let buttons = self.buttons.iter();
        let bindings = buttons.map(|(button, event)| ButtonBinding {
            button: *button,
            event: event.to_string(),
        });
        bindings.collect()
    }

    pub fn find_button_event(&self, button: &CombinationButton) -> Option<&MidiEventSpec> {
        let mut buttons = self.buttons.iter();
        buttons.find(|(b, _)| b == button).map(|(_, event)| event)
    }

    pub fn clear_stop(&mut self, stop_index: usize, internal_channel: u8) {
        if let Some(stop_entry) = self.stops.get_mut(&stop_index) {
            stop_entry.remove(&internal_channel);
        }
    }

    pub fn clear_tremulant(&mut self, trem_id: &str) {
        self.tremulants.remove(trem_id);
    }

    pub fn clear_button(&mut self, button: &CombinationButton) {
        self.buttons.retain(|(b, _)| b != button);
    }

    /// Checks incoming MIDI against the map and returns a list of actions to take.
    pub fn check_event(&self, incoming: &MidiEventSpec) -> Vec<ControlAction> {
        let mut actions = Vec::new();

        // Check Stops
        for (stop_idx, channel_map) in &self.stops {
            for (internal_channel, control) in channel_map {
                if let Some(trigger) = &control.enable_event {
                    if trigger == incoming {
                        actions.push(ControlAction::SetStop {
                            index: *stop_idx,
                            internal_channel: *internal_channel,
                            active: true,
                        });
                    }
                }
                if let Some(trigger) = &control.disable_event {
                    if trigger == incoming {
                        actions.push(ControlAction::SetStop {
                            index: *stop_idx,
                            internal_channel: *internal_channel,
                            active: false,
                        });
                    }
                }
            }
        }

        // Check Tremulants
        for (trem_id, control) in &self.tremulants {
            if let Some(trigger) = &control.enable_event {
                if trigger == incoming {
                    actions.push(ControlAction::SetTremulant {
                        id: trem_id.clone(),
                        active: true,
                    });
                }
            }
            if let Some(trigger) = &control.disable_event {
                if trigger == incoming {
                    actions.push(ControlAction::SetTremulant {
                        id: trem_id.clone(),
                        active: false,
                    });
                }
            }
        }

        // Check the buttons for the numbered combinations
        for (button, trigger) in &self.buttons {
            if trigger == incoming {
                actions.push(ControlAction::PressButton(*button));
            }
        }

        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(note: u8, off: bool) -> MidiEventSpec {
        MidiEventSpec::Note {
            channel: 15,
            note,
            is_note_off: off,
        }
    }

    #[test]
    fn console_bindings_switch_toggle_and_trigger() {
        let mut map = MidiControlMap::new();
        map.learn_console(&ConsoleTargetKind::Stop, "007", note(10, false), true);
        // Only an "on" event: it toggles.
        assert_eq!(
            map.check_console_event(&note(10, false)),
            [ControlAction::ConsoleStop {
                id: "007".into(),
                active: None
            }]
        );
        // With an "off" event too, each does exactly its job.
        map.learn_console(&ConsoleTargetKind::Stop, "007", note(10, true), false);
        assert_eq!(
            map.check_console_event(&note(10, false)),
            [ControlAction::ConsoleStop {
                id: "007".into(),
                active: Some(true)
            }]
        );
        assert_eq!(
            map.check_console_event(&note(10, true)),
            [ControlAction::ConsoleStop {
                id: "007".into(),
                active: Some(false)
            }]
        );

        map.learn_console(&ConsoleTargetKind::Coupler, "c1", note(11, false), true);
        map.learn_console(&ConsoleTargetKind::Combination, "G001", note(12, false), true);
        assert_eq!(
            map.check_console_event(&note(12, false)),
            [ControlAction::ConsoleCombination { id: "G001".into() }]
        );
        assert!(map.check_console_event(&note(99, false)).is_empty());
        // Direct-mode bindings are a separate table.
        assert!(map.check_event(&note(10, false)).is_empty());

        assert!(map
            .describe_console(&ConsoleTargetKind::Stop, "007")
            .unwrap()
            .contains(" / "));
        assert!(map.describe_console(&ConsoleTargetKind::Stop, "008").is_none());
        map.clear_console(&ConsoleTargetKind::Stop, "007");
        assert!(map.check_console_event(&note(10, false)).is_empty());

        // The bindings survive saving, and old files without them still load.
        let json = serde_json::to_string(&map).unwrap();
        let back: MidiControlMap = serde_json::from_str(&json).unwrap();
        assert_eq!(back.console_couplers.len(), 1);
        assert_eq!(back.console_combinations.len(), 1);
        let old: MidiControlMap = serde_json::from_str(r#"{"stops":{}}"#).unwrap();
        assert!(old.console_stops.is_empty());
    }
}
