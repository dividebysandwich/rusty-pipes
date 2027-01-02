//! What the graphical console does, apart from drawing it.

use crate::shared::api::{Console, Control, Item, PanelSwitch, PanelTarget, Tremulant};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// What the panels need from the state of the console.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelState {
    stops: HashSet<usize>,
    couplers: HashSet<usize>,
    switches: HashSet<usize>,
    tremulants: HashSet<String>,
    pub armed: bool,
    /// Keys that are held anywhere, as manual and note.
    pub held: HashSet<(usize, u8)>,
    enclosures: HashMap<usize, f64>,
}

impl PanelState {
    /// `tremulants` are all of the organ, as the manuals don't list each of them.
    pub fn of(console: &Console, tremulants: &[Tremulant]) -> Self {
        let mut state = Self {
            armed: console.capture_armed,
            ..Default::default()
        };
        state.switches.extend(&console.engaged_switches);
        for manual in &console.manuals {
            state
                .stops
                .extend(manual.stops.iter().filter(|s| s.active).map(|s| s.index));
            state
                .couplers
                .extend(manual.couplers.iter().filter(|c| c.active).map(|c| c.index));
            state.tremulants.extend(
                manual
                    .tremulants
                    .iter()
                    .filter(|t| t.active)
                    .map(|t| t.id.clone()),
            );
            state
                .held
                .extend(manual.held_keys.iter().map(|note| (manual.index, *note)));
        }
        state
            .tremulants
            .extend(tremulants.iter().filter(|t| t.active).map(|t| t.id.clone()));
        state
            .enclosures
            .extend(console.enclosures.iter().map(|e| (e.index, e.position)));
        state
    }

    fn has(&self, element: &PanelSwitch) -> bool {
        match element {
            PanelSwitch::Stop(index) => self.stops.contains(index),
            PanelSwitch::Coupler(index) => self.couplers.contains(index),
            PanelSwitch::Switch(index) => self.switches.contains(index),
            PanelSwitch::Tremulant(id) => self.tremulants.contains(id),
        }
    }

    /// A button is on when everything that it switches is on.
    pub fn is_on(&self, target: &PanelTarget) -> bool {
        match target {
            PanelTarget::Elements { elements } => {
                !elements.is_empty() && elements.iter().all(|e| self.has(e))
            }
            PanelTarget::Set => self.armed,
            PanelTarget::Fixed { on } => *on,
            PanelTarget::Combination { .. } | PanelTarget::Cancel | PanelTarget::Unknown => false,
        }
    }

    /// From 0 (closed) to 1.
    pub fn position(&self, enclosure: Option<usize>) -> f64 {
        enclosure
            .and_then(|index| self.enclosures.get(&index))
            .copied()
            .unwrap_or(0.0)
    }

    /// What a tap on a button asks of the console.
    pub fn actions(&self, target: &PanelTarget) -> Vec<Value> {
        match target {
            PanelTarget::Elements { elements } => {
                let on = !self.is_on(target);
                let action = |element: &PanelSwitch| match element {
                    PanelSwitch::Stop(index) => {
                        Some(json!({ "action": "set_stop", "index": index, "on": on }))
                    }
                    PanelSwitch::Coupler(index) => {
                        Some(json!({ "action": "set_coupler", "index": index, "on": on }))
                    }
                    PanelSwitch::Switch(index) => {
                        Some(json!({ "action": "set_switch", "index": index, "on": on }))
                    }
                    // Tremulants can only be toggled.
                    PanelSwitch::Tremulant(id) => (self.tremulants.contains(id) != on)
                        .then(|| json!({ "action": "toggle_tremulant", "id": id })),
                };
                elements.iter().filter_map(action).collect()
            }
            PanelTarget::Combination { index } => {
                vec![json!({ "action": "combination", "index": index })]
            }
            PanelTarget::Set => vec![json!({ "action": "set_capture", "on": !self.armed })],
            PanelTarget::Cancel => vec![json!({ "action": "cancel" })],
            PanelTarget::Fixed { .. } | PanelTarget::Unknown => Vec::new(),
        }
    }
}

/// What a MIDI event or key can be learned for, with its name.
pub type Learnable = (Control, String);

/// `target` is the name that the server has for this kind of item.
pub fn to_learnable(target: &str, item: &Item) -> Learnable {
    let control = Control::Console {
        target: target.to_string(),
        id: item.id.clone(),
    };
    (control, item.name.clone())
}

