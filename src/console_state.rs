//! Playing the organ through its own console.
//!
//! Keyboards and MIDI channels are assigned to the organ's manuals, and a key sounds
//! the engaged stops of that manual's divisions plus whatever the engaged
//! couplers add. This module holds that state and the key routing; it knows
//! nothing about audio or UI, which makes it easy to test.

use rust_i18n::t;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::{self, Sender};
use std::thread;

use crate::audio_outputs::{default_pair, pair_name};
use crate::midi_control::ConsoleTargetKind;
use crate::midi_keyboards::{AssignedInputs, KeyboardInput, MidiSource, PedalInput};
use crate::console_layout::ConsoleLayout;
use crate::organ::{
    CombinationKind, ConsoleElement, Coupler, CouplerKind, Division, Manual, Organ, PerspectiveSelection,
    Tremulant, drop_shared_word,
};
use crate::organ_knobs::list_stop_columns;
use crate::crescendo::{AddedPedal, Played, StepScale, find_played};
use crate::organ_switches::{set_member, turn_on, update_engaged};
use crate::switch_network::{CONTROL_MAX, Moving, NetworkState, SwitchNetwork};

/// How deep coupler chains without a filter are followed (manual -> coupler
/// -> manual -> ...).
const MAX_COUPLER_CHAIN: usize = 3;

/// A pipe of a stop starting or stopping, as decided by the router.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NoteChange {
    pub on: bool,
    pub stop_index: usize,
    pub note: u8,
    pub velocity: u8,
}

/// Something the user (or a MIDI binding, or a web client) does to the console.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ConsoleAction {
    SetStop { index: usize, on: bool },
    ToggleStop { index: usize },
    SetCoupler { index: usize, on: bool },
    ToggleCoupler { index: usize },
    ToggleTremulant { id: String },
    /// A switch of the console that isn't the knob of a stop, coupler or tremulant.
    SetSwitch {
        index: usize,
        on: bool,
    },
    /// Recalls a combination, or stores the current registration into it
    /// when capture is armed.
    Combination { index: usize },
    /// Arms or disarms capture ("Set").
    SetCapture { on: bool },
    /// Presses "Next" or "Previous" of the numbered combinations so many times.
    Step { by: i32 },
    /// Switches all stops, couplers and tremulants off.
    Cancel,
    SetEnclosure { index: usize, position: f32 },
    /// Plays a perspective on another pair of outputs, by the index of the pair.
    SetPerspectivePair {
        index: usize,
        pair: usize,
    },
    /// Takes effect the next time the organ is loaded.
    SetPerspectiveEnabled { index: usize, on: bool },
    /// `channel` is 0-15, or absent for "not assigned".
    SetManualChannel { index: usize, channel: Option<u8> },
    /// Waits for the next MIDI event and binds it to a stop, coupler or
    /// combination. `enable` selects the "on" or the "off" event; a stop or
    /// coupler with only an "on" event is toggled by it.
    Learn {
        target: ConsoleTargetKind,
        index: usize,
        #[serde(default = "default_true")]
        enable: bool,
    },
    /// Waits for a MIDI event or a key of the computer that switches a stop or coupler to the
    /// other state, or calls a combination. Nothing else uses it from then on.
    LearnToggle {
        target: ConsoleTargetKind,
        index: usize,
    },
    CancelLearn,
    /// Removes the MIDI events and the key of a stop, coupler or combination.
    ClearBinding {
        target: ConsoleTargetKind,
        index: usize,
    },
}

fn default_true() -> bool {
    true
}

/// The name of a device, with the channel or port number if it takes them to tell it from
/// the others in `all`.
fn describe_input<'a>(
    input: &KeyboardInput,
    all: impl Iterator<Item = &'a KeyboardInput>,
) -> String {
    let others = all.filter(|k| *k != input);
    let mut equal = others.filter(|k| k.device_name() == input.device_name());
    match equal.next() {
        Some(other) if other.port == input.port => {
            format!("{} ({})", input.device_name(), input.channel + 1)
        }
        Some(_) => input.port.clone(),
        None => input.device_name().to_string(),
    }
}

/// A MIDI-learn request that is waiting for its event.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LearnView {
    pub target: ConsoleTargetKind,
    pub index: usize,
    pub enable: bool,
    pub name: String,
}

impl LearnView {
    /// What the player has to do now.
    pub fn instruction(&self) -> String {
        match self.target {
            ConsoleTargetKind::Manual => t!("console.keyboard_waiting", name = self.name),
            ConsoleTargetKind::Enclosure => t!("console.pedal_waiting", name = self.name),
            _ => t!("console.learn_waiting", name = self.name),
        }
        .to_string()
    }
}

/// Per-organ console settings kept between sessions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ConsoleSettings {
    /// Show the console as the definition draws it instead of as lists.
    pub graphical: bool,
    /// Show the graphical console in a window of its own.
    pub separate_window: bool,
    /// Manual id -> MIDI channel (0-15), or none if the player doesn't want one.
    pub manual_channels: HashMap<String, Option<u8>>,
    /// Manual id -> the real keyboard that plays it.
    pub keyboards: HashMap<String, KeyboardInput>,
    /// Enclosure id -> the real pedal that moves it.
    pub pedals: HashMap<String, PedalInput>,
    /// IDs of the perspectives that aren't loaded.
    pub perspectives_left_out: Vec<String>,
    /// Perspective id -> index of the pair of outputs that the player has chosen.
    pub perspective_pairs: BTreeMap<String, usize>,
    pub engaged_stops: Vec<String>,
    pub engaged_couplers: Vec<String>,
    /// Switch id -> on. Missing if the organ has none or the file is from an older
    /// version, which saved the stops and couplers that follow switches instead.
    pub switches: Option<BTreeMap<String, bool>>,
    /// Enclosure id -> position (0 closed, 1 open).
    pub enclosures: HashMap<String, f32>,
    /// Combination id -> registration captured by the user.
    pub captured: HashMap<String, SavedRegistration>,
    /// Path of a MIDI file -> channel in the file -> id of the manual that plays it, or
    /// nothing for silence. Only what the user has chosen.
    pub midi_files: BTreeMap<String, BTreeMap<u8, Option<String>>>,
    #[serde(flatten)]
    pub layout: ConsoleLayout,
}

/// A registration in terms of ids, which survive reordering in the definition.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SavedRegistration {
    pub stops: Vec<String>,
    pub couplers: Vec<String>,
    pub tremulants: Vec<String>,
    /// See `ConsoleSettings::switches`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub switches: Option<BTreeMap<String, bool>>,
}

impl Default for ConsoleSettings {
    fn default() -> Self {
        Self {
            graphical: false,
            separate_window: false,
            manual_channels: HashMap::new(),
            keyboards: HashMap::new(),
            pedals: HashMap::new(),
            perspectives_left_out: Vec::new(),
            perspective_pairs: BTreeMap::new(),
            engaged_stops: Vec::new(),
            engaged_couplers: Vec::new(),
            switches: None,
            enclosures: HashMap::new(),
            captured: HashMap::new(),
            midi_files: BTreeMap::new(),
            layout: ConsoleLayout::default(),
        }
    }
}

impl ConsoleSettings {
    pub fn file_path(organ_id: &str) -> PathBuf {
        let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")
            .expect("Could not get configuration file path");
        config_path
            .parent()
            .expect("Could not get config parent")
            .join(format!("{}.console.json", organ_id))
    }

    /// Returns the defaults if nothing was saved yet or the file is damaged.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    /// Replaces the file in one step, so that it is never half written.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let temp_path = path.with_extension("json.tmp");
        fs::write(&temp_path, serde_json::to_string_pretty(self)?)?;
        fs::rename(&temp_path, path)?;
        Ok(())
    }

    /// Saves without waiting for the disk. One thread writes them all: several at once would
    /// use the same temporary file, and an older state could replace a newer one.
    pub fn save_later(self, path: PathBuf) {
        static QUEUE: LazyLock<Sender<(PathBuf, ConsoleSettings)>> = LazyLock::new(|| {
            let (tx, rx) = mpsc::channel::<(PathBuf, ConsoleSettings)>();
            thread::spawn(move || {
                while let Ok((path, settings)) = rx.recv() {
                    // Only the newest state of each organ matters
                    let mut newest = HashMap::from([(path, settings)]);
                    newest.extend(rx.try_iter());
                    for (path, settings) in newest {
                        if let Err(e) = settings.save(&path) {
                            log::error!("Failed to save console settings to {:?}: {}", path, e);
                        }
                    }
                }
            });
            tx
        });
        let _ = QUEUE.send((path, self));
    }

    /// The perspectives to load for this organ.
    pub fn perspective_selection(&self) -> PerspectiveSelection {
        PerspectiveSelection::Without(self.perspectives_left_out.clone())
    }
}

/// How hard the keys of the web page are pressed.
const CLIENT_VELOCITY: u8 = 100;

/// State of the console while an organ is loaded.
#[derive(Debug, Clone, Default)]
pub struct ConsoleState {
    /// What the crescendo pedals of the player add to the drawn stops.
    played: Played,
    /// What is on, including what follows switches.
    pub engaged_stops: BTreeSet<usize>,
    pub engaged_couplers: BTreeSet<usize>,
    pub engaged_switches: BTreeSet<usize>,
    /// The values of the controls of `Organ::switch_network`.
    pub control_values: Vec<f32>,
    /// The controls that are on their way, e.g. one that delays a switch.
    moving: Moving,
    /// The positions of the sliders that the levels of the ranks were last set for.
    voiced_positions: Vec<f32>,
    /// How far the sliders have moved each of `Voicing::pitches` from where it
    /// is at rest, in steps of the control.
    pub pitch_offsets: Vec<f32>,
    /// The same for `Voicing::tones`.
    pub tone_offsets: Vec<f32>,
    /// 0.0 = closed, 1.0 = open, per enclosure.
    pub enclosure_positions: Vec<f32>,
    /// The boxes of each manual.
    boxes: Vec<BTreeSet<usize>>,
    /// The column of each stop on the console, among those of its manual.
    columns: Vec<Option<u16>>,
    /// The real pedals assigned to the enclosures.
    pub pedals: Vec<Option<PedalInput>>,
    /// The pairs of outputs that the player has chosen for the perspectives.
    perspective_pairs: Vec<Option<usize>>,
    /// How many pairs of outputs there are.
    pub output_pair_count: usize,
    /// Perspectives wanted at the next load (may differ from what is loaded).
    pub perspectives_enabled: Vec<bool>,
    /// MIDI channel per manual.
    pub manual_channels: Vec<Option<u8>>,
    /// The real keyboard assigned to each manual.
    pub keyboards: Vec<Option<KeyboardInput>>,
    /// Keys held per manual (note -> velocity).
    held: Vec<BTreeMap<u8, u8>>,
    /// The same for those that a MIDI file holds, which don't release the others.
    held_by_file: Vec<BTreeMap<u8, u8>>,
    /// The keys (manual, note) that web clients hold, with the numbers of the clients.
    held_by_clients: BTreeMap<(usize, u8), BTreeSet<u64>>,
    /// What the router has told the audio engine to sound.
    sounding: BTreeSet<(usize, u8)>,
    /// The keys that the divisions are played with, couplers included, as the
    /// switches of the console were last told (division, note).
    division_keys: BTreeSet<(usize, u8)>,
    /// Registrations the user stored into combinations.
    pub captured: HashMap<String, Vec<(ConsoleElement, bool)>>,
    /// Those of combinations that the definition doesn't have (any more). They
    /// are only kept for the file.
    unknown_captures: HashMap<String, SavedRegistration>,
    /// See `ConsoleSettings::midi_files`.
    pub midi_files: BTreeMap<String, BTreeMap<u8, Option<String>>>,
    /// The added manuals are also in the organ, see `Organ::with_additions`.
    pub layout: ConsoleLayout,
    /// Whether the switches come from the file, not from what followed them.
    pub has_saved_switches: bool,
    pub capture_armed: bool,
}

