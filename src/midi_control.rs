use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use utoipa::ToSchema;

use crate::combinations::{CombinationButton, function_key_button};
use crate::config::MidiEventSpec;
use crate::json_file;

/// The events that switch a control on and off.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SwitchEvents {
    pub enable_event: Option<MidiEventSpec>,
    pub disable_event: Option<MidiEventSpec>,
    /// The "off" event was taken for something else, which doesn't turn the "on" event into
    /// a toggle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_enables: bool,
}

impl SwitchEvents {
    /// One event for both can only mean the other state.
    fn is_toggled_by(&self, event: &MidiEventSpec) -> bool {
        self.enable_event.as_ref() == Some(event) && self.disable_event.as_ref() == Some(event)
    }

    fn list_events(&self) -> Vec<MidiEventSpec> {
        let events = [&self.enable_event, &self.disable_event];
        let mut events: Vec<_> = events.into_iter().flatten().cloned().collect();
        events.dedup();
        events
    }
}

/// Something that a MIDI event or a key of the computer can switch or press.
#[derive(Serialize, Deserialize, ToSchema, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Control {
    /// A stop, coupler, combination or switch of the organ, by the ID in its definition
    Console {
        target: ConsoleTargetKind,
        id: String,
    },
    Tremulant {
        id: String,
    },
    Button {
        button: CombinationButton,
    },
}

/// A control with the key of the computer that presses it.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LearnedKey {
    pub control: Control,
    pub key: String,
}

/// Everything that presses a control.
#[derive(Clone, Debug, PartialEq)]
pub struct LearnedControl {
    pub control: Control,
    /// Two if one switches it on and the other one off
    pub events: Vec<MidiEventSpec>,
    pub key: Option<String>,
}

/// Unified action type returned when checking events
#[derive(Debug, PartialEq)]
pub enum ControlAction {
    SetTremulant {
        id: String,
        active: bool,
    },
    PressButton(CombinationButton),
    /// Switches it to the other state
    Toggle(Control),
    /// Switch a stop on or off, or toggle it (`active` None).
    ConsoleStop {
        id: String,
        active: Option<bool>,
    },
    /// Switch a coupler on or off, or toggle it (`active` None).
    ConsoleCoupler {
        id: String,
        active: Option<bool>,
    },
    /// Press a combination.
    ConsoleCombination {
        id: String,
    },
    /// Turn a switch on or off, or toggle or press it (`active` None).
    ConsoleSwitch {
        id: String,
        active: Option<bool>,
    },
}

/// What a console binding is attached to. Ids come from the organ
/// definition, so bindings survive changes in the order of stops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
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
    // Map<TremulantID, Control>
    #[serde(default)]
    pub tremulants: HashMap<String, SwitchEvents>,

    /// Those of older versions, for the presets from 0 to 11
    #[serde(default, skip_serializing)]
    presets: HashMap<usize, Option<MidiEventSpec>>,
    /// For the numbered combinations, with one event per button
    #[serde(default)]
    buttons: Vec<(CombinationButton, MidiEventSpec)>,

    #[serde(default, deserialize_with = "read_known_keys")]
    keys: Vec<LearnedKey>,

    // --- Keyed by the ids of the organ definition ---
    #[serde(default)]
    pub console_stops: HashMap<String, SwitchEvents>,
    #[serde(default)]
    pub console_couplers: HashMap<String, SwitchEvents>,
    #[serde(default)]
    pub console_combinations: HashMap<String, MidiEventSpec>,
    #[serde(default)]
    pub console_switches: HashMap<String, SwitchEvents>,
}

/// Leaves out the keys of controls that only other versions have.
fn read_known_keys<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<LearnedKey>, D::Error> {
    let saved = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let keys = saved.into_iter().map(serde_json::from_value);
    let known = keys.filter_map(|key| {
        key.inspect_err(|e| log::warn!("Left out a learned key: {}", e))
            .ok()
    });
    Ok(known.collect())
}