/// The stop, coupler or combination of a button, if it stands for a single one.
pub fn find_learnable(console: &Console, target: &PanelTarget) -> Option<Learnable> {
    let manuals = || console.manuals.iter();
    let find = |kind, mut items: Box<dyn Iterator<Item = &Item> + '_>, index: usize| {
        items
            .find(|item| item.index == index)
            .map(|item| to_learnable(kind, item))
    };
    match target {
        PanelTarget::Combination { index } => {
            let combinations = console
                .generals
                .iter()
                .chain(manuals().flat_map(|m| &m.divisionals));
            find("combination", Box::new(combinations), *index)
        }
        PanelTarget::Elements { elements } => match elements.as_slice() {
            [PanelSwitch::Stop(index)] => {
                find("stop", Box::new(manuals().flat_map(|m| &m.stops)), *index)
            }
            [PanelSwitch::Coupler(index)] => find(
                "coupler",
                Box::new(manuals().flat_map(|m| &m.couplers)),
                *index,
            ),
            _ => None,
        },
        _ => None,
    }
}

/// A key of a manual: its index and the MIDI note.
pub type Key = (usize, u8);

/// The fingers (or the mouse) on the keys of a panel. Each holds one key
/// and can slide to the next.
#[derive(Default)]
pub struct Fingers {
    keys: HashMap<i32, Key>,
}

/// What a movement of a finger does to the organ.
#[derive(Debug, Default, PartialEq)]
pub struct KeyChange {
    pub released: Option<Key>,
    pub pressed: Option<Key>,
}

impl Fingers {
    pub fn is_down(&self, finger: i32) -> bool {
        self.keys.contains_key(&finger)
    }

    pub fn fingers(&self) -> Vec<i32> {
        self.keys.keys().copied().collect()
    }

    pub fn held(&self) -> HashSet<Key> {
        self.keys.values().copied().collect()
    }