/// A full registration, used by combinations and presets.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Registration {
    pub stops: BTreeSet<usize>,
    pub couplers: BTreeSet<usize>,
    pub tremulants: BTreeSet<String>,
    pub switches: BTreeSet<usize>,
}

/// The swell boxes of each manual. Those of an added one belong to the others.
fn list_boxes(organ: &Organ) -> Vec<BTreeSet<usize>> {
    let boxes_of = |manual: &Manual| match manual.is_added {
        true => BTreeSet::new(),
        false => organ.list_all_boxes_of(manual),
    };
    organ.manuals.iter().map(boxes_of).collect()
}

fn find_free_channel(channels: &[Option<u8>]) -> Option<u8> {
    (0..16).find(|free| !channels.contains(&Some(*free)))
}

impl ConsoleState {
    /// Initial state for an organ: the definition's defaults overlaid with
    /// what was saved for it.
    pub fn new(organ: &Organ, settings: &ConsoleSettings) -> Self {
        let mut state = Self {
            enclosure_positions: vec![1.0; organ.enclosures.len()],
            boxes: list_boxes(organ),
            columns: list_stop_columns(organ),
            pedals: vec![None; organ.enclosures.len()],
            perspective_pairs: vec![None; organ.perspectives.len()],
            output_pair_count: 1,
            perspectives_enabled: organ.perspectives.iter().map(|p| p.loaded).collect(),
            manual_channels: vec![None; organ.manuals.len()],
            held: vec![BTreeMap::new(); organ.manuals.len()],
            held_by_file: vec![BTreeMap::new(); organ.manuals.len()],
            held_by_clients: BTreeMap::new(),
            ..Default::default()
        };

        // Channels: saved assignment, else the definition's hint, else the
        // first free channel in manual order.
        let mut used: BTreeSet<u8> = BTreeSet::new();
        for (i, manual) in organ.manuals.iter().enumerate() {
            let saved = settings.manual_channels.get(&manual.id).copied();
            let wanted = saved
                .unwrap_or(manual.midi_channel_hint)
                .filter(|c| *c < 16 && !used.contains(c));
            state.manual_channels[i] = wanted;
            used.extend(wanted);
        }
        for (i, manual) in organ.manuals.iter().enumerate() {
            let has_none = settings.manual_channels.get(&manual.id) == Some(&None);
            if state.manual_channels[i].is_none() && !has_none {
                state.manual_channels[i] = find_free_channel(&state.manual_channels);
            }
        }

        let keyboards = organ.manuals.iter();
        let keyboards = keyboards.map(|m| settings.keyboards.get(&m.id).cloned());
        state.keyboards = keyboards.collect();

        // Registration: saved one if there is any, else the defaults.
        let has_saved = !settings.engaged_stops.is_empty()
            || !settings.engaged_couplers.is_empty()
            || settings.switches.is_some();
        for (i, stop) in organ.stops.iter().enumerate() {
            let on = if has_saved {
                stop.default_engaged || settings.engaged_stops.contains(&stop.id_str)
            } else {
                stop.default_engaged
            };
            if on {
                state.engaged_stops.insert(i);
            }
        }
        for (i, coupler) in organ.couplers.iter().enumerate() {
            let on = if has_saved {
                settings.engaged_couplers.contains(&coupler.id)
            } else {
                coupler.default_engaged
            };
            if on {
                state.engaged_couplers.insert(i);
            }
        }
        state.has_saved_switches = settings.switches.is_some();
        let switches = organ.switches.iter().enumerate();
        let on_by_default = switches.filter(|(_, s)| s.default_engaged);
        state.engaged_switches = on_by_default.map(|(i, _)| i).collect();
        if let Some(network) = &organ.switch_network {
            state.control_values = network.start(&mut state.engaged_switches);
        }
        if has_saved {
            let saved = SavedRegistration {
                stops: settings.engaged_stops.clone(),
                couplers: settings.engaged_couplers.clone(),
                tremulants: Vec::new(),
                switches: settings.switches.clone(),
            };
            let switches = saved.find_switches(organ, &state.engaged_switches);
            if organ.switch_network.is_some() && !state.has_saved_switches {
                // An older version saved what was drawn: the knobs are turned again
                state.turn_switches(organ, &switches, &BTreeSet::new());
            } else {
                state.restore_switches(organ, switches);
            }
            if !state.has_saved_switches && organ.switch_network.is_none() {
                // What was on also needs the switches that older versions ignored
                let stops = organ
                    .stops
                    .iter()
                    .filter(|s| saved.stops.contains(&s.id_str));
                let stops = stops.filter_map(|s| s.follows.as_ref());
                let couplers = organ.couplers.iter();
                let couplers = couplers.filter(|c| saved.couplers.contains(&c.id));
                for logic in stops.chain(couplers.filter_map(|c| c.follows.as_ref())) {
                    turn_on(&organ.switches, logic, &mut state.engaged_switches);
                }
            }
        }
        state.follow_switches(organ);
        for (i, enclosure) in organ.enclosures.iter().enumerate() {
            state.pedals[i] = settings.pedals.get(&enclosure.id).cloned();
            if organ.is_crescendo(enclosure) {
                // It starts closed, so that it doesn't play unexpectedly
                state.enclosure_positions[i] = 0.0;
                state.move_control(organ, i);
            } else if let Some(position) = settings.enclosures.get(&enclosure.id) {
                state.enclosure_positions[i] = position.clamp(0.0, 1.0);
                state.move_control(organ, i);
            }
        }
        // What was on its way when the organ was closed has long arrived
        state.advance(organ, None);
        state.follow_controls(organ);
        state.follow_switches(organ);
        for (i, perspective) in organ.perspectives.iter().enumerate() {
            state.perspective_pairs[i] = settings.perspective_pairs.get(&perspective.id).copied();
        }
        let ids: Vec<&str> = organ.perspectives.iter().map(|p| p.id.as_str()).collect();
        state.perspectives_enabled = settings.perspective_selection().resolve(&ids);
        state.midi_files = settings.midi_files.clone();
        state.layout = settings.layout.clone();
        for (id, saved) in &settings.captured {
            if let Some(combination) = organ.combinations.iter().find(|c| c.id == *id) {
                let elements = registration_elements(organ, &combination.kind, saved);
                state.captured.insert(id.clone(), elements);
            } else {
                state.unknown_captures.insert(id.clone(), saved.clone());
            }
        }
        state
    }

    /// Lets the switches of the console turn off what these crescendos of the organ play, before
    /// the player's steps replace those of the organ or the other way round. Returns the knobs
    /// that the player has drawn, for `open_crescendos`.
    pub fn close_crescendos(&mut self, organ: &Organ, pedals: &[usize]) -> Vec<usize> {
        let Some(network) = &organ.switch_network else {
            return Vec::new();
        };
        let mut state = NetworkState {
            engaged: &mut self.engaged_switches,
            values: &mut self.control_values,
            moving: &mut self.moving,
        };
        close_crescendos(organ, network, &mut state, pedals)
    }

    /// Moves them back to where their pedals are.
    pub fn open_crescendos(&mut self, organ: &Organ, pedals: &[usize], drawn: &[usize]) {
        for &index in pedals {
            self.move_control(organ, index);
        }
        self.advance(organ, None);
        for &switch in drawn {
            self.set_switch(organ, switch, true);
        }
        self.follow_switches(organ);
    }

    /// The switches that are on without the crescendos of the organ, which start closed the next
    /// time.
    fn list_lasting_switches(&self, organ: &Organ) -> BTreeSet<usize> {
        let mut engaged = self.engaged_switches.clone();
        let Some(network) = &organ.switch_network else {
            return engaged;
        };
        let pedals = organ.enclosures.iter().zip(&self.enclosure_positions);
        let open = pedals.enumerate().filter(|(_, (pedal, position))| {
            **position > 0.0 && organ.find_crescendo(&pedal.id).is_some()
        });
        let open: Vec<usize> = open.map(|(index, _)| index).collect();
        if !open.is_empty() {
            let mut state = NetworkState {
                engaged: &mut engaged,
                values: &mut self.control_values.clone(),
                moving: &mut self.moving.clone(),
            };
            for switch in close_crescendos(organ, network, &mut state, &open) {
                network.set_switch(&mut state, switch, true);
            }
        }
        engaged
    }

    /// Some organs have a switch that lets their crescendo act.
    fn is_crescendo_enabled(&self, organ: &Organ, pedal: &AddedPedal) -> bool {
        let enclosure = organ.enclosures.iter().find(|e| e.id == pedal.id);
        let control = enclosure.and_then(|e| e.control);
        let (Some(network), Some(control)) = (&organ.switch_network, control) else {
            return true;
        };
        network.is_crescendo_enabled(control, &self.engaged_switches)
    }

    /// Plays the steps of the player at the positions of the crescendo pedals. Returns whether
    /// that plays something else than before.
    pub fn move_crescendos(&mut self, organ: &Organ) -> bool {
        let changed = self.layout.changed_crescendos.iter();
        let changed = changed.filter(|pedal| self.is_crescendo_enabled(organ, pedal));
        let pedals = self.layout.added_pedals.iter().chain(changed);
        let played = find_played(organ, pedals, &self.enclosure_positions);
        let is_changed = played != self.played;
        self.played = played;
        is_changed
    }

    /// The same together with what the switches of the organ play for its own crescendos.
    fn find_played_by_all(&self, organ: &Organ) -> Played {
        let is_own = |pedal: &&AddedPedal| {
            let mut changed = self.layout.changed_crescendos.iter();
            !changed.any(|other| other.id == pedal.id) && self.is_crescendo_enabled(organ, pedal)
        };
        let own = organ.crescendos.iter().filter(is_own);
        let own = find_played(organ, own, &self.enclosure_positions);
        Played {
            stops: &own.stops | &self.played.stops,
            couplers: &own.couplers | &self.played.couplers,
        }
    }

    /// Finds everything again after manuals or pedals were added to the organ or removed. No key
    /// may be held then.
    pub fn move_to(&mut self, old: &Organ, new: &Organ) {
        let stops = new.stops.iter().enumerate();
        let stops: HashMap<&str, usize> = stops.map(|(i, s)| (s.id_str.as_str(), i)).collect();
        let find_stop = |index: &usize| {
            let stop = old.stops.get(*index)?;
            stops.get(stop.id_str.as_str()).copied()
        };
        self.engaged_stops = self.engaged_stops.iter().filter_map(find_stop).collect();
        for (id, elements) in &mut self.captured {
            if let Some(combination) = new.combinations.iter().find(|c| c.id == *id) {
                let saved = saved_registration(old, elements);
                *elements = registration_elements(new, &combination.kind, &saved);
            }
        }
        let places: Vec<Option<usize>> = new
            .manuals
            .iter()
            .map(|manual| old.manuals.iter().position(|other| other.id == manual.id))
            .collect();
        let channels = places.iter().map(|place| self.manual_channels[(*place)?]);
        let mut channels: Vec<Option<u8>> = channels.collect();
        // Only the new ones get a channel: the player may have left the others without one
        for index in (0..places.len()).filter(|index| places[*index].is_none()) {
            channels[index] = find_free_channel(&channels);
        }
        self.manual_channels = channels;
        let keyboards = places.iter().map(|place| self.keyboards[(*place)?].clone());
        self.keyboards = keyboards.collect();
        self.held = vec![BTreeMap::new(); places.len()];
        self.held_by_file = self.held.clone();
        let find_pedal = |id: &str| old.enclosures.iter().position(|other| other.id == id);
        let places = new.enclosures.iter().map(|pedal| find_pedal(&pedal.id));
        let places: Vec<Option<usize>> = places.collect();
        let positions = places.iter().map(|place| place.map(|i| self.enclosure_positions[i]));
        self.enclosure_positions = positions.map(Option::unwrap_or_default).collect();
        let pedals = places.iter().map(|place| self.pedals[(*place)?].clone());
        self.pedals = pedals.collect();
        self.boxes = list_boxes(new);
        self.columns = list_stop_columns(new);
    }

