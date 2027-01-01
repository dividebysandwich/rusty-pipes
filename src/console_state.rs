//! Organ mode: playing the organ through its own console.
//!
//! In direct mode every stop is mapped straight to MIDI channels. In organ
//! mode MIDI channels are assigned to the organ's manuals, and a key sounds
//! the engaged stops of that manual's divisions plus whatever the engaged
//! couplers add. This module holds that state and the key routing; it knows
//! nothing about audio or UI, which makes it easy to test.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use crate::midi_control::ConsoleTargetKind;
use crate::organ::{CombinationKind, ConsoleElement, Organ, PerspectiveSelection};

/// How deep coupler chains are followed (manual -> coupler -> manual -> ...).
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
    /// Recalls a combination, or stores the current registration into it
    /// when capture is armed.
    Combination { index: usize },
    /// Arms or disarms capture ("Set").
    SetCapture { on: bool },
    /// Switches all stops, couplers and tremulants off.
    Cancel,
    SetEnclosure { index: usize, position: f32 },
    SetPerspectiveLevel { index: usize, level: f32 },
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
    CancelLearn,
    /// Removes the MIDI binding of a stop, coupler or combination.
    ClearBinding {
        target: ConsoleTargetKind,
        index: usize,
    },
}

fn default_true() -> bool {
    true
}

/// A MIDI-learn request that is waiting for its event.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LearnView {
    pub target: ConsoleTargetKind,
    pub index: usize,
    pub enable: bool,
    pub name: String,
}

/// Per-organ console settings kept between sessions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ConsoleSettings {
    /// Organ mode is the default; direct mode is what the user switches to.
    pub organ_mode: bool,
    /// Show the console as the definition draws it instead of as lists.
    pub graphical: bool,
    /// Show the graphical console in a window of its own.
    pub separate_window: bool,
    /// Manual id -> MIDI channel (0-15).
    pub manual_channels: HashMap<String, u8>,
    /// Names of the perspectives to load; empty means the default one.
    pub perspectives_enabled: Vec<String>,
    pub perspective_levels: HashMap<String, f32>,
    pub engaged_stops: Vec<String>,
    pub engaged_couplers: Vec<String>,
    /// Enclosure id -> position (0 closed, 1 open).
    pub enclosures: HashMap<String, f32>,
    /// Combination id -> registration captured by the user.
    pub captured: HashMap<String, SavedRegistration>,
}

/// A registration in terms of ids, which survive reordering in the definition.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SavedRegistration {
    pub stops: Vec<String>,
    pub couplers: Vec<String>,
    pub tremulants: Vec<String>,
}