    /// Puts a finger on a key, or lifts it. Only the first finger on a key
    /// presses it, and only the last one releases it.
    pub fn place(&mut self, finger: i32, key: Option<Key>) -> KeyChange {
        let previous = self.keys.get(&finger).copied();
        if key == previous {
            return KeyChange::default();
        }
        let is_held = |keys: &HashMap<i32, Key>, key: Key| keys.values().any(|other| *other == key);
        let pressed = key.filter(|key| !is_held(&self.keys, *key));
        match key {
            Some(key) => self.keys.insert(finger, key),
            None => self.keys.remove(&finger),
        };
        let released = previous.filter(|previous| !is_held(&self.keys, *previous));
        KeyChange { released, pressed }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::api::Manual;

    fn item(index: usize, active: bool) -> Item {
        Item {
            index,
            id: format!("id {index}"),
            name: format!("item {index}"),
            short_name: None,
            column: None,
            is_key_noise: false,
            active,
            is_played: false,
            binding: None,
        }
    }

    fn organ() -> Console {
        Console {
            available: true,
            manuals: vec![Manual {
                index: 0,
                id: "1".to_string(),
                name: "Great".to_string(),
                short_name: "Great".to_string(),
                is_pedal: false,
                is_added: false,
                picked_stops: vec![],
                first_note: 36,
                key_count: 61,
                channel: Some(0),
                keyboard: None,
                stops: vec![item(1, true), item(2, false)],
                couplers: vec![item(1, false)],
                tremulants: Vec::new(),
                divisionals: vec![item(7, false)],
                held_keys: vec![60],
            }],
            generals: vec![item(3, false)],
            engaged_switches: vec![5],
            ..Default::default()
        }
    }

    fn state(tremulant_on: bool) -> PanelState {
        let tremulants = [Tremulant {
            id: "trem".to_string(),
            name: "Tremulant".to_string(),
            active: tremulant_on,
        }];
        PanelState::of(&organ(), &tremulants)
    }

    fn elements(list: &[PanelSwitch]) -> PanelTarget {
        PanelTarget::Elements {
            elements: list.to_vec(),
        }
    }

    #[test]
    fn a_button_is_on_when_everything_that_it_switches_is_on() {
        let state = state(false);
        assert!(state.is_on(&elements(&[PanelSwitch::Stop(1)])));
        assert!(!state.is_on(&elements(&[PanelSwitch::Stop(1), PanelSwitch::Stop(2)])));
        assert!(!state.is_on(&elements(&[PanelSwitch::Coupler(1)])));
        assert!(state.is_on(&elements(&[PanelSwitch::Switch(5)])));
        assert!(!state.is_on(&elements(&[])));
        assert!(state.held.contains(&(0, 60)));
    }

    #[test]
    fn a_button_that_is_partly_on_switches_everything_on() {
        let target = elements(&[
            PanelSwitch::Stop(1),
            PanelSwitch::Coupler(1),
            PanelSwitch::Tremulant("trem".to_string()),
            PanelSwitch::Switch(4),
        ]);
        assert_eq!(
            state(true).actions(&target),
            vec![
                json!({ "action": "set_stop", "index": 1, "on": true }),
                json!({ "action": "set_coupler", "index": 1, "on": true }),
                json!({ "action": "set_switch", "index": 4, "on": true }),
            ]
        );
    }

    #[test]
    fn a_button_that_is_on_switches_everything_off() {
        let target = elements(&[
            PanelSwitch::Stop(1),
            PanelSwitch::Tremulant("trem".to_string()),
        ]);
        assert_eq!(
            state(true).actions(&target),
            vec![
                json!({ "action": "set_stop", "index": 1, "on": false }),
                json!({ "action": "toggle_tremulant", "id": "trem" })
            ]
        );
    }

    #[test]
    fn something_can_be_learned_for_combinations_and_buttons_with_one_stop_or_coupler() {
        let organ = organ();
        let learnable = |target: &PanelTarget| find_learnable(&organ, target);
        let console = |target: &str, id: &str| Control::Console {
            target: target.to_string(),
            id: id.to_string(),
        };
        assert_eq!(
            learnable(&PanelTarget::Combination { index: 7 }).map(|(_, name)| name),
            Some("item 7".to_string())
        );
        assert_eq!(
            learnable(&PanelTarget::Combination { index: 3 }).map(|(control, _)| control),
            Some(console("combination", "id 3"))
        );
        assert_eq!(
            learnable(&elements(&[PanelSwitch::Coupler(1)])).map(|(control, _)| control),
            Some(console("coupler", "id 1"))
        );
        assert_eq!(
            learnable(&elements(&[PanelSwitch::Stop(1), PanelSwitch::Stop(2)])),
            None
        );
        assert_eq!(
            learnable(&elements(&[PanelSwitch::Tremulant("trem".to_string())])),
            None
        );
    }

    #[test]
    fn a_finger_slides_from_key_to_key() {
        let mut fingers = Fingers::default();
        assert_eq!(
            fingers.place(1, Some((0, 60))),
            KeyChange {
                released: None,
                pressed: Some((0, 60))
            }
        );
        assert_eq!(fingers.place(1, Some((0, 60))), KeyChange::default());
        assert_eq!(
            fingers.place(1, Some((0, 62))),
            KeyChange {
                released: Some((0, 60)),
                pressed: Some((0, 62))
            }
        );
        assert_eq!(
            fingers.place(1, None),
            KeyChange {
                released: Some((0, 62)),
                pressed: None
            }
        );
        assert!(!fingers.is_down(1));
    }

    #[test]
    fn a_key_under_two_fingers_sounds_once() {
        let mut fingers = Fingers::default();
        fingers.place(1, Some((0, 60)));
        assert_eq!(fingers.place(2, Some((0, 60))), KeyChange::default());
        assert_eq!(fingers.place(1, None), KeyChange::default());
        assert_eq!(fingers.held(), HashSet::from([(0, 60)]));
        assert_eq!(
            fingers.place(2, None),
            KeyChange {
                released: Some((0, 60)),
                pressed: None
            }
        );
    }

    #[test]
    fn panels_of_the_server_are_understood() {
        let panel: crate::shared::api::Panel = serde_json::from_value(json!({
            "name": "Console", "width": 800, "height": 600,
            "elements": [
                { "type": "fill", "rect": [0, 0, 800, 600], "color": [10, 20, 30] },
                { "type": "button", "name": "Principal", "rect": [1, 2, 3, 4], "on": 1, "off": null, "piston": false,
                  "hit": [1, 2, 3, 4], "radius": 0, "text": null,
                  "target": { "kind": "elements", "elements": [{ "stop": 3 }, { "tremulant": "t" }, { "switch": 9 }] } },
                { "type": "button", "name": "Set", "rect": [1, 2, 3, 4], "on": null, "off": null, "piston": true,
                  "hit": [1, 2, 3, 4], "radius": 5.5, "text": null, "target": { "kind": "set" } },
                { "type": "keyboard", "manual": 1, "keys": [
                    { "note": 36, "rect": [0, 0, 10, 40], "hit": [0, 0, 10, 40], "sharp": false, "on": null, "off": null } ] },
                { "type": "something new", "rect": [0, 0, 1, 1] }
            ]
        }))
        .unwrap();
        assert_eq!(panel.elements.len(), 5);
        let crate::shared::api::PanelElement::Button(button) = &panel.elements[1] else {
            panic!("not a button");
        };
        assert_eq!(
            button.target,
            elements(&[
                PanelSwitch::Stop(3),
                PanelSwitch::Tremulant("t".to_string()),
                PanelSwitch::Switch(9)
            ])
        );
        assert_eq!(panel.elements[4], crate::shared::api::PanelElement::Unknown);
    }
}