    /// Writes the parts worth keeping into `settings`.
    pub fn store(&self, organ: &Organ, settings: &mut ConsoleSettings) {
        settings.midi_files = self.midi_files.clone();
        settings.layout = self.layout.clone();
        settings.manual_channels = organ
            .manuals
            .iter()
            .zip(&self.manual_channels)
            .map(|(m, c)| (m.id.clone(), *c))
            .collect();
        let keyboards = organ.manuals.iter().zip(&self.keyboards);
        settings.keyboards = keyboards
            .filter_map(|(m, k)| Some((m.id.clone(), k.clone()?)))
            .collect();
        settings.engaged_stops = self
            .engaged_stops
            .iter()
            .filter_map(|&i| organ.stops.get(i))
            .filter(|s| !s.default_engaged && s.follows.is_none())
            .map(|s| s.id_str.clone())
            .collect();
        settings.engaged_couplers = self
            .engaged_couplers
            .iter()
            .filter_map(|&i| organ.couplers.get(i))
            .filter(|c| c.follows.is_none())
            .map(|c| c.id.clone())
            .collect();
        settings.switches = list_switch_states(organ, &self.list_lasting_switches(organ));
        let pedals = organ.enclosures.iter().zip(&self.pedals);
        settings.pedals = pedals
            .filter_map(|(e, pedal)| Some((e.id.clone(), pedal.clone()?)))
            .collect();
        settings.enclosures = organ
            .enclosures
            .iter()
            .zip(&self.enclosure_positions)
            .filter(|(e, _)| !organ.is_crescendo(e))
            .map(|(e, p)| (e.id.clone(), *p))
            .collect();
        settings.perspective_pairs = organ
            .perspectives
            .iter()
            .zip(&self.perspective_pairs)
            .filter_map(|(p, pair)| Some((p.id.clone(), (*pair)?)))
            .collect();
        settings.perspectives_left_out = organ
            .perspectives
            .iter()
            .zip(&self.perspectives_enabled)
            .filter(|(_, on)| !**on)
            .map(|(p, _)| p.id.clone())
            .collect();
        settings.captured = self
            .captured
            .iter()
            .map(|(id, elements)| (id.clone(), saved_registration(organ, elements)))
            .chain(self.unknown_captures.clone())
            .collect();
    }

    /// Turns a switch that the player operates. What follows the switches is
    /// brought up to date by `follow_switches`.
    pub fn set_switch(&mut self, organ: &Organ, index: usize, on: bool) {
        match &organ.switch_network {
            Some(network) => {
                let mut state = NetworkState {
                    engaged: &mut self.engaged_switches,
                    values: &mut self.control_values,
                    moving: &mut self.moving,
                };
                network.set_switch(&mut state, index, on);
            }
            None => set_member(&mut self.engaged_switches, index, on),
        }
    }

    /// Puts the switches into a state that they were in before, without
    /// anything acting on anything.
    pub fn restore_switches(&mut self, organ: &Organ, engaged: BTreeSet<usize>) {
        self.engaged_switches = engaged;
        if let Some(network) = &organ.switch_network {
            network.derive(&mut self.engaged_switches);
        }
    }

    /// Turns the switches that the player operates to the given states, one
    /// after the other, so that what they act on follows. Only those of `stored`
    /// are turned back if another one has turned them.
    pub fn turn_switches(
        &mut self,
        organ: &Organ,
        engaged: &BTreeSet<usize>,
        stored: &BTreeSet<usize>,
    ) {
        // Only those that are to change, as they can turn others of them
        let is_wanted = |index: &usize| {
            let on = engaged.contains(index);
            organ.switches[*index].is_operated() && on != self.engaged_switches.contains(index)
        };
        let wanted: Vec<usize> = (0..organ.switches.len()).filter(is_wanted).collect();
        for index in wanted {
            self.set_switch(organ, index, engaged.contains(&index));
        }
        // Not for ever, two of them could turn each other
        for _ in 0..3 {
            for &index in stored {
                let on = engaged.contains(&index);
                if on != self.engaged_switches.contains(&index) {
                    self.set_switch(organ, index, on);
                }
            }
        }
    }

    /// Tells the switches of the console that a pedal or slider has moved.
    pub fn move_control(&mut self, organ: &Organ, enclosure: usize) {
        let control = organ.enclosures.get(enclosure).and_then(|e| e.control);
        let position = self.enclosure_positions.get(enclosure);
        if let (Some(network), Some(control), Some(position)) =
            (&organ.switch_network, control, position)
        {
            let value = (position * CONTROL_MAX).round();
            let mut state = NetworkState {
                engaged: &mut self.engaged_switches,
                values: &mut self.control_values,
                moving: &mut self.moving,
            };
            network.set_control(&mut state, control, value);
        }
    }

    /// Whether something on the console is still on its way, so that
    /// `advance` has to be called.
    pub fn is_moving(&self) -> bool {
        !self.moving.is_empty()
    }

    /// Lets time pass for what takes some on the console, like a switch that
    /// follows another with a delay. `None` takes everything to where it
    /// comes to rest. Returns whether something is still on its way.
    pub fn advance(&mut self, organ: &Organ, ms: Option<f32>) -> bool {
        let Some(network) = &organ.switch_network else {
            return false;
        };
        let mut state = NetworkState {
            engaged: &mut self.engaged_switches,
            values: &mut self.control_values,
            moving: &mut self.moving,
        };
        match ms {
            Some(ms) => network.advance(&mut state, ms),
            None => {
                network.settle(&mut state);
                false
            }
        }
    }

    /// How far the valves of the wind are open that the console sets, each
    /// with its index in `WindModel::links`.
    pub fn wind_valves(&self, organ: &Organ) -> Vec<(usize, f32)> {
        use crate::wind::Valve;
        let links = organ.wind.iter().flat_map(|model| model.links.iter().enumerate());
        links
            .filter_map(|(index, link)| {
                let opening = match &link.valve {
                    Valve::Switch { switch, open_if_on } => {
                        let is_open = self.engaged_switches.contains(switch) == *open_if_on;
                        is_open as u8 as f32
                    }
                    Valve::Control { control } => {
                        let value = self.control_values.get(*control).copied();
                        value.map_or(1.0, |value| value / CONTROL_MAX)
                    }
                    Valve::Open | Valve::Bellows { .. } => return None,
                };
                Some((index, opening))
            })
            .collect()
    }

    /// Whether the pipes wait before they speak, as far as they have delays.
    pub fn delays_pipes(&self, organ: &Organ) -> bool {
        let switch = organ.voicing.delay_switch;
        organ.voicing.has_delays && switch.is_none_or(|s| self.engaged_switches.contains(&s))
    }

    /// Moves the pedals and sliders that the console has moved by itself, e.g.
    /// an indicator. Returns their indices.
    pub fn follow_controls(&mut self, organ: &Organ) -> Vec<usize> {
        let mut moved = Vec::new();
        for (index, enclosure) in organ.enclosures.iter().enumerate() {
            let value = enclosure.control.and_then(|c| self.control_values.get(c));
            let (Some(value), Some(position)) = (value, self.enclosure_positions.get_mut(index))
            else {
                continue;
            };
            // The position itself is finer than the steps of the control
            if (*position * CONTROL_MAX).round() != value.round() {
                *position = value / CONTROL_MAX;
                moved.push(index);
            }
        }
        moved.extend(self.voice(organ));
        self.follow_pitches(organ);
        moved
    }

    /// Takes over what the controls of the console do to the pitch and the
    /// tone of pipes. Apart from sliders, these can follow the keys.
    fn follow_pitches(&mut self, organ: &Organ) {
        let values = &self.control_values;
        let offset = |(control, rest): &(usize, f32)| values.get(*control).map_or(0.0, |v| v - rest);
        self.pitch_offsets = organ.voicing.pitches.iter().map(offset).collect();
        self.tone_offsets = organ.voicing.tones.iter().map(offset).collect();
    }

    /// Sets the levels of the ranks that sliders of the console set, if a slider
    /// has moved. Returns the indices of the enclosures that the levels are kept as.
    fn voice(&mut self, organ: &Organ) -> Vec<usize> {
        let voicing = &organ.voicing;
        let position = |index: &usize| self.enclosure_positions.get(*index).copied();
        let positions: Vec<f32> = voicing.sliders.iter().filter_map(position).collect();
        let is_used =
            !(voicing.levels.is_empty() && voicing.pitches.is_empty() && voicing.tones.is_empty());
        let network = organ.switch_network.as_ref();
        let Some(network) = network.filter(|_| is_used && positions != self.voiced_positions)
        else {
            return Vec::new();
        };
        // The levels only follow the sliders: what else acts on them while the
        // organ is played, like a tremulant, is taken care of elsewhere
        let controls = voicing.sliders.iter().zip(&positions);
        let controls: Vec<(usize, f32)> = controls
            .filter_map(|(index, position)| {
                Some((organ.enclosures[*index].control?, (position * CONTROL_MAX).round()))
            })
            .collect();
        let switches = organ.switches.iter().enumerate();
        let defaults = switches.filter(|(_, s)| s.default_engaged).map(|(i, _)| i);
        let defaults: BTreeSet<usize> = defaults.collect();
        let levels = network.evaluate_levels(&defaults, &voicing.tremulant_knobs, &controls);
        self.voiced_positions = positions;
        let mut changed = Vec::new();
        for level in &voicing.levels {
            let value = levels.get(level.control).copied().unwrap_or(level.full);
            let wanted = (value / level.full).clamp(0.0, 1.0);
            if let Some(position) = self.enclosure_positions.get_mut(level.enclosure) {
                if *position != wanted {
                    *position = wanted;
                    changed.push(level.enclosure);
                }
            }
        }
        changed
    }

    /// Brings everything that follows switches up to date.
    pub fn follow_switches(&mut self, organ: &Organ) {
        update_engaged(&organ.switches, &mut self.engaged_switches);
        for (i, stop) in organ.stops.iter().enumerate() {
            if let Some(logic) = &stop.follows {
                let on = logic.is_on(&self.engaged_switches);
                set_member(&mut self.engaged_stops, i, on);
            }
        }
        for (i, coupler) in organ.couplers.iter().enumerate() {
            if let Some(logic) = &coupler.follows {
                let on = logic.is_on(&self.engaged_switches);
                set_member(&mut self.engaged_couplers, i, on);
            }
        }
    }

    /// Turns on a tremulant that an older version saved without its switches.
    pub fn turn_on_tremulant(&mut self, organ: &Organ, id: &str) {
        let Some(tremulant) = organ.tremulants.get(id) else {
            return;
        };
        self.engaged_switches.extend(tremulant.knob);
        if let Some(logic) = &tremulant.follows {
            turn_on(&organ.switches, logic, &mut self.engaged_switches);
        }
    }

    /// Whether the player sees an element as on. That is the state of its knob,
    /// which can be on while the element is silent, e.g. without the blower.
    fn is_drawn(&self, knob: Option<usize>, engaged: bool) -> bool {
        knob.map_or(engaged, |switch| self.engaged_switches.contains(&switch))
    }

    pub fn is_stop_drawn(&self, organ: &Organ, index: usize) -> bool {
        let knob = organ.stops.get(index).and_then(|s| s.knob);
        self.is_drawn(knob, self.engaged_stops.contains(&index))
    }

    pub fn is_coupler_drawn(&self, organ: &Organ, index: usize) -> bool {
        let knob = organ.couplers.get(index).and_then(|c| c.knob);
        self.is_drawn(knob, self.engaged_couplers.contains(&index))
    }

    /// `active` are the tremulants that are on.
    pub fn is_tremulant_drawn(
        &self,
        organ: &Organ,
        id: &str,
        active: &BTreeSet<String>,
    ) -> bool {
        let knob = organ.tremulants.get(id).and_then(|t| t.knob);
        self.is_drawn(knob, active.contains(id))
    }