impl Default for ConsoleSettings {
    fn default() -> Self {
        Self {
            organ_mode: true,
            graphical: false,
            separate_window: false,
            manual_channels: HashMap::new(),
            perspectives_enabled: Vec::new(),
            perspective_levels: HashMap::new(),
            engaged_stops: Vec::new(),
            engaged_couplers: Vec::new(),
            enclosures: HashMap::new(),
            captured: HashMap::new(),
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

    /// The perspectives to load for this organ.
    pub fn perspective_selection(&self) -> PerspectiveSelection {
        if self.perspectives_enabled.is_empty() {
            PerspectiveSelection::Primary
        } else {
            PerspectiveSelection::Named(self.perspectives_enabled.clone())
        }
    }
}

/// State of the console while an organ is loaded.
#[derive(Debug, Clone, Default)]
pub struct ConsoleState {
    pub engaged_stops: BTreeSet<usize>,
    pub engaged_couplers: BTreeSet<usize>,
    /// 0.0 = closed, 1.0 = open, per enclosure.
    pub enclosure_positions: Vec<f32>,
    pub perspective_levels: Vec<f32>,
    /// Perspectives wanted at the next load (may differ from what is loaded).
    pub perspectives_enabled: Vec<bool>,
    /// MIDI channel per manual.
    pub manual_channels: Vec<Option<u8>>,
    /// Keys held per manual (note -> velocity).
    held: Vec<BTreeMap<u8, u8>>,
    /// What the router has told the audio engine to sound.
    sounding: BTreeSet<(usize, u8)>,
    /// Registrations the user stored into combinations.
    pub captured: HashMap<String, Vec<(ConsoleElement, bool)>>,
    pub capture_armed: bool,
}

/// A full registration, used by combinations and presets.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Registration {
    pub stops: BTreeSet<usize>,
    pub couplers: BTreeSet<usize>,
    pub tremulants: BTreeSet<String>,
}

impl ConsoleState {
    /// Initial state for an organ: the definition's defaults overlaid with
    /// what was saved for it.
    pub fn new(organ: &Organ, settings: &ConsoleSettings) -> Self {
        let mut state = Self {
            enclosure_positions: vec![1.0; organ.enclosures.len()],
            perspective_levels: vec![1.0; organ.perspectives.len()],
            perspectives_enabled: organ.perspectives.iter().map(|p| p.loaded).collect(),
            manual_channels: vec![None; organ.manuals.len()],
            held: vec![BTreeMap::new(); organ.manuals.len()],
            ..Default::default()
        };

        // Channels: saved assignment, else the definition's hint, else the
        // first free channel in manual order.
        let mut used: BTreeSet<u8> = BTreeSet::new();
        for (i, manual) in organ.manuals.iter().enumerate() {
            let wanted = settings
                .manual_channels
                .get(&manual.id)
                .copied()
                .or(manual.midi_channel_hint)
                .filter(|c| *c < 16 && !used.contains(c));
            state.manual_channels[i] = wanted;
            used.extend(wanted);
        }
        for channel in state.manual_channels.iter_mut().filter(|c| c.is_none()) {
            if let Some(free) = (0..16u8).find(|c| !used.contains(c)) {
                *channel = Some(free);
                used.insert(free);
            }
        }

        // Registration: saved one if there is any, else the defaults.
        let has_saved = !settings.engaged_stops.is_empty() || !settings.engaged_couplers.is_empty();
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
        for (i, enclosure) in organ.enclosures.iter().enumerate() {
            if let Some(position) = settings.enclosures.get(&enclosure.id) {
                state.enclosure_positions[i] = position.clamp(0.0, 1.0);
            }
        }
        for (i, perspective) in organ.perspectives.iter().enumerate() {
            if let Some(level) = settings.perspective_levels.get(&perspective.name) {
                state.perspective_levels[i] = level.clamp(0.0, 2.0);
            }
        }
        if !settings.perspectives_enabled.is_empty() {
            let selection = settings.perspective_selection();
            let names: Vec<String> = organ.perspectives.iter().map(|p| p.name.clone()).collect();
            state.perspectives_enabled = selection.resolve(&names, 0);
        }
        for (id, saved) in &settings.captured {
            state
                .captured
                .insert(id.clone(), registration_elements(organ, saved));
        }
        state
    }