impl MidiControlMap {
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
            entry.only_enables = false;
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
        let control = Control::Console {
            target: kind.clone(),
            id: id.to_string(),
        };
        let key = self.find_key(&control).map(str::to_string);
        let bound: Vec<String> = self
            .describe_console_events(kind, id)
            .into_iter()
            .chain(key)
            .collect();
        (!bound.is_empty()).then(|| bound.join(", "))
    }

    fn describe_console_events(&self, kind: &ConsoleTargetKind, id: &str) -> Option<String> {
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

    /// Checks incoming MIDI against the bindings of the console. An element with
    /// only an "on" event is toggled by it, which suits a single push button.
    pub fn check_console_event(&self, incoming: &MidiEventSpec) -> Vec<ControlAction> {
        let mut actions = Vec::new();
        let mut check = |controls: &HashMap<String, SwitchEvents>,
                         make: &dyn Fn(String, Option<bool>) -> ControlAction| {
            for (id, control) in controls {
                if control.enable_event.as_ref() == Some(incoming) {
                    let is_switch = control.disable_event.is_some() || control.only_enables;
                    let active = is_switch.then_some(true);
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
        json_file::read(&path)
            .map(Self::with_buttons_of_presets)
            .unwrap_or_default()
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

    pub fn find_button_event(&self, button: &CombinationButton) -> Option<&MidiEventSpec> {
        let mut buttons = self.buttons.iter();
        buttons.find(|(b, _)| b == button).map(|(_, event)| event)
    }

    pub fn clear_tremulant(&mut self, trem_id: &str) {
        self.tremulants.remove(trem_id);
    }

    pub fn clear_button(&mut self, button: &CombinationButton) {
        self.buttons.retain(|(b, _)| b != button);
    }

    /// Forgets what was learned for the stops and combinations of an added manual.
    pub fn remove_manual(&mut self, manual_id: &str) {
        let is_its_stop = |id: &str| {
            let rest = id.strip_prefix(manual_id);
            rest.is_some_and(|rest| rest.starts_with('/'))
        };
        let is_its_button = |button: &CombinationButton| matches!(button, CombinationButton::Divisional { manual, .. } if manual == manual_id);
        self.console_stops.retain(|id, _| !is_its_stop(id));
        self.buttons.retain(|(button, _)| !is_its_button(button));
        self.keys.retain(|learned| match &learned.control {
            Control::Console { target, id } => {
                *target != ConsoleTargetKind::Stop || !is_its_stop(id)
            }
            Control::Button { button } => !is_its_button(button),
            Control::Tremulant { .. } => true,
        });
    }

    /// Lists all controls that something was learned for.
    pub fn list_controls(&self) -> Vec<LearnedControl> {
        let tremulants = self.tremulants.keys();
        let tremulants = tremulants.map(|id| Control::Tremulant { id: id.clone() });
        let buttons = self.buttons.iter();
        let buttons = buttons.map(|(button, _)| Control::Button {
            button: button.clone(),
        });
        let mut controls: Vec<Control> = tremulants.chain(buttons).collect();
        let mut add_console = |target: ConsoleTargetKind, ids: Vec<&String>| {
            controls.extend(ids.into_iter().map(|id| Control::Console {
                target: target.clone(),
                id: id.clone(),
            }));
        };
        add_console(ConsoleTargetKind::Stop, self.console_stops.keys().collect());
        add_console(
            ConsoleTargetKind::Coupler,
            self.console_couplers.keys().collect(),
        );
        add_console(
            ConsoleTargetKind::Switch,
            self.console_switches.keys().collect(),
        );
        add_console(
            ConsoleTargetKind::Combination,
            self.console_combinations.keys().collect(),
        );
        for learned in &self.keys {
            if !controls.contains(&learned.control) {
                controls.push(learned.control.clone());
            }
        }
        let learned = controls.into_iter().map(|control| LearnedControl {
            events: self.list_events(&control),
            key: self.find_key(&control).map(str::to_string),
            control,
        });
        learned
            .filter(|learned| !learned.events.is_empty() || learned.key.is_some())
            .collect()
    }

    fn list_events(&self, control: &Control) -> Vec<MidiEventSpec> {
        let pair = match control {
            Control::Tremulant { id } => self.tremulants.get(id),
            Control::Button { button } => {
                return self
                    .find_button_event(button)
                    .cloned()
                    .into_iter()
                    .collect();
            }
            Control::Console { target, id } => match target {
                ConsoleTargetKind::Stop => self.console_stops.get(id),
                ConsoleTargetKind::Coupler => self.console_couplers.get(id),
                ConsoleTargetKind::Switch => self.console_switches.get(id),
                ConsoleTargetKind::Combination => {
                    return self
                        .console_combinations
                        .get(id)
                        .cloned()
                        .into_iter()
                        .collect();
                }
                ConsoleTargetKind::Manual | ConsoleTargetKind::Enclosure => None,
            },
        };
        pair.map(SwitchEvents::list_events)
            .unwrap_or_default()
    }

    fn find_key(&self, control: &Control) -> Option<&str> {
        let mut keys = self.keys.iter();
        Some(&keys.find(|learned| learned.control == *control)?.key)
    }

    pub fn find_control_of_key(&self, key: &str) -> Option<&Control> {
        let mut keys = self.keys.iter();
        Some(&keys.find(|learned| learned.key == key)?.control)
    }

    pub fn list_controls_of_event(&self, event: &MidiEventSpec) -> Vec<Control> {
        let controls = self.list_controls().into_iter();
        controls
            .filter(|learned| learned.events.iter().any(|e| e.is_same_button(event)))
            .map(|learned| learned.control)
            .collect()
    }

    /// Lets the event press this control and nothing else.
    pub fn learn_event(&mut self, control: Control, event: MidiEventSpec) {
        let pairs = self.tremulants.values_mut();
        let pairs = pairs.chain(self.console_stops.values_mut());
        let pairs = pairs.chain(self.console_couplers.values_mut());
        for pair in pairs.chain(self.console_switches.values_mut()) {
            let is_event = |other: &mut MidiEventSpec| other.is_same_button(&event);
            pair.enable_event.take_if(is_event);
            if pair.disable_event.take_if(is_event).is_some() {
                pair.only_enables = true;
            }
        }
        self.buttons
            .retain(|(_, other)| !other.is_same_button(&event));
        self.console_combinations
            .retain(|_, other| !other.is_same_button(&event));

        self.clear_events(&control);
        // The same event for both switches to the other state
        let pair = SwitchEvents {
            enable_event: Some(event.clone()),
            disable_event: Some(event.clone()),
            only_enables: false,
        };
        match control {
            Control::Tremulant { id } => {
                self.tremulants.insert(id, pair);
            }
            Control::Button { button } => self.learn_button(button, event),
            Control::Console { target, id } => self.learn_console(&target, &id, event, true),
        }
    }

    /// Lets the key press this control and nothing else.
    pub fn learn_key(&mut self, control: Control, key: &str) {
        self.clear_key(&control);
        self.keys.retain(|learned| learned.key != key);
        let key = key.to_string();
        self.keys.push(LearnedKey { control, key });
    }

    pub fn clear_events(&mut self, control: &Control) {
        match control {
            Control::Tremulant { id } => self.clear_tremulant(id),
            Control::Button { button } => self.clear_button(button),
            Control::Console { target, id } => self.clear_console(target, id),
        }
    }

    pub fn clear_key(&mut self, control: &Control) {
        self.keys.retain(|learned| learned.control != *control);
    }

    /// Checks incoming MIDI against the map and returns a list of actions to take.
    pub fn check_event(&self, incoming: &MidiEventSpec) -> Vec<ControlAction> {
        let mut actions = Vec::new();

        // Check Tremulants
        for (trem_id, control) in &self.tremulants {
            if control.is_toggled_by(incoming) {
                actions.push(ControlAction::Toggle(Control::Tremulant {
                    id: trem_id.clone(),
                }));
                continue;
            }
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
                actions.push(ControlAction::PressButton(button.clone()));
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
    fn keys_of_unknown_controls_do_not_spoil_the_others() {
        let saved = r#"{"keys": [
            {"control": {"kind": "stop_channel", "index": 2, "channel": 0}, "key": "K"},
            {"control": {"kind": "tremulant", "id": "001"}, "key": "Q"}
        ]}"#;
        let map: MidiControlMap = serde_json::from_str(saved).unwrap();
        let keys: Vec<&str> = map.keys.iter().map(|k| k.key.as_str()).collect();
        assert_eq!(keys, ["Q"]);
    }

    #[test]
    fn an_event_keeps_its_meaning_when_the_other_one_is_taken() {
        let mut map = MidiControlMap::default();
        map.learn_console(&ConsoleTargetKind::Stop, "007", note(20, false), true);
        map.learn_console(&ConsoleTargetKind::Stop, "007", note(21, false), false);
        let coupler = Control::Console {
            target: ConsoleTargetKind::Coupler,
            id: "001".to_string(),
        };
        map.learn_event(coupler, note(21, false));
        let saved = serde_json::to_string(&map).unwrap();
        let map: MidiControlMap = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            map.check_console_event(&note(20, false)),
            [ControlAction::ConsoleStop {
                id: "007".into(),
                active: Some(true)
            }]
        );
    }

    #[test]
    fn console_bindings_switch_toggle_and_trigger() {
        let mut map = MidiControlMap::default();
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