    /// Lets a real keyboard play this manual and no other one.
    pub fn assign_keyboard(&mut self, manual: usize, input: KeyboardInput) {
        if manual >= self.keyboards.len() {
            return;
        }
        for keyboard in &mut self.keyboards {
            keyboard.take_if(|k| *k == input);
        }
        self.keyboards[manual] = Some(input);
        self.separate_keyboard_channels();
    }

    /// Recordings tell the manuals of assigned keyboards by their channels, so each of them
    /// needs one of its own. The last ones are the least likely to be used by other devices.
    pub fn separate_keyboard_channels(&mut self) {
        for manual in 0..self.keyboards.len() {
            let current = self.manual_channels[manual];
            let users = self.manual_channels.iter().filter(|c| **c == current);
            let has_own = current.is_some() && users.count() == 1;
            if self.keyboards[manual].is_some() && !has_own {
                let is_free = |c: &u8| !self.manual_channels.contains(&Some(*c));
                self.manual_channels[manual] = (0..16).rev().find(is_free).or(current);
            }
        }
    }

    /// Lets a real pedal move this enclosure and no other one.
    pub fn assign_pedal(&mut self, enclosure: usize, input: PedalInput) {
        if enclosure >= self.pedals.len() {
            return;
        }
        for pedal in &mut self.pedals {
            pedal.take_if(|p| *p == input);
        }
        self.pedals[enclosure] = Some(input);
    }

    /// The enclosure that a controller is assigned to, or that the track of a file is for.
    pub fn find_enclosure(
        &self,
        organ: &Organ,
        controller: u8,
        source: &MidiSource,
    ) -> Option<usize> {
        if let Some(id) = &source.enclosure {
            return organ.enclosures.iter().position(|e| *e.id == **id);
        }
        let keyboard = source.keyboard.as_ref()?;
        let is_source = |p: &PedalInput| p.keyboard == *keyboard && p.controller == controller;
        self.pedals
            .iter()
            .position(|p| p.as_ref().is_some_and(is_source))
    }

    pub fn list_assigned_inputs(&self, organ: &Organ) -> AssignedInputs {
        let keyboards = self.keyboards.iter().zip(&self.manual_channels);
        let pedals = organ.enclosures.iter().zip(&self.pedals);
        AssignedInputs {
            keyboards: keyboards
                .filter_map(|(k, channel)| Some((k.clone()?, (*channel)?)))
                .collect(),
            pedals: pedals
                .filter_map(|(e, p)| Some((p.clone()?, e.id.as_str().into())))
                .collect(),
            learns_pedal_until: None,
        }
    }

    /// The ports of all assigned keyboards and pedals.
    pub fn ports_mut(&mut self) -> Vec<&mut String> {
        let keyboards = self.keyboards.iter_mut().flatten().map(|k| &mut k.port);
        let pedals = self
            .pedals
            .iter_mut()
            .flatten()
            .map(|p| &mut p.keyboard.port);
        keyboards.chain(pedals).collect()
    }

    pub fn describe_keyboard(&self, manual: usize) -> Option<String> {
        let input = self.keyboards.get(manual)?.as_ref()?;
        Some(describe_input(input, self.keyboards.iter().flatten()))
    }

    fn list_manuals_in(&self, enclosure: usize) -> Vec<usize> {
        let manuals = self.boxes.iter().enumerate();
        manuals
            .filter(|(_, boxes)| boxes.contains(&enclosure))
            .map(|(manual, _)| manual)
            .collect()
    }

    fn describe_crescendo(&self, organ: &Organ, id: &str) -> Option<CrescendoView> {
        let default = organ.find_crescendo(id);
        let layout = &self.layout;
        let mut own = layout.added_pedals.iter().chain(&layout.changed_crescendos);
        let own = own.find(|pedal| pedal.id == id);
        let pedal = own.or(default)?;
        let to_view = |steps_of: &dyn Fn(&str) -> Option<BTreeSet<u8>>, id: &String| {
            let steps = steps_of(id)?.into_iter().collect();
            let id = id.clone();
            Some(StepsView { id, steps })
        };
        // The organ may have lost some of them since
        let stops = organ.stops.iter().map(|s| &s.id_str);
        let stops = stops.filter_map(|id| to_view(&|id| pedal.stops.get(id).cloned(), id));
        let couplers = organ.couplers.iter().map(|c| &c.id);
        let couplers = couplers.filter_map(|id| to_view(&|id| pedal.couplers.get(id).cloned(), id));
        Some(CrescendoView {
            scale: pedal.scale.clone(),
            is_default: default.map(|_| own.is_none()),
            stops: stops.collect(),
            couplers: couplers.collect(),
        })
    }

    fn label_enclosure(&self, organ: &Organ, index: usize) -> String {
        let manuals = self.list_manuals_in(index);
        let is_shared = (0..organ.enclosures.len())
            .any(|other| other != index && self.list_manuals_in(other) == manuals);
        if manuals.is_empty() || is_shared {
            return organ.enclosures[index].name.clone();
        }
        let names: Vec<_> = manuals
            .iter()
            .map(|&manual| organ.manuals[manual].plain_name())
            .collect();
        format!("{}: {}", t!("gui.swell_pedal"), names.join(", "))
    }

    pub fn describe_pedal(&self, enclosure: usize) -> Option<String> {
        let input = self.pedals.get(enclosure)?.as_ref()?;
        let inputs = self.pedals.iter().flatten().map(|p| &p.keyboard);
        let name = describe_input(&input.keyboard, inputs);
        Some(format!("{}, CC {}", name, input.controller))
    }

    /// Manuals that a message is for: the one its keyboard is assigned to, else those
    /// that listen to its channel.
    pub fn manuals_for(&self, source: &MidiSource) -> Vec<usize> {
        let is_source = |k: &Option<KeyboardInput>| k.is_some() && *k == source.keyboard;
        match self.keyboards.iter().position(is_source) {
            Some(manual) => vec![manual],
            None => self.manuals_for_channel(source.channel),
        }
    }

    /// Manuals that listen to a MIDI channel.
    pub fn manuals_for_channel(&self, channel: u8) -> Vec<usize> {
        self.manual_channels
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == Some(channel))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn key_down(&mut self, manual: usize, note: u8, velocity: u8) {
        if let Some(keys) = self.held.get_mut(manual) {
            keys.insert(note, velocity.max(1));
        }
    }

    pub fn key_up(&mut self, manual: usize, note: u8) {
        if let Some(keys) = self.held.get_mut(manual) {
            keys.remove(&note);
        }
    }

    pub fn file_key_down(&mut self, manual: usize, note: u8, velocity: u8) {
        if let Some(keys) = self.held_by_file.get_mut(manual) {
            keys.insert(note, velocity.max(1));
        }
    }

    pub fn file_key_up(&mut self, manual: usize, note: u8) {
        if let Some(keys) = self.held_by_file.get_mut(manual) {
            keys.remove(&note);
        }
    }

    pub fn client_key_down(&mut self, client: u64, manual: usize, note: u8) {
        if manual < self.held.len() {
            self.held_by_clients
                .entry((manual, note))
                .or_default()
                .insert(client);
        }
    }

    pub fn client_key_up(&mut self, client: u64, manual: usize, note: u8) {
        if let Some(clients) = self.held_by_clients.get_mut(&(manual, note)) {
            clients.remove(&client);
            if clients.is_empty() {
                self.held_by_clients.remove(&(manual, note));
            }
        }
    }

    pub fn release_manual(&mut self, manual: usize) {
        if let Some(keys) = self.held.get_mut(manual) {
            keys.clear();
        }
    }

    pub fn release_all_keys(&mut self) {
        for keys in self.held.iter_mut().chain(&mut self.held_by_file) {
            keys.clear();
        }
        self.held_by_clients.clear();
    }

    pub fn held_keys(&self, manual: usize) -> impl Iterator<Item = u8> + '_ {
        self.all_keys(manual).into_keys()
    }

    fn all_keys(&self, manual: usize) -> BTreeMap<u8, u8> {
        let mut keys = self.held_by_file.get(manual).cloned().unwrap_or_default();
        let by_clients = self.held_by_clients.range((manual, 0)..=(manual, u8::MAX));
        keys.extend(by_clients.map(|((_, note), _)| (*note, CLIENT_VELOCITY)));
        keys.extend(self.held.get(manual).into_iter().flatten());
        keys
    }

    /// Every (stop, note) that should sound for the keys currently held, and
    /// the keys that reach each division.
    fn wanted(&self, organ: &Organ) -> (BTreeMap<(usize, u8), u8>, BTreeSet<(usize, u8)>) {
        let mut router = Router::new(self, organ);
        for manual in 0..self.held.len() {
            for (note, velocity) in self.all_keys(manual) {
                router.press(manual, note as i16, velocity);
            }
        }
        router.finish()
    }

    /// Compares what should sound with what does and returns the difference.
    /// A pipe reached both directly and through a coupler is started once
    /// and only released when nothing holds it any more.
    pub fn sync(&mut self, organ: &Organ) -> Vec<NoteChange> {
        self.move_crescendos(organ);
        let (mut wanted, keys) = self.wanted(organ);
        if !organ.key_switches.is_empty() && keys != self.division_keys {
            // Some consoles let other things follow the keys
            let changed: Vec<(usize, u8)> =
                keys.symmetric_difference(&self.division_keys).copied().collect();
            for key in changed {
                if let Some(&switch) = organ.key_switches.get(&key) {
                    self.set_switch(organ, switch, keys.contains(&key));
                }
            }
            self.division_keys = keys;
            let stops = self.engaged_stops.clone();
            self.follow_switches(organ);
            self.follow_pitches(organ);
            if self.engaged_stops != stops {
                wanted = self.wanted(organ).0;
            }
        }
        let mut changes = Vec::new();
        for &(stop_index, note) in &self.sounding {
            if !wanted.contains_key(&(stop_index, note)) {
                changes.push(NoteChange {
                    on: false,
                    stop_index,
                    note,
                    velocity: 0,
                });
            }
        }
        for (&(stop_index, note), &velocity) in &wanted {
            if !self.sounding.contains(&(stop_index, note)) {
                changes.push(NoteChange {
                    on: true,
                    stop_index,
                    note,
                    velocity,
                });
            }
        }
        self.sounding = wanted.into_keys().collect();
        changes
    }

    pub fn registration(&self, tremulants: &BTreeSet<String>) -> Registration {
        Registration {
            stops: self.engaged_stops.clone(),
            couplers: self.engaged_couplers.clone(),
            tremulants: tremulants.clone(),
            switches: self.engaged_switches.clone(),
        }
    }

    /// What a combination sets: the user's capture if there is one, else
    /// the registration from the definition.
    pub fn combination_elements(&self, organ: &Organ, index: usize) -> Vec<(ConsoleElement, bool)> {
        let Some(combination) = organ.combinations.get(index) else {
            return Vec::new();
        };
        self.captured
            .get(&combination.id)
            .cloned()
            .unwrap_or_else(|| combination.elements.clone())
    }

    /// Stores the current registration into a combination. A divisional
    /// only remembers the stops, couplers and tremulants of its own manual.
    pub fn capture(&mut self, organ: &Organ, index: usize, tremulants: &BTreeSet<String>) {
        let Some(combination) = organ.combinations.get(index) else {
            return;
        };
        let elements = self.list_states(organ, &combination.kind, tremulants);
        self.captured.insert(combination.id.clone(), elements);
    }

    /// What a combination of a kind would store now.
    fn list_states(
        &self,
        organ: &Organ,
        kind: &CombinationKind,
        tremulants: &BTreeSet<String>,
    ) -> Vec<(ConsoleElement, bool)> {
        list_elements(organ, kind)
            .into_iter()
            .map(|element| {
                let on = match &element {
                    ConsoleElement::Stop(i) => self.engaged_stops.contains(i),
                    ConsoleElement::Coupler(i) => self.engaged_couplers.contains(i),
                    ConsoleElement::Tremulant(id) => tremulants.contains(id),
                    ConsoleElement::Switch(i) => self.engaged_switches.contains(i),
                };
                (element, on)
            })
            .collect()
    }

    /// What a divisional stores.
    pub fn divisional_registration(
        &self,
        organ: &Organ,
        manual: usize,
        tremulants: &BTreeSet<String>,
    ) -> SavedRegistration {
        let kind = CombinationKind::Divisional(manual);
        saved_registration(organ, &self.list_states(organ, &kind, tremulants))
    }

    /// What a numbered combination stores, which is the same as for a general.
    pub fn current_registration(
        &self,
        organ: &Organ,
        tremulants: &BTreeSet<String>,
    ) -> SavedRegistration {
        let elements = self.list_states(organ, &CombinationKind::General, tremulants);
        saved_registration(organ, &elements)
    }

    /// Gain of an enclosure for its current position.
    pub fn enclosure_gain(&self, organ: &Organ, index: usize) -> f32 {
        let position = self.enclosure_positions.get(index).copied().unwrap_or(1.0);
        let min = organ.enclosures.get(index).map_or(1.0, |e| e.min_level);
        min + (1.0 - min) * position.clamp(0.0, 1.0)
    }

    /// The pair of outputs that plays a perspective. A choice stays saved while the sound card
    /// has fewer outputs.
    pub fn perspective_pair(&self, index: usize) -> usize {
        let chosen = self.perspective_pairs.get(index).copied().flatten();
        chosen
            .filter(|pair| *pair < self.output_pair_count)
            .unwrap_or_else(|| default_pair(index, self.output_pair_count))
    }

    /// Returns whether there is such a perspective and pair.
    pub fn set_perspective_pair(&mut self, index: usize, pair: usize) -> bool {
        let Some(chosen) = self.perspective_pairs.get_mut(index) else {
            return false;
        };
        if pair >= self.output_pair_count {
            return false;
        }
        *chosen = Some(pair);
        true
    }

    /// True when the perspectives wanted differ from the ones loaded.
    pub fn needs_reload(&self, organ: &Organ) -> bool {
        organ
            .perspectives
            .iter()
            .zip(&self.perspectives_enabled)
            .any(|(p, wanted)| p.loaded != *wanted)
    }
}