    /// Writes the parts worth keeping into `settings`.
    pub fn store(&self, organ: &Organ, settings: &mut ConsoleSettings) {
        settings.manual_channels = organ
            .manuals
            .iter()
            .zip(&self.manual_channels)
            .filter_map(|(m, c)| Some((m.id.clone(), (*c)?)))
            .collect();
        settings.engaged_stops = self
            .engaged_stops
            .iter()
            .filter_map(|&i| organ.stops.get(i))
            .filter(|s| !s.default_engaged)
            .map(|s| s.id_str.clone())
            .collect();
        settings.engaged_couplers = self
            .engaged_couplers
            .iter()
            .filter_map(|&i| organ.couplers.get(i))
            .map(|c| c.id.clone())
            .collect();
        settings.enclosures = organ
            .enclosures
            .iter()
            .zip(&self.enclosure_positions)
            .map(|(e, p)| (e.id.clone(), *p))
            .collect();
        settings.perspective_levels = organ
            .perspectives
            .iter()
            .zip(&self.perspective_levels)
            .map(|(p, l)| (p.name.clone(), *l))
            .collect();
        settings.perspectives_enabled = organ
            .perspectives
            .iter()
            .zip(&self.perspectives_enabled)
            .filter(|(_, on)| **on)
            .map(|(p, _)| p.name.clone())
            .collect();
        settings.captured = self
            .captured
            .iter()
            .map(|(id, elements)| (id.clone(), saved_registration(organ, elements)))
            .collect();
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

    pub fn release_manual(&mut self, manual: usize) {
        if let Some(keys) = self.held.get_mut(manual) {
            keys.clear();
        }
    }

    pub fn release_all_keys(&mut self) {
        for keys in &mut self.held {
            keys.clear();
        }
    }

    /// Forgets what is sounding without producing note-offs (used after the
    /// engine was told to silence everything).
    pub fn forget_sounding(&mut self) {
        self.sounding.clear();
    }

    pub fn held_keys(&self, manual: usize) -> impl Iterator<Item = u8> + '_ {
        self.held.get(manual).into_iter().flat_map(|k| k.keys().copied())
    }

    /// Every (stop, note) that should sound for the keys currently held.
    fn wanted(&self, organ: &Organ) -> BTreeMap<(usize, u8), u8> {
        let mut wanted = BTreeMap::new();
        for (manual, keys) in self.held.iter().enumerate() {
            for (&note, &velocity) in keys {
                let mut visited = vec![manual];
                self.route(organ, manual, note as i16, velocity, 0, &mut visited, &mut wanted);
            }
        }
        wanted
    }