/// Moves these pedals of the organ to 0. Returns the knobs that the player has drawn: those that
/// the crescendos can turn as well, but are on for another reason.
fn close_crescendos(
    organ: &Organ,
    network: &SwitchNetwork,
    state: &mut NetworkState,
    pedals: &[usize],
) -> Vec<usize> {
    let mut drawn = Vec::new();
    for control in pedals.iter().filter_map(|&index| organ.enclosures[index].control) {
        drawn.extend(network.list_engaged_besides(control, state));
        network.set_control(state, control, 0.0);
    }
    // Some follow their pedal slowly
    network.settle(state);
    drawn.retain(|switch| organ.switches[*switch].is_operated());
    drawn
}

/// Sends keys to the divisions they sound, directly and through couplers.
struct Router<'a> {
    organ: &'a Organ,
    engaged_stops: &'a BTreeSet<usize>,
    /// Those that crescendo pedals play. They don't follow the switch of the blower themselves.
    played_stops: &'a BTreeSet<usize>,
    /// Whether the blower is on. The stops of the organ follow its switch themselves, their
    /// second knobs don't.
    has_wind: bool,
    couplers: Vec<&'a Coupler>,
    /// Coupler and note that went on to other couplers already.
    chained: HashSet<(usize, i16)>,
    /// The key that each bass or melody coupler passes on, with its velocity.
    /// When it is released the next one takes over (an option in GrandOrgue).
    outermost: BTreeMap<usize, (i16, u8)>,
    wanted: BTreeMap<(usize, u8), u8>,
    /// The keys that reach each division (division, note).
    keys: BTreeSet<(usize, u8)>,
}

impl<'a> Router<'a> {
    fn new(state: &'a ConsoleState, organ: &'a Organ) -> Self {
        let engaged = state.engaged_couplers.union(&state.played.couplers);
        Self {
            organ,
            engaged_stops: &state.engaged_stops,
            played_stops: &state.played.stops,
            has_wind: organ
                .blower
                .is_none_or(|blower| state.engaged_switches.contains(&blower)),
            couplers: engaged.filter_map(|&i| organ.couplers.get(i)).collect(),
            chained: HashSet::new(),
            outermost: BTreeMap::new(),
            wanted: BTreeMap::new(),
            keys: BTreeSet::new(),
        }
    }

    /// A key that is held on the manual itself.
    fn press(&mut self, manual: usize, note: i16, velocity: u8) {
        let Some(manual_def) = self.organ.manuals.get(manual) else {
            return;
        };
        let is_silenced = |c: &&Coupler| c.unison_off && c.source_manual == manual;
        if !self.couplers.iter().any(is_silenced) {
            for &division in &manual_def.division_indices {
                self.sound_division(division, note, velocity);
            }
        }
        self.couple(manual, note, velocity, None, &mut vec![manual]);
    }

    /// Sends a key through the couplers of its manual. `via` is the coupler
    /// it came through, `visited` the manuals on the way.
    fn couple(
        &mut self,
        manual: usize,
        note: i16,
        velocity: u8,
        via: Option<&Coupler>,
        visited: &mut Vec<usize>,
    ) {
        for index in 0..self.couplers.len() {
            let coupler = self.couplers[index];
            if coupler.source_manual != manual
                || coupler.unison_off
                || !coupler.covers(note)
                || !via.is_none_or(|via| self.leads_on_to(via, coupler))
            {
                continue;
            }
            match coupler.kind {
                CouplerKind::Normal => {
                    let shifted = note + coupler.key_shift;
                    self.sound_division(coupler.dest_division, shifted, velocity);
                    let Some(next) = coupler.chain_manual else {
                        continue;
                    };
                    // Couplers can form a circle
                    let goes_on = if coupler.chain_filter.is_some() {
                        is_midi_note(shifted) && self.chained.insert((index, note))
                    } else {
                        visited.len() <= MAX_COUPLER_CHAIN && !visited.contains(&next)
                    };
                    if goes_on {
                        // The divisions of the next manual were just sounded
                        // through `dest_division`.
                        visited.push(next);
                        self.couple(next, shifted, velocity, Some(coupler), visited);
                        visited.pop();
                    }
                }
                CouplerKind::Bass | CouplerKind::Melody => {
                    let key = self.outermost.entry(index).or_insert((note, velocity));
                    let is_further = if coupler.kind == CouplerKind::Bass {
                        note < key.0
                    } else {
                        note > key.0
                    };
                    if is_further {
                        *key = (note, velocity);
                    }
                }
            }
        }
    }

    /// Whether keys that come through a coupler also go through the next one.
    fn leads_on_to(&self, coupler: &Coupler, next: &Coupler) -> bool {
        let Some(filter) = &coupler.chain_filter else {
            return true;
        };
        let own_divisions = self.organ.manuals.get(next.source_manual);
        let is_intramanual =
            own_divisions.is_some_and(|m| m.division_indices.contains(&next.dest_division));
        match (next.key_shift.signum(), is_intramanual) {
            (0, _) => filter.unison,
            (1, false) => filter.upward_intermanual,
            (1, true) => filter.upward_intramanual,
            (_, false) => filter.downward_intermanual,
            (_, true) => filter.downward_intramanual,
        }
    }

    fn sound_division(&mut self, division: usize, note: i16, velocity: u8) {
        if !is_midi_note(note) {
            return;
        }
        self.keys.insert((division, note as u8));
        let Some(division) = self.organ.divisions.get(division) else {
            return;
        };
        for stop in &division.stop_indices {
            let is_played = self.has_wind && self.played_stops.contains(stop);
            if !is_played && !self.engaged_stops.contains(stop) {
                continue;
            }
            // Only the stops of the organ have pipes
            let played = match self.organ.stops[*stop].copy_of {
                Some(_) if !self.has_wind => continue,
                Some(original) => original,
                None => *stop,
            };
            let key = (played, note as u8);
            self.wanted.entry(key).or_insert(velocity);
        }
    }

    /// What sounds, and the keys that the divisions are played with.
    fn finish(mut self) -> (BTreeMap<(usize, u8), u8>, BTreeSet<(usize, u8)>) {
        for (index, (note, velocity)) in std::mem::take(&mut self.outermost) {
            let coupler = self.couplers[index];
            self.sound_division(coupler.dest_division, note + coupler.key_shift, velocity);
        }
        (self.wanted, self.keys)
    }
}

fn is_midi_note(note: i16) -> bool {
    (0..=127).contains(&note)
}

/// Everything that the player operates and a combination of this kind stores.
fn list_elements(organ: &Organ, kind: &CombinationKind) -> Vec<ConsoleElement> {
    let scope: Option<usize> = match kind {
        CombinationKind::General => None,
        CombinationKind::Divisional(manual) => Some(*manual),
    };
    let divisions: Option<&Vec<usize>> = scope
        .and_then(|m| organ.manuals.get(m))
        .map(|m| &m.division_indices);
    let in_division = |is_member: &dyn Fn(&Division) -> bool| {
        divisions.is_none_or(|ds| {
            ds.iter()
                .any(|&d| organ.divisions.get(d).is_some_and(is_member))
        })
    };
    let mut elements = Vec::new();
    for (i, stop) in organ.stops.iter().enumerate() {
        if stop.follows.is_none() && in_division(&|d| d.stop_indices.contains(&i)) {
            elements.push(ConsoleElement::Stop(i));
        }
    }
    for (i, coupler) in organ.couplers.iter().enumerate() {
        if coupler.follows.is_none() && scope.is_none_or(|m| coupler.source_manual == m) {
            elements.push(ConsoleElement::Coupler(i));
        }
    }
    let mut tremulants: Vec<(&String, &Tremulant)> = organ.tremulants.iter().collect();
    tremulants.sort_by_key(|(id, _)| *id);
    for (id, tremulant) in tremulants {
        if tremulant.follows.is_none() && in_division(&|d| d.tremulant_ids.contains(id)) {
            elements.push(ConsoleElement::Tremulant(id.clone()));
        }
    }
    // Some definitions don't tell the manual of a switch, only that of what it turns on
    let is_knob_of = |index: usize, manual: usize| {
        let is_knob = |knob: Option<usize>| knob == Some(index);
        let has_stop = |d: &Division| d.stop_indices.iter().any(|&s| is_knob(organ.stops[s].knob));
        let is_tremulant_knob =
            |id: &String| organ.tremulants.get(id).is_some_and(|t| is_knob(t.knob));
        let has_tremulant = |d: &Division| d.tremulant_ids.iter().any(is_tremulant_knob);
        let mut couplers = organ.couplers.iter().filter(|c| c.source_manual == manual);
        in_division(&|d| has_stop(d) || has_tremulant(d)) || couplers.any(|c| is_knob(c.knob))
    };
    for (i, switch) in organ.switches.iter().enumerate() {
        let is_in_scope = scope.is_none_or(|m| match switch.manual {
            Some(manual) => manual == m,
            None => is_knob_of(i, m),
        });
        // Of the many switches of a network only the knobs belong to a registration
        let is_stored = organ.switch_network.is_none() || switch.cancel_state.is_some();
        if switch.is_operated() && is_in_scope && is_stored {
            elements.push(ConsoleElement::Switch(i));
        }
    }
    let unstored = match kind {
        CombinationKind::General => &organ.unstored_in_generals,
        CombinationKind::Divisional(_) => &organ.unstored_in_divisionals,
    };
    elements.retain(|element| !unstored.contains(element));
    elements
}

/// The states of the switches that the player operates, if the organ has any.
pub fn list_switch_states(
    organ: &Organ,
    engaged: &BTreeSet<usize>,
) -> Option<BTreeMap<String, bool>> {
    let switches = organ.switches.iter().enumerate();
    let states = switches
        .filter(|(_, s)| s.keeps_state())
        .map(|(i, s)| (s.id.clone(), engaged.contains(&i)));
    (!organ.switches.is_empty()).then(|| states.collect())
}

impl SavedRegistration {
    /// The switches that are on after this is recalled. Those that it doesn't know
    /// stay as in `current`.
    pub fn find_switches(&self, organ: &Organ, current: &BTreeSet<usize>) -> BTreeSet<usize> {
        let mut engaged = current.clone();
        for (index, on) in self.list_known_switches(organ) {
            set_member(&mut engaged, index, on);
        }
        if self.switches.is_none() {
            // Older versions kept stops on whose own switch is on by default
            let logics = organ.stops.iter().filter_map(|s| s.follows.as_ref());
            let logics: Vec<_> = logics
                .chain(organ.couplers.iter().filter_map(|c| c.follows.as_ref()))
                .chain(organ.tremulants.values().filter_map(|t| t.follows.as_ref()))
                .collect();
            let is_own = |knob: &usize| {
                let users = logics.iter().filter(|l| l.switches.contains(knob));
                organ.switches[*knob].default_engaged && users.count() == 1
            };
            let knobs = organ.stops.iter().filter_map(|s| s.knob);
            engaged.extend(knobs.filter(is_own));
        }
        engaged
    }

    /// The states of the switches. Older versions only saved what follows them, so
    /// the knobs tell their states, and nothing tells those of the others.
    fn list_known_switches(&self, organ: &Organ) -> BTreeMap<usize, bool> {
        if let Some(saved) = &self.switches {
            let switches = organ.switches.iter().enumerate();
            return switches
                .filter(|(_, s)| s.keeps_state())
                .filter_map(|(i, s)| Some((i, *saved.get(&s.id)?)))
                .collect();
        }
        let stops = organ.stops.iter();
        let stops = stops.filter_map(|s| Some((s.knob?, self.stops.contains(&s.id_str))));
        let couplers = organ.couplers.iter();
        let couplers = couplers.filter_map(|c| Some((c.knob?, self.couplers.contains(&c.id))));
        let tremulants = organ.tremulants.iter();
        let tremulants =
            tremulants.filter_map(|(id, t)| Some((t.knob?, self.tremulants.contains(id))));
        let mut states = BTreeMap::new();
        for (knob, on) in stops.chain(couplers).chain(tremulants) {
            *states.entry(knob).or_insert(false) |= on;
        }
        states
    }
}

impl SavedRegistration {
    /// What a numbered combination turns on and off, which is the same as for a general.
    pub fn list_general_elements(&self, organ: &Organ) -> Vec<(ConsoleElement, bool)> {
        registration_elements(organ, &CombinationKind::General, self)
    }

    /// What a divisional turns on and off.
    pub fn list_divisional_elements(
        &self,
        organ: &Organ,
        manual: usize,
    ) -> Vec<(ConsoleElement, bool)> {
        registration_elements(organ, &CombinationKind::Divisional(manual), self)
    }
}

fn registration_elements(
    organ: &Organ,
    kind: &CombinationKind,
    saved: &SavedRegistration,
) -> Vec<(ConsoleElement, bool)> {
    let switches = saved.list_known_switches(organ);
    list_elements(organ, kind)
        .into_iter()
        .filter_map(|element| {
            let on = match &element {
                ConsoleElement::Stop(i) => saved.stops.contains(&organ.stops[*i].id_str),
                ConsoleElement::Coupler(i) => saved.couplers.contains(&organ.couplers[*i].id),
                ConsoleElement::Tremulant(id) => saved.tremulants.contains(id),
                // A combination leaves switches alone that it didn't know when it was stored
                ConsoleElement::Switch(i) => *switches.get(i)?,
            };
            Some((element, on))
        })
        .collect()
}

fn saved_registration(organ: &Organ, elements: &[(ConsoleElement, bool)]) -> SavedRegistration {
    let mut saved = SavedRegistration {
        switches: (!organ.switches.is_empty()).then(BTreeMap::new),
        ..Default::default()
    };
    for (element, on) in elements {
        if let ConsoleElement::Switch(i) = element {
            if let (Some(states), Some(switch)) = (&mut saved.switches, organ.switches.get(*i)) {
                states.insert(switch.id.clone(), *on);
            }
        }
        if !on {
            continue;
        }
        match element {
            ConsoleElement::Stop(i) => {
                if let Some(stop) = organ.stops.get(*i) {
                    saved.stops.push(stop.id_str.clone());
                }
            }
            ConsoleElement::Coupler(i) => {
                if let Some(coupler) = organ.couplers.get(*i) {
                    saved.couplers.push(coupler.id.clone());
                }
            }
            ConsoleElement::Tremulant(id) => saved.tremulants.push(id.clone()),
            ConsoleElement::Switch(_) => {}
        }
    }
    saved
}