    /// Sends one key of `manual` to its own divisions and through its couplers.
    #[allow(clippy::too_many_arguments)]
    fn route(
        &self,
        organ: &Organ,
        manual: usize,
        note: i16,
        velocity: u8,
        depth: usize,
        visited: &mut Vec<usize>,
        wanted: &mut BTreeMap<(usize, u8), u8>,
    ) {
        let Some(manual_def) = organ.manuals.get(manual) else {
            return;
        };
        let couplers: Vec<_> = organ
            .couplers
            .iter()
            .enumerate()
            .filter(|(i, c)| c.source_manual == manual && self.engaged_couplers.contains(i))
            .map(|(_, c)| c)
            .collect();

        if !couplers.iter().any(|c| c.unison_off) {
            for &division in &manual_def.division_indices {
                self.sound_division(organ, division, note, velocity, wanted);
            }
        }
        for coupler in couplers.iter().filter(|c| !c.unison_off) {
            if note < coupler.first_note as i16
                || (coupler.key_count > 0
                    && note >= coupler.first_note as i16 + coupler.key_count as i16)
            {
                continue;
            }
            let shifted = note + coupler.key_shift;
            self.sound_division(organ, coupler.dest_division, shifted, velocity, wanted);
            if let Some(next) = coupler.chain_manual {
                if depth < MAX_COUPLER_CHAIN && !visited.contains(&next) {
                    visited.push(next);
                    // Only the couplers of the next manual: its own divisions
                    // were just sounded through `dest_division`.
                    self.route_couplers_only(organ, next, shifted, velocity, depth + 1, visited, wanted);
                    visited.pop();
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn route_couplers_only(
        &self,
        organ: &Organ,
        manual: usize,
        note: i16,
        velocity: u8,
        depth: usize,
        visited: &mut Vec<usize>,
        wanted: &mut BTreeMap<(usize, u8), u8>,
    ) {
        for (i, coupler) in organ.couplers.iter().enumerate() {
            if coupler.source_manual != manual
                || coupler.unison_off
                || !self.engaged_couplers.contains(&i)
            {
                continue;
            }
            let shifted = note + coupler.key_shift;
            self.sound_division(organ, coupler.dest_division, shifted, velocity, wanted);
            if let Some(next) = coupler.chain_manual {
                if depth < MAX_COUPLER_CHAIN && !visited.contains(&next) {
                    visited.push(next);
                    self.route_couplers_only(organ, next, shifted, velocity, depth + 1, visited, wanted);
                    visited.pop();
                }
            }
        }
    }

    fn sound_division(
        &self,
        organ: &Organ,
        division: usize,
        note: i16,
        velocity: u8,
        wanted: &mut BTreeMap<(usize, u8), u8>,
    ) {
        if !(0..=127).contains(&note) {
            return;
        }
        let Some(division) = organ.divisions.get(division) else {
            return;
        };
        for &stop in &division.stop_indices {
            if self.engaged_stops.contains(&stop) {
                wanted.entry((stop, note as u8)).or_insert(velocity);
            }
        }
    }

    /// Compares what should sound with what does and returns the difference.
    /// A pipe reached both directly and through a coupler is started once
    /// and only released when nothing holds it any more.
    pub fn sync(&mut self, organ: &Organ) -> Vec<NoteChange> {
        let wanted = self.wanted(organ);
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
        let mut elements: Vec<(ConsoleElement, bool)> = Vec::new();
        let scope: Option<usize> = match combination.kind {
            CombinationKind::General => None,
            CombinationKind::Divisional(manual) => Some(manual),
        };
        let divisions: Option<&Vec<usize>> =
            scope.and_then(|m| organ.manuals.get(m)).map(|m| &m.division_indices);
        for (i, _) in organ.stops.iter().enumerate() {
            let in_scope = divisions.is_none_or(|ds| {
                ds.iter()
                    .any(|&d| organ.divisions.get(d).is_some_and(|d| d.stop_indices.contains(&i)))
            });
            if in_scope {
                elements.push((ConsoleElement::Stop(i), self.engaged_stops.contains(&i)));
            }
        }
        for (i, coupler) in organ.couplers.iter().enumerate() {
            if scope.is_none_or(|m| coupler.source_manual == m) {
                elements.push((ConsoleElement::Coupler(i), self.engaged_couplers.contains(&i)));
            }
        }
        let mut tremulant_ids: Vec<&String> = organ.tremulants.keys().collect();
        tremulant_ids.sort();
        for id in tremulant_ids {
            let in_scope = divisions.is_none_or(|ds| {
                ds.iter()
                    .any(|&d| organ.divisions.get(d).is_some_and(|d| d.tremulant_ids.contains(id)))
            });
            if in_scope {
                elements.push((ConsoleElement::Tremulant(id.clone()), tremulants.contains(id)));
            }
        }
        self.captured.insert(combination.id.clone(), elements);
    }

    /// Gain of an enclosure for its current position.
    pub fn enclosure_gain(&self, organ: &Organ, index: usize) -> f32 {
        let position = self.enclosure_positions.get(index).copied().unwrap_or(1.0);
        let min = organ.enclosures.get(index).map_or(1.0, |e| e.min_level);
        min + (1.0 - min) * position.clamp(0.0, 1.0)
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

fn registration_elements(organ: &Organ, saved: &SavedRegistration) -> Vec<(ConsoleElement, bool)> {
    let mut elements = Vec::new();
    for (i, stop) in organ.stops.iter().enumerate() {
        elements.push((ConsoleElement::Stop(i), saved.stops.contains(&stop.id_str)));
    }
    for (i, coupler) in organ.couplers.iter().enumerate() {
        elements.push((ConsoleElement::Coupler(i), saved.couplers.contains(&coupler.id)));
    }
    for id in organ.tremulants.keys() {
        elements.push((ConsoleElement::Tremulant(id.clone()), saved.tremulants.contains(id)));
    }
    elements
}

fn saved_registration(organ: &Organ, elements: &[(ConsoleElement, bool)]) -> SavedRegistration {
    let mut saved = SavedRegistration::default();
    for (element, on) in elements {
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
        }
    }
    saved
}

// --- View model shared by the three user interfaces ---

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ItemView {
    pub index: usize,
    pub name: String,
    pub active: bool,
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
    pub name: String,
    pub is_pedal: bool,
    /// MIDI channel 0-15.
    pub channel: Option<u8>,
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
    pub name: String,
    pub position: f32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PerspectiveView {
    pub index: usize,
    pub name: String,
    pub level: f32,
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
    pub organ_mode: bool,
    pub manuals: Vec<ManualView>,
    pub generals: Vec<ItemView>,
    pub enclosures: Vec<EnclosureView>,
    pub perspectives: Vec<PerspectiveView>,
    pub capture_armed: bool,
    pub needs_reload: bool,
    /// Set while a MIDI-learn request waits for its event.
    pub learning: Option<LearnView>,
}

impl ConsoleState {
    pub fn view(&self, organ: &Organ, organ_mode: bool, tremulants: &BTreeSet<String>) -> ConsoleView {
        let combination_item = |index: usize| ItemView {
            index,
            name: organ.combinations[index].name.clone(),
            active: false,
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
                            name: organ.stops[si].name.clone(),
                            active: self.engaged_stops.contains(&si),
                            binding: None,
                        });
                    }
                    for id in &division.tremulant_ids {
                        if !tremulant_ids.contains(id) {
                            tremulant_ids.push(id.clone());
                        }
                    }
                }
                ManualView {
                    index,
                    name: manual.name.clone(),
                    is_pedal: manual.is_pedal,
                    channel: self.manual_channels.get(index).copied().flatten(),
                    stops,
                    couplers: organ
                        .couplers
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| c.source_manual == index)
                        .map(|(i, c)| ItemView {
                            index: i,
                            name: c.name.clone(),
                            active: self.engaged_couplers.contains(&i),
                            binding: None,
                        })
                        .collect(),
                    tremulants: tremulant_ids
                        .iter()
                        .filter_map(|id| {
                            Some(TremulantView {
                                id: id.clone(),
                                name: organ.tremulants.get(id)?.name.clone(),
                                active: tremulants.contains(id),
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
            organ_mode,
            manuals,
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
                    name: e.name.clone(),
                    position: self.enclosure_positions.get(index).copied().unwrap_or(1.0),
                })
                .collect(),
            perspectives: organ
                .perspectives
                .iter()
                .enumerate()
                .map(|(index, p)| PerspectiveView {
                    index,
                    name: p.name.clone(),
                    level: self.perspective_levels.get(index).copied().unwrap_or(1.0),
                    loaded: p.loaded,
                    enabled: self.perspectives_enabled.get(index).copied().unwrap_or(p.loaded),
                })
                .collect(),
            capture_armed: self.capture_armed,
            needs_reload: self.needs_reload(organ),
            learning: None,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::organ::{Combination, Coupler, Division, Enclosure, Manual, Perspective, Stop};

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
            }],
            perspectives: vec![
                Perspective {
                    name: "front".into(),
                    loaded: true,
                },
                Perspective {
                    name: "rear".into(),
                    loaded: false,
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
        s.perspectives_enabled[1] = true;
        assert!(s.needs_reload(&organ));

        let mut settings = ConsoleSettings::default();
        s.store(&organ, &mut settings);
        assert_eq!(settings.perspectives_enabled, ["front", "rear"]);
        assert_eq!(
            settings.perspective_selection(),
            PerspectiveSelection::Named(vec!["front".into(), "rear".into()])
        );
    }

    #[test]
    fn view_groups_everything_by_manual() {
        let organ = test_organ();
        let mut s = state(&organ);
        s.engaged_stops.insert(3);
        s.key_down(1, 60, 100);
        let view = s.view(&organ, true, &BTreeSet::new());
        assert!(view.available && view.organ_mode);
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