// --- View model shared by the three user interfaces ---

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ItemView {
    pub index: usize,
    /// In the definition of the organ
    pub id: String,
    pub name: String,
    /// The name of a stop without that of its division
    pub short_name: Option<String>,
    /// The column of a stop on the console, counted from the player outwards
    pub column: Option<u16>,
    /// Whether it is a stop that only makes the sound of the keys
    pub is_key_noise: bool,
    pub active: bool,
    /// Whether a crescendo plays it, no matter if it is drawn.
    pub is_played: bool,
    /// The MIDI event(s) bound to this element, for display.
    pub binding: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TremulantView {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ManualView {
    pub index: usize,
    /// Stays the same when other manuals are added or removed.
    pub id: String,
    pub name: String,
    /// The name without a number in front
    pub short_name: String,
    pub is_pedal: bool,
    /// Whether the player has added it. Then it can be changed and removed.
    pub is_added: bool,
    /// The stops of the organ that were picked for an added one.
    pub picked_stops: Vec<usize>,
    /// The lowest key (MIDI note).
    pub first_note: u8,
    pub key_count: u8,
    /// MIDI channel 0-15.
    pub channel: Option<u8>,
    /// The real keyboard assigned to it, which plays it whatever its channel is.
    pub keyboard: Option<String>,
    pub stops: Vec<ItemView>,
    pub couplers: Vec<ItemView>,
    pub tremulants: Vec<TremulantView>,
    /// Combinations acting on this manual only.
    pub divisionals: Vec<ItemView>,
    /// Keys currently held (MIDI notes).
    pub held_keys: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EnclosureView {
    pub index: usize,
    pub id: String,
    pub name: String,
    /// Tells which manuals it is for, if it is the only one for them
    pub label: String,
    pub position: f32,
    /// The real pedal that is assigned to it.
    pub pedal: Option<String>,
    /// The manuals with stops in it.
    pub manuals: Vec<usize>,
    /// Whether it is only found on a page of the graphical console.
    pub unlisted: bool,
    /// For a setting of the organ instead of a pedal: the page of the console that it is on.
    pub settings_page: Option<String>,
    /// Where such a setting is when the organ is new.
    pub default_position: Option<f32>,
    /// Whether the player has added it. Then it can be renamed and removed.
    pub is_added: bool,
    /// Only for a crescendo pedal
    pub crescendo: Option<CrescendoView>,
}

/// What a crescendo pedal adds to the drawn stops. Its steps count from 1.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CrescendoView {
    #[serde(flatten)]
    pub scale: StepScale,
    /// Whether the steps are those that came with the organ, or none if it has none for it.
    pub is_default: Option<bool>,
    pub stops: Vec<StepsView>,
    pub couplers: Vec<StepsView>,
}

impl EnclosureView {
    /// Where its steps are if it is a crescendo.
    pub fn scale(&self) -> Option<&StepScale> {
        self.crescendo.as_ref().map(|crescendo| &crescendo.scale)
    }
}

/// The steps that a stop or coupler plays in.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StepsView {
    pub id: String,
    pub steps: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PerspectiveView {
    pub index: usize,
    pub name: String,
    /// The one of the `enclosures` that sets its volume, by its `index`.
    pub enclosure: Option<usize>,
    /// The one of the `output_pairs` that plays it.
    pub pair: usize,
    /// Its samples are in memory.
    pub loaded: bool,
    /// Wanted at the next load.
    pub enabled: bool,
}

/// Everything a user interface needs to draw the console.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct ConsoleView {
    /// False when the organ definition has no usable console information.
    pub available: bool,
    pub manuals: Vec<ManualView>,
    /// Their indices from the lowest to the highest one, without pedalboards, as the player has
    /// arranged them.
    pub manual_order: Vec<usize>,
    /// The indices of the pedals from left to right.
    pub pedal_order: Vec<usize>,
    pub generals: Vec<ItemView>,
    pub enclosures: Vec<EnclosureView>,
    pub perspectives: Vec<PerspectiveView>,
    /// Names of the pairs of outputs, such as "1+2".
    pub output_pairs: Vec<String>,
    /// Indices of all switches that are on.
    pub engaged_switches: Vec<usize>,
    /// Switches apart from the knobs of stops, couplers and tremulants.
    pub switches: Vec<ItemView>,
    /// The one of these `switches` that turns the wind on, by its `index`.
    pub blower: Option<usize>,
    pub capture_armed: bool,
    pub needs_reload: bool,
    /// Set while a MIDI-learn request waits for its event.
    pub learning: Option<LearnView>,
}

impl ConsoleState {
    pub fn view(&self, organ: &Organ, tremulants: &BTreeSet<String>) -> ConsoleView {
        let played = self.find_played_by_all(organ);
        let combination_item = |index: usize| ItemView {
            index,
            id: organ.combinations[index].id.clone(),
            name: organ.combinations[index].name.clone(),
            short_name: None,
            column: None,
            is_key_noise: false,
            active: false,
            is_played: false,
            binding: None,
        };
        let manuals = organ
            .manuals
            .iter()
            .enumerate()
            .map(|(index, manual)| {
                let mut stops = Vec::new();
                let mut tremulant_ids: Vec<String> = Vec::new();
                for &d in &manual.division_indices {
                    let Some(division) = organ.divisions.get(d) else {
                        continue;
                    };
                    for &si in &division.stop_indices {
                        stops.push(ItemView {
                            index: si,
                            id: organ.stops[si].id_str.clone(),
                            name: organ.stops[si].name.clone(),
                            // An added manual can have stops of several divisions
                            short_name: (!manual.is_added)
                                .then(|| organ.stops[si].name_in_division().to_string()),
                            column: self.columns.get(si).copied().flatten(),
                            is_key_noise: organ.stops[si].is_key_noise,
                            active: self.is_stop_drawn(organ, si),
                            is_played: played.stops.contains(&si),
                            binding: None,
                        });
                    }
                    for id in &division.tremulant_ids {
                        if !tremulant_ids.contains(id) {
                            tremulant_ids.push(id.clone());
                        }
                    }
                }
                let mut labelled: Vec<_> = stops.iter_mut().filter(|s| !s.is_key_noise).collect();
                let names: Vec<&str> = labelled.iter().map(|s| s.name.as_str()).collect();
                let short_names = drop_shared_word(&names).filter(|_| !manual.is_added);
                let short_names = short_names.unwrap_or_default();
                for (stop, short_name) in labelled.iter_mut().zip(short_names) {
                    stop.short_name = Some(short_name);
                }
                ManualView {
                    index,
                    id: manual.id.clone(),
                    name: manual.name.clone(),
                    short_name: manual.plain_name().to_string(),
                    is_pedal: manual.is_pedal,
                    is_added: manual.is_added,
                    picked_stops: stops.iter().filter_map(|s| organ.stops[s.index].copy_of).collect(),
                    first_note: manual.first_midi_note,
                    key_count: manual.key_count,
                    channel: self.manual_channels.get(index).copied().flatten(),
                    keyboard: self.describe_keyboard(index),
                    stops,
                    couplers: organ
                        .couplers
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.source_manual == index)
                        .map(|(i, c)| ItemView {
                            index: i,
                            id: c.id.clone(),
                            name: c.name.clone(),
                            short_name: Some(organ.coupler_label(c)),
                            column: None,
                            is_key_noise: false,
                            active: self.is_coupler_drawn(organ, i),
                            is_played: played.couplers.contains(&i),
                            binding: None,
                        })
                        .collect(),
                    tremulants: tremulant_ids
                        .iter()
                        .filter_map(|id| {
                            Some(TremulantView {
                                id: id.clone(),
                                name: organ.tremulants.get(id)?.name.clone(),
                                active: self.is_tremulant_drawn(organ, id, tremulants),
                            })
                        })
                        .collect(),
                    divisionals: organ
                        .combinations
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.kind == CombinationKind::Divisional(index))
                        .map(|(i, _)| combination_item(i))
                        .collect(),
                    held_keys: self.held_keys(index).collect(),
                }
            })
            .collect();
        ConsoleView {
            available: organ.has_console(),
            manuals,
            manual_order: self.layout.list_manuals(organ),
            pedal_order: self.layout.list_pedals(organ),
            generals: organ
                .combinations
                .iter()
                .enumerate()
                .filter(|(_, c)| c.kind == CombinationKind::General)
                .map(|(i, _)| combination_item(i))
                .collect(),
            enclosures: organ
                .enclosures
                .iter()
                .enumerate()
                .map(|(index, e)| EnclosureView {
                    index,
                    id: e.id.clone(),
                    name: e.name.clone(),
                    label: self.label_enclosure(organ, index),
                    position: self.enclosure_positions.get(index).copied().unwrap_or(1.0),
                    pedal: self.describe_pedal(index),
                    manuals: self.list_manuals_in(index),
                    unlisted: e.is_unlisted,
                    settings_page: e.setting.as_ref().map(|s| s.page.clone()),
                    default_position: e.setting.as_ref().map(|s| s.default_position),
                    is_added: e.is_added,
                    crescendo: self.describe_crescendo(organ, &e.id),
                })
                .collect(),
            engaged_switches: self.engaged_switches.iter().copied().collect(),
            blower: organ.blower,
            switches: organ
                .shared_switches
                .iter()
                .map(|&index| ItemView {
                    index,
                    id: organ.switches[index].id.clone(),
                    name: organ.switches[index].name.clone(),
                    short_name: None,
                    column: None,
                    is_key_noise: false,
                    active: {
                        let lamp = organ.switches[index].lamp.unwrap_or(index);
                        self.engaged_switches.contains(&lamp)
                    },
                    is_played: false,
                    binding: None,
                })
                .collect(),
            perspectives: organ
                .perspectives
                .iter()
                .enumerate()
                .map(|(index, p)| PerspectiveView {
                    index,
                    name: p.name.clone(),
                    enclosure: p.enclosure,
                    pair: self.perspective_pair(index),
                    loaded: p.loaded,
                    enabled: self.perspectives_enabled.get(index).copied().unwrap_or(p.loaded),
                })
                .collect(),
            output_pairs: (0..self.output_pair_count).map(pair_name).collect(),
            capture_armed: self.capture_armed,
            needs_reload: self.needs_reload(organ),
            learning: None,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::organ::{ChainFilter, Combination, Division, Enclosure, Manual, Perspective, Stop};

    #[test]
    fn keeps_the_newest_settings_of_each_organ() {
        let dir = crate::test_support::TempDir::new("console-settings");
        let paths = ["a", "b"].map(|id| dir.path().join(format!("{id}.console.json")));
        let with_level = |level: usize| ConsoleSettings {
            perspectives_left_out: vec![level.to_string()],
            ..Default::default()
        };
        for level in 0..=300 {
            for path in &paths {
                with_level(level).save_later(path.clone());
            }
        }
        for path in &paths {
            let is_saved = || {
                ConsoleSettings::load(path).perspectives_left_out
                    == with_level(300).perspectives_left_out
            };
            let saved = (0..500).any(|_| {
                thread::sleep(std::time::Duration::from_millis(10));
                is_saved()
            });
            assert!(saved, "{:?}", path);
        }
    }

    /// Pedal + two manuals, two stops each, with the usual couplers.
    pub fn test_organ() -> Organ {
        let stop = |name: &str, id: &str| Stop {
            name: name.to_string(),
            id_str: id.to_string(),
            ..Default::default()
        };
        let manual = |id: &str, name: &str, division: usize, channel: u8| Manual {
            id: id.to_string(),
            name: name.to_string(),
            short_name: name.to_string(),
            is_pedal: division == 0,
            first_midi_note: 36,
            key_count: 61,
            division_indices: vec![division],
            midi_channel_hint: Some(channel),
            ..Default::default()
        };
        let division = |id: &str, stops: &[usize]| Division {
            id: id.to_string(),
            name: id.to_string(),
            stop_indices: stops.to_vec(),
            tremulant_ids: Vec::new(),
        };
        let coupler = |id: &str, source: usize, dest: usize, shift: i16| Coupler {
            id: id.to_string(),
            name: id.to_string(),
            source_manual: source,
            dest_division: dest,
            key_shift: shift,
            ..Default::default()
        };
        Organ {
            name: "Console test".to_string(),
            stops: vec![
                stop("Subbass 16", "1"),
                stop("Octave 8", "2"),
                stop("Principal 8", "3"),
                stop("Flute 4", "4"),
                stop("Gedackt 8", "5"),
                stop("Oboe 8", "6"),
            ],
            manuals: vec![
                manual("0", "Pedal", 0, 0),
                manual("1", "Great", 1, 1),
                manual("2", "Swell", 2, 2),
            ],
            divisions: vec![
                division("P", &[0, 1]),
                division("G", &[2, 3]),
                division("S", &[4, 5]),
            ],
            couplers: vec![
                coupler("G/P", 0, 1, 0),
                coupler("S/G", 1, 2, 0),
                coupler("S/G 16", 1, 2, -12),
                Coupler {
                    unison_off: true,
                    ..coupler("G unison off", 1, 1, 0)
                },
                Coupler {
                    chain_manual: Some(1),
                    ..coupler("G/P through", 0, 1, 0)
                },
            ],
            enclosures: vec![Enclosure {
                id: "1".into(),
                name: "Swell box".into(),
                min_level: 0.2,
                ..Default::default()
            }],
            perspectives: vec![
                Perspective {
                    id: "10".into(),
                    name: "front".into(),
                    loaded: true,
                    enclosure: None,
                },
                Perspective {
                    id: "11".into(),
                    name: "rear".into(),
                    loaded: true,
                    enclosure: None,
                },
            ],
            combinations: vec![
                Combination {
                    id: "G1".into(),
                    name: "Tutti".into(),
                    kind: CombinationKind::General,
                    elements: (0..6).map(|i| (ConsoleElement::Stop(i), true)).collect(),
                },
                Combination {
                    id: "D1".into(),
                    name: "Great 1".into(),
                    kind: CombinationKind::Divisional(1),
                    elements: vec![
                        (ConsoleElement::Stop(2), true),
                        (ConsoleElement::Stop(3), false),
                    ],
                },
            ],
            ..Default::default()
        }
    }

    fn state(organ: &Organ) -> ConsoleState {
        ConsoleState::new(organ, &ConsoleSettings::default())
    }

    fn on(stop_index: usize, note: u8) -> NoteChange {
        NoteChange {
            on: true,
            stop_index,
            note,
            velocity: 100,
        }
    }

    fn off(stop_index: usize, note: u8) -> NoteChange {
        NoteChange {
            on: false,
            stop_index,
            note,
            velocity: 0,
        }
    }

    #[test]
    fn channels_default_to_the_definition_hints() {
        let organ = test_organ();
        let s = state(&organ);
        assert_eq!(s.manual_channels, [Some(0), Some(1), Some(2)]);
        assert_eq!(s.manuals_for_channel(1), [1]);
        assert!(s.manuals_for_channel(9).is_empty());
    }

    #[test]
    fn keys_sound_the_engaged_stops_of_their_manual() {
        let organ = test_organ();
        let mut s = state(&organ);
        s.key_down(1, 60, 100);
        assert!(s.sync(&organ).is_empty(), "no stops drawn, nothing sounds");

        s.engaged_stops.insert(2);
        assert_eq!(s.sync(&organ), [on(2, 60)]);
        s.engaged_stops.insert(4); // a Swell stop does not sound from the Great
        assert!(s.sync(&organ).is_empty());

        s.key_down(2, 64, 100);
        assert_eq!(s.sync(&organ), [on(4, 64)]);
        s.key_up(1, 60);
        assert_eq!(s.sync(&organ), [off(2, 60)]);
        s.engaged_stops.remove(&4);
        assert_eq!(s.sync(&organ), [off(4, 64)]);
    }

    #[test]
    fn stored_switches_end_as_they_were_stored() {
        use crate::switch_network::{Link, LinkAction, SwitchNetwork};
        // The switch 1 turns the switches 0 and 2 off
        let mut organ = test_organ();
        organ.switches = vec![Default::default(); 3];
        let links = [0, 2].map(|dest| Link {
            on_activation: LinkAction::Disengage,
            on_deactivation: LinkAction::Nothing,
            ..Link::follow(1, dest)
        });
        let operated = HashSet::from([0, 1, 2]);
        let network = SwitchNetwork::new(links.into(), vec![], vec![], vec![], vec![], &operated);
        organ.switch_network = Some(network);
        let mut s = state(&organ);
        s.engaged_switches = [0, 2].into();
        let wanted = BTreeSet::from([0, 1, 2]);
        s.turn_switches(&organ, &wanted, &[0, 1].into());
        assert_eq!(s.engaged_switches, BTreeSet::from([0, 1]));
    }

    #[test]
    fn keys_turn_the_switches_that_follow_them() {
        use crate::switch_network::{Control, ControlLink, Link, SwitchNetwork};
        // The switch 0 is on while the middle C of the Great is held. The
        // switch 1 follows it, and a control that retunes pipes does as well.
        let mut organ = test_organ();
        organ.switches = vec![Default::default(); 2];
        let division = organ.manuals[1].division_indices[0];
        organ.key_switches.insert((division, 60), 0);
        let controls = ["Key", "Rest", "Pitch"].map(|name| Control {
            name: name.to_string(),
            default: if name == "Key" { 10.0 } else { 0.0 },
            ..Default::default()
        });
        let held = |source: usize, on: bool| ControlLink {
            condition: Some((0, on)),
            ..ControlLink::new(source, 2)
        };
        organ.switch_network = Some(SwitchNetwork::new(
            vec![Link::follow(0, 1)],
            vec![],
            controls.to_vec(),
            vec![],
            vec![held(0, true), held(1, false)],
            &HashSet::new(),
        ));
        organ.voicing.pitches = vec![(2, 0.0)];
        let mut s = state(&organ);
        assert_eq!(s.pitch_offsets, [0.0]);
        s.key_down(1, 60, 100);
        s.sync(&organ);
        assert_eq!(s.engaged_switches, BTreeSet::from([0, 1]));
        assert_eq!(s.pitch_offsets, [10.0]);
        // Other keys and other manuals don't
        s.key_down(1, 62, 100);
        s.key_down(2, 60, 100);
        s.key_up(1, 60);
        s.sync(&organ);
        assert!(s.engaged_switches.is_empty());
        assert_eq!(s.pitch_offsets, [0.0]);
    }

    #[test]
    fn couplers_add_the_other_division() {
        let organ = test_organ();
        let mut s = state(&organ);
        s.engaged_stops.extend([2, 4]);
        s.key_down(1, 60, 100);
        assert_eq!(s.sync(&organ), [on(2, 60)]);

        s.engaged_couplers.insert(1); // Swell to Great
        assert_eq!(s.sync(&organ), [on(4, 60)]);
        s.engaged_couplers.insert(2); // Swell to Great 16'
        assert_eq!(s.sync(&organ), [on(4, 48)]);
        s.engaged_couplers.remove(&1);
        assert_eq!(s.sync(&organ), [off(4, 60)]);
        s.key_up(1, 60);
        assert_eq!(s.sync(&organ), [off(2, 60), off(4, 48)]);
    }

    #[test]
    fn a_pipe_reached_twice_sounds_once_and_stays_until_both_release() {
        let organ = test_organ();
        let mut s = state(&organ);
        s.engaged_stops.insert(4);
        s.engaged_couplers.insert(1); // Swell to Great
        s.key_down(2, 60, 100); // on the Swell itself
        assert_eq!(s.sync(&organ), [on(4, 60)]);
        s.key_down(1, 60, 100); // same pipe through the coupler
        assert!(s.sync(&organ).is_empty());
        s.key_up(2, 60);
        assert!(s.sync(&organ).is_empty(), "still held through the coupler");
        s.key_up(1, 60);
        assert_eq!(s.sync(&organ), [off(4, 60)]);
    }

    #[test]
    fn unison_off_and_out_of_range_shifts() {
        let organ = test_organ();
        let mut s = state(&organ);
        s.engaged_stops.extend([2, 4]);
        s.engaged_couplers.extend([2, 3]); // Swell 16' to Great, Great unison off
        s.key_down(1, 60, 100);
        assert_eq!(s.sync(&organ), [on(4, 48)], "own division is silent");

        s.key_down(1, 5, 100); // 5 - 12 is below the compass
        assert!(s.sync(&organ).is_empty());
    }

    #[test]
    fn chained_couplers_pass_through_the_next_manual() {
        let organ = test_organ();
        let mut s = state(&organ);
        s.engaged_stops.extend([2, 4]);
        s.engaged_couplers.insert(1); // Swell to Great
        s.key_down(0, 40, 100);

        s.engaged_couplers.insert(0); // plain Great to Pedal: Great stops only
        assert_eq!(s.sync(&organ), [on(2, 40)]);
        s.engaged_couplers.remove(&0);
        s.engaged_couplers.insert(4); // Great to Pedal that couples through
        assert_eq!(s.sync(&organ), [on(4, 40)]);
    }

    /// The sounding stops and notes while all stops and the given couplers
    /// are on. Stops 1, 3 and 5 are left out as they'd sound like 0, 2 and 4.
    fn play(couplers: Vec<Coupler>, keys: &[(usize, u8)]) -> Vec<(usize, u8)> {
        let mut organ = test_organ();
        organ.couplers = couplers;
        let mut s = state(&organ);
        s.engaged_stops.extend([0, 2, 4]);
        s.engaged_couplers.extend(0..organ.couplers.len());
        for &(manual, note) in keys {
            s.key_down(manual, note, 100);
        }
        let changes = s.sync(&organ);
        changes.iter().map(|c| (c.stop_index, c.note)).collect()
    }

    fn coupler(source: usize, dest: usize, key_shift: i16) -> Coupler {
        Coupler {
            source_manual: source,
            dest_division: dest,
            key_shift,
            ..Default::default()
        }
    }

    #[test]
    fn chained_couplers_keep_to_their_key_range() {
        let great_to_pedal = Coupler {
            chain_manual: Some(1),
            ..coupler(0, 1, 0)
        };
        let swell_to_great = Coupler {
            first_note: 48,
            key_count: 12,
            ..coupler(1, 2, 0)
        };
        let couplers = vec![great_to_pedal, swell_to_great];
        assert_eq!(play(couplers.clone(), &[(0, 47)]), [(0, 47), (2, 47)]);
        assert_eq!(play(couplers, &[(0, 48)]), [(0, 48), (2, 48), (4, 48)]);
    }

    #[test]
    fn the_organ_says_which_couplers_are_chained() {
        let great_to_pedal = |chain_filter| Coupler {
            chain_manual: Some(1),
            chain_filter: Some(chain_filter),
            ..coupler(0, 1, 0)
        };
        let others = [
            coupler(1, 2, 0),
            coupler(1, 2, 12),
            coupler(1, 2, -12),
            coupler(1, 1, 12),
            coupler(1, 1, -12),
        ];
        let chained = |chain_filter| {
            let mut couplers = vec![great_to_pedal(chain_filter)];
            couplers.extend(others.clone());
            let mut sounding = play(couplers, &[(0, 60)]);
            sounding.retain(|pipe| ![(0, 60), (2, 60)].contains(pipe));
            sounding
        };
        let none = ChainFilter::default();
        assert_eq!(chained(none), []);
        assert_eq!(
            chained(ChainFilter {
                unison: true,
                ..none
            }),
            [(4, 60)]
        );
        assert_eq!(
            chained(ChainFilter {
                upward_intermanual: true,
                ..none
            }),
            [(4, 72)]
        );
        assert_eq!(
            chained(ChainFilter {
                downward_intermanual: true,
                ..none
            }),
            [(4, 48)]
        );
        assert_eq!(
            chained(ChainFilter {
                upward_intramanual: true,
                ..none
            }),
            [(2, 72)]
        );
        assert_eq!(
            chained(ChainFilter {
                downward_intramanual: true,
                ..none
            }),
            [(2, 48)]
        );
    }

    #[test]
    fn an_octave_coupler_can_lead_on_to_another_manual() {
        let super_great = Coupler {
            chain_manual: Some(1),
            chain_filter: Some(ChainFilter {
                unison: true,
                ..Default::default()
            }),
            ..coupler(1, 1, 12)
        };
        assert_eq!(
            play(vec![super_great, coupler(1, 2, 0)], &[(1, 60)]),
            [(2, 60), (2, 72), (4, 60), (4, 72)]
        );
    }

    #[test]
    fn couplers_in_a_circle_come_to_an_end() {
        let all = ChainFilter {
            unison: true,
            upward_intermanual: true,
            downward_intermanual: true,
            upward_intramanual: true,
            downward_intramanual: true,
        };
        for chain_filter in [None, Some(all)] {
            let circle = |source, dest| Coupler {
                chain_manual: Some(dest),
                chain_filter,
                ..coupler(source, dest, 0)
            };
            let sounding = play(vec![circle(1, 2), circle(2, 1)], &[(1, 60)]);
            assert_eq!(sounding, [(2, 60), (4, 60)]);
        }
        // Like in GrandOrgue, one that leads to itself goes on to the last key
        let to_itself = Coupler {
            chain_manual: Some(1),
            chain_filter: Some(all),
            ..coupler(1, 1, 24)
        };
        assert_eq!(
            play(vec![to_itself], &[(1, 60)]),
            [(2, 60), (2, 84), (2, 108)]
        );
    }

    #[test]
    fn chains_end_where_the_keyboard_does() {
        let on_great = |coupler| Coupler {
            first_note: 36,
            key_count: 61,
            ..coupler
        };
        let great_octave = |key_shift| {
            on_great(Coupler {
                chain_manual: Some(1),
                chain_filter: Some(ChainFilter {
                    unison: true,
                    ..Default::default()
                }),
                ..coupler(1, 1, key_shift)
            })
        };
        let couplers = vec![great_octave(12), on_great(coupler(1, 2, 0))];
        assert_eq!(play(couplers, &[(1, 90)]), [(2, 90), (2, 102), (4, 90)]);

        // Note 24 isn't a key, so the lowest one stays 36
        let bass = on_great(Coupler {
            kind: CouplerKind::Bass,
            ..coupler(1, 0, 0)
        });
        assert_eq!(
            play(vec![great_octave(-12), bass], &[(1, 36)]),
            [(0, 36), (2, 24), (2, 36)]
        );
    }

    #[test]
    fn bass_and_melody_couplers_pass_on_one_key() {
        let of_kind = |kind, dest| Coupler {
            kind,
            ..coupler(1, dest, 0)
        };
        let couplers = vec![
            of_kind(CouplerKind::Bass, 0),
            of_kind(CouplerKind::Melody, 2),
        ];
        assert_eq!(
            play(couplers, &[(1, 60), (1, 64), (1, 67)]),
            [(0, 60), (2, 60), (2, 64), (2, 67), (4, 67)]
        );
    }

    #[test]
    fn combinations_and_capture() {
        let organ = test_organ();
        let mut s = state(&organ);
        assert_eq!(s.combination_elements(&organ, 0).len(), 6);

        // Capture a divisional: only the Great's stops and couplers are stored.
        s.engaged_stops.extend([0, 3, 5]);
        s.engaged_couplers.insert(1);
        s.capture(&organ, 1, &BTreeSet::new());
        let captured = s.combination_elements(&organ, 1);
        assert!(captured.contains(&(ConsoleElement::Stop(3), true)));
        assert!(captured.contains(&(ConsoleElement::Stop(2), false)));
        assert!(captured.contains(&(ConsoleElement::Coupler(1), true)));
        assert!(!captured.iter().any(|(e, _)| *e == ConsoleElement::Stop(0)));

        // The capture survives a save/load round trip by id.
        let mut settings = ConsoleSettings::default();
        s.store(&organ, &mut settings);
        let json = serde_json::to_string(&settings).unwrap();
        let restored = ConsoleState::new(&organ, &serde_json::from_str(&json).unwrap());
        assert_eq!(restored.engaged_stops, s.engaged_stops);
        assert_eq!(restored.engaged_couplers, s.engaged_couplers);
        let again = restored.combination_elements(&organ, 1);
        assert!(again.contains(&(ConsoleElement::Stop(3), true)));
        assert!(again.contains(&(ConsoleElement::Coupler(1), true)));
    }

    #[test]
    fn enclosure_gain_and_perspective_reload() {
        let organ = test_organ();
        let mut s = state(&organ);
        assert_eq!(s.enclosure_gain(&organ, 0), 1.0);
        s.enclosure_positions[0] = 0.0;
        assert!((s.enclosure_gain(&organ, 0) - 0.2).abs() < 1e-6);
        s.enclosure_positions[0] = 0.5;
        assert!((s.enclosure_gain(&organ, 0) - 0.6).abs() < 1e-6);

        assert!(!s.needs_reload(&organ));
        s.perspectives_enabled[1] = false;
        assert!(s.needs_reload(&organ));

        let mut settings = ConsoleSettings::default();
        s.store(&organ, &mut settings);
        assert_eq!(settings.perspectives_left_out, ["11"]);
        let without = PerspectiveSelection::Without(vec!["11".into()]);
        assert_eq!(settings.perspective_selection(), without);
    }

    #[test]
    fn perspectives_have_their_own_outputs() {
        let organ = test_organ();
        let mut s = state(&organ);
        let pairs = |s: &ConsoleState| [0, 1].map(|index| s.perspective_pair(index));
        assert_eq!(pairs(&s), [0, 0]);
        s.output_pair_count = 3;
        assert_eq!(pairs(&s), [0, 1]);
        assert!(s.set_perspective_pair(1, 2));
        assert!(!s.set_perspective_pair(1, 3) && !s.set_perspective_pair(2, 0));
        assert_eq!(pairs(&s), [0, 2]);
        assert_eq!(
            s.view(&organ, &BTreeSet::new()).output_pairs,
            ["1+2", "3+4", "5+6"]
        );

        // Another sound card for a while
        let mut settings = ConsoleSettings::default();
        s.store(&organ, &mut settings);
        let mut later = ConsoleState::new(&organ, &settings);
        assert_eq!(pairs(&later), [0, 0]);
        later.output_pair_count = 3;
        assert_eq!(pairs(&later), [0, 2]);
    }

    #[test]
    fn view_groups_everything_by_manual() {
        let organ = test_organ();
        let mut s = state(&organ);
        s.engaged_stops.insert(3);
        s.key_down(1, 60, 100);
        let view = s.view(&organ, &BTreeSet::new());
        assert!(view.available);
        assert_eq!(view.manuals.len(), 3);
        let great = &view.manuals[1];
        assert_eq!(great.channel, Some(1));
        assert_eq!(great.stops.len(), 2);
        assert!(great.stops[1].active && !great.stops[0].active);
        assert_eq!(great.couplers.len(), 3);
        assert_eq!(great.divisionals.len(), 1);
        assert_eq!(great.held_keys, [60]);
        assert_eq!(view.generals.len(), 1);
        assert_eq!(view.enclosures[0].position, 1.0);
        assert_eq!(view.perspectives.len(), 2);
    }
}
