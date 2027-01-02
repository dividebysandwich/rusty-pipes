//! What the player changes about the console of an organ: manuals of their own, which play
//! stops of the others, crescendo pedals, and the order of the manuals and pedals.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::app::{AppMessage, WsMessage};
use crate::app_state::AppState;
use crate::combinations::MAX_BUTTONS;
use crate::crescendo::AddedPedal;
use crate::midi_file::{FileManuals, suggest_file_manuals};
use crate::organ::{ConsoleElement, Division, Enclosure, Manual, Organ, Rank, Stop};

/// As many as most keyboards have, from C2 on.
const FIRST_NOTE: u8 = 36;
const KEY_COUNT: u8 = 61;

/// A manual that the player has added to the organ.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AddedManual {
    /// Never used again once the manual is removed, as others may still refer to it.
    pub id: String,
    pub name: String,
    /// IDs of the stops of the organ that can be drawn on it.
    pub stops: Vec<String>,
}

/// Kept with the other settings of the console.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ConsoleLayout {
    pub added_manuals: Vec<AddedManual>,
    pub added_pedals: Vec<AddedPedal>,
    /// Crescendo pedals of the organ whose steps the player has changed, by the IDs of their
    /// enclosures.
    pub changed_crescendos: Vec<AddedPedal>,
    /// How many of both were ever added
    pub added_count: u32,
    /// IDs from the lowest to the highest manual. Empty for the order of the organ.
    pub manual_order: Vec<String>,
    /// IDs from left to right. Empty for the order of the organ.
    pub pedal_order: Vec<String>,
}

/// Those without a place are at the end.
fn sort_by_place(indices: &mut [usize], order: &[String], id_of: impl Fn(usize) -> String) {
    indices.sort_by_cached_key(|&index| {
        let id = id_of(index);
        let place = order.iter().position(|other| *other == id);
        (place.unwrap_or(usize::MAX), index)
    });
}

/// The IDs to save for an order, or an error unless it has every ID once. An order that is
/// empty or the usual one is saved as an empty list.
fn to_order(wanted: Vec<String>, usual: Vec<String>) -> Result<Vec<String>> {
    let sorted: BTreeSet<&String> = wanted.iter().collect();
    let is_complete = wanted.len() == usual.len() && sorted == usual.iter().collect();
    ensure!(
        wanted.is_empty() || is_complete,
        "Each one has to be in the list once"
    );
    Ok(if wanted == usual { Vec::new() } else { wanted })
}

/// The manuals from the lowest to the highest one, without pedalboards.
fn list_usual_manuals(organ: &Organ) -> Vec<usize> {
    let manuals = organ.manuals.iter().enumerate();
    let manuals = manuals.filter(|(_, manual)| !manual.is_pedal);
    manuals.map(|(index, _)| index).collect()
}

/// The pedals that are in the lists, without the sliders for settings.
fn list_usual_pedals(organ: &Organ) -> Vec<usize> {
    let pedals = organ.enclosures.iter().enumerate();
    let pedals = pedals.filter(|(_, pedal)| !pedal.is_unlisted && pedal.setting.is_none());
    pedals.map(|(index, _)| index).collect()
}

impl ConsoleLayout {
    pub fn list_manuals(&self, organ: &Organ) -> Vec<usize> {
        let mut manuals = list_usual_manuals(organ);
        sort_by_place(&mut manuals, &self.manual_order, |i| {
            organ.manuals[i].id.clone()
        });
        manuals
    }

    pub fn list_pedals(&self, organ: &Organ) -> Vec<usize> {
        let mut pedals = list_usual_pedals(organ);
        sort_by_place(&mut pedals, &self.pedal_order, |i| {
            organ.enclosures[i].id.clone()
        });
        pedals
    }
}

impl Organ {
    /// A copy with the manuals and pedals of this layout instead of those that were added before.
    /// They come after the ones of the organ, and their stops after its stops, so that nothing
    /// else moves.
    ///
    /// Each stop that is picked for a manual gets a second knob there, which is drawn on its own.
    /// The copy has no pipes: only the sound engine needs them, and it has the original.
    pub fn with_additions(&self, layout: &ConsoleLayout) -> Organ {
        let ranks = self.ranks.iter().map(|(id, rank)| {
            let rank = Rank {
                name: rank.name.clone(),
                id_str: rank.id_str.clone(),
                division_id: rank.division_id.clone(),
                windchest_group_id: rank.windchest_group_id.clone(),
                enclosures: Arc::clone(&rank.enclosures),
                probes: Arc::clone(&rank.probes),
                pipes: HashMap::new(),
                ..*rank
            };
            (id.clone(), rank)
        });
        let is_own = |stop: &&Stop| stop.copy_of.is_none();
        let mut stops: Vec<Stop> = self.stops.iter().filter(is_own).cloned().collect();
        let own_stop_count = stops.len();
        let mut manuals = self.manuals.clone();
        manuals.retain(|manual| !manual.is_added);
        // Each added manual has one of its own
        let added_before = self.manuals.len() - manuals.len();
        let mut divisions = self.divisions[..self.divisions.len() - added_before].to_vec();
        for manual in &layout.added_manuals {
            let first_stop = stops.len();
            for id in &manual.stops {
                let own = &stops[..own_stop_count];
                let Some(index) = own.iter().position(|stop| stop.id_str == *id) else {
                    log::warn!("{} has no stop {} any more", self.name, id);
                    continue;
                };
                stops.push(Stop {
                    id_str: format!("{}/{}", manual.id, id),
                    copy_of: Some(index),
                    default_engaged: false,
                    follows: None,
                    knob: None,
                    ..stops[index].clone()
                });
            }
            manuals.push(Manual {
                id: manual.id.clone(),
                name: manual.name.clone(),
                short_name: manual.name.clone(),
                is_pedal: false,
                is_added: true,
                first_midi_note: FIRST_NOTE,
                key_count: KEY_COUNT,
                division_indices: vec![divisions.len()],
                midi_channel_hint: None,
            });
            divisions.push(Division {
                id: manual.id.clone(),
                name: manual.name.clone(),
                stop_indices: (first_stop..stops.len()).collect(),
                tremulant_ids: Vec::new(),
            });
        }
        let mut enclosures = self.enclosures.clone();
        enclosures.retain(|pedal| !pedal.is_added);
        enclosures.extend(layout.added_pedals.iter().map(|pedal| Enclosure {
            id: pedal.id.clone(),
            name: pedal.name.clone(),
            min_level: 1.0,
            is_added: true,
            ..Default::default()
        }));
        // The switches of the console leave the stops alone if the player has changed the steps
        let mut switch_network = self.switch_network.clone();
        if let Some(network) = &mut switch_network {
            let is_changed =
                |e: &&Enclosure| layout.changed_crescendos.iter().any(|c| c.id == e.id);
            let changed = self.enclosures.iter().filter(is_changed);
            let controls: Vec<usize> = changed.filter_map(|e| e.control).collect();
            network.replace_crescendos(&controls);
        }
        // What combinations leave alone, they leave alone on the added manuals as well
        let with_copies = |elements: &HashSet<ConsoleElement>| {
            let is_stop = |element: &&ConsoleElement| matches!(element, ConsoleElement::Stop(_));
            let others = elements.iter().filter(|element| !is_stop(element)).cloned();
            let stops = stops.iter().enumerate().filter(|(index, stop)| {
                elements.contains(&ConsoleElement::Stop(stop.copy_of.unwrap_or(*index)))
            });
            let stops = stops.map(|(index, _)| ConsoleElement::Stop(index));
            others.chain(stops).collect()
        };
        let unstored_in_generals = with_copies(&self.unstored_in_generals);
        let unstored_in_divisionals = with_copies(&self.unstored_in_divisionals);
        Organ {
            name: self.name.clone(),
            stops,
            ranks: ranks.collect(),
            windchest_groups: self.windchest_groups.clone(),
            tremulants: self.tremulants.clone(),
            base_path: self.base_path.clone(),
            cache_path: self.cache_path.clone(),
            sample_cache: None,
            metadata_cache: None,
            manuals,
            divisions,
            couplers: self.couplers.clone(),
            switches: self.switches.clone(),
            switch_network,
            key_switches: self.key_switches.clone(),
            shared_switches: self.shared_switches.clone(),
            blower: self.blower,
            unstored_in_generals,
            unstored_in_divisionals,
            enclosures,
            crescendos: self.crescendos.clone(),
            voicing: self.voicing.clone(),
            stepper: self.stepper,
            wind: self.wind.clone(),
            perspectives: self.perspectives.clone(),
            combinations: self.combinations.clone(),
            console_graphics: self.console_graphics.clone(),
        }
    }
}

/// The pedals of the organ whose crescendo is played by others than before: by the switches of the
/// console or by the steps of the player.
fn list_replaced_crescendos(old: &Organ, new: &Organ) -> Vec<usize> {
    let (Some(before), Some(after)) = (&old.switch_network, &new.switch_network) else {
        return Vec::new();
    };
    let pedals = old.enclosures.iter().enumerate();
    pedals
        .filter(|(_, pedal)| old.find_crescendo(&pedal.id).is_some())
        .filter_map(|(index, pedal)| Some((index, pedal.control?)))
        .filter(|(_, c)| before.is_crescendo_replaced(*c) != after.is_crescendo_replaced(*c))
        .map(|(index, _)| index)
        .collect()
}

impl AppState {
    /// Adds a manual without stops and returns its ID.
    pub fn add_manual(&mut self, name: String, audio_tx: &Sender<AppMessage>) -> String {
        let layout = &mut self.console.layout;
        layout.added_count += 1;
        let id = format!("added{}", layout.added_count);
        layout.added_manuals.push(AddedManual {
            id: id.clone(),
            name,
            stops: Vec::new(),
        });
        self.layout_changed(audio_tx);
        id
    }

    fn find_added_manual(&mut self, id: &str) -> Result<&mut AddedManual> {
        let mut added = self.console.layout.added_manuals.iter_mut();
        added
            .find(|manual| manual.id == id)
            .context("No manual with this ID was added")
    }

    /// Changes the name of an added manual, or the stops of the organ that it plays.
    pub fn change_manual(
        &mut self,
        id: &str,
        name: Option<String>,
        stops: Option<BTreeSet<usize>>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        let to_id = |index: usize| {
            let stop = organ.stops.get(index).filter(|stop| stop.copy_of.is_none());
            Ok(stop.context("The organ has no such stop")?.id_str.clone())
        };
        let stops: Option<Vec<String>> = stops
            .map(|stops| stops.into_iter().map(to_id).collect::<Result<_>>())
            .transpose()?;
        let manual = self.find_added_manual(id)?;
        if let Some(name) = name {
            manual.name = name;
        }
        if let Some(stops) = stops {
            manual.stops = stops;
        }
        self.layout_changed(audio_tx);
        Ok(())
    }

    /// Removes an added manual with everything that was saved for it.
    pub fn remove_manual(&mut self, id: &str, audio_tx: &Sender<AppMessage>) -> Result<()> {
        self.find_added_manual(id)?;
        let layout = &mut self.console.layout;
        layout.added_manuals.retain(|manual| manual.id != *id);
        layout.manual_order.retain(|other| other != id);
        self.layout_changed(audio_tx);
        self.combinations.remove_manual(id);
        self.current_divisionals.remove(id);
        self.combinations_changed();
        self.midi_control_map.remove_manual(id);
        self.save_midi_control_map();
        self.ws_broadcast(WsMessage::ControlsChanged);
        Ok(())
    }

    /// Builds the console again and finds everything in it by its ID.
    pub fn layout_changed(&mut self, audio_tx: &Sender<AppMessage>) {
        let organ = self.organ.with_additions(&self.console.layout);
        let ids = |organ: &Organ| {
            let stops = organ.stops.iter().map(|stop| stop.id_str.clone());
            let manuals = organ.manuals.iter().map(|manual| manual.id.clone());
            let pedals = organ.enclosures.iter().map(|pedal| pedal.id.clone());
            (
                stops.collect::<Vec<_>>(),
                manuals.collect::<Vec<_>>(),
                pedals.collect::<Vec<_>>(),
            )
        };
        // The pedals of the organ keep their places
        let replaced = list_replaced_crescendos(&self.organ, &organ);
        let drawn = self.console.close_crescendos(&self.organ, &replaced);
        if ids(&organ) != ids(&self.organ) {
            // The numbers that wait for an input or a key may belong to others now
            self.cancel_console_learn();
            self.release_file_keys(None, audio_tx);
            self.console.release_all_keys();
            let find = |index: &usize| {
                let id = &self.organ.manuals.get(*index)?.id;
                organ.manuals.iter().position(|manual| manual.id == *id)
            };
            self.keyboard_manual = find(&self.keyboard_manual).unwrap_or(0);
            // A channel whose manual is gone goes where it would in a file that is just opened
            let usual = match self.is_midi_file_recording {
                true => FileManuals::new(),
                false => suggest_file_manuals(&organ, &self.midi_file_channels),
            };
            let routes = std::mem::take(&mut self.midi_file_manuals).into_iter();
            let routes = routes.filter_map(|(channel, manual)| {
                let found = manual.as_ref().map(find);
                match found {
                    Some(None) => Some((channel, *usual.get(&channel)?)),
                    found => Some((channel, found.flatten())),
                }
            });
            self.midi_file_manuals = routes.collect();
            self.console.move_to(&self.organ, &organ);
        }
        // The crescendo pedals forget the stops of added manuals that are gone
        for stop in self.organ.stops.iter().filter(|s| s.copy_of.is_some()) {
            if !organ.stops.iter().any(|other| other.id_str == stop.id_str) {
                let layout = &mut self.console.layout;
                let pedals = layout.added_pedals.iter_mut();
                for pedal in pedals.chain(&mut layout.changed_crescendos) {
                    pedal.stops.remove(&stop.id_str);
                }
            }
        }
        self.organ = Arc::new(organ);
        let organ = Arc::clone(&self.organ);
        self.console.open_crescendos(&organ, &replaced, &drawn);
        if !replaced.is_empty() {
            self.follow_switches(audio_tx);
        }
        self.update_assigned_inputs();
        self.sync_console(audio_tx);
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
        self.ws_broadcast(WsMessage::MidiFileChanged);
        self.ws_broadcast(WsMessage::CombinationsChanged);
    }

    /// Places the manuals on the page, given from the lowest to the highest one. None at all
    /// bring back the order of the organ.
    pub fn set_manual_order(&mut self, ids: Vec<String>) -> Result<()> {
        let usual = list_usual_manuals(&self.organ).into_iter();
        let usual = usual.map(|index| self.organ.manuals[index].id.clone());
        self.console.layout.manual_order = to_order(ids, usual.collect())?;
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
        Ok(())
    }

    /// The same for the pedals from left to right.
    pub fn set_pedal_order(&mut self, ids: Vec<String>) -> Result<()> {
        let usual = list_usual_pedals(&self.organ).into_iter();
        let usual = usual.map(|index| self.organ.enclosures[index].id.clone());
        self.console.layout.pedal_order = to_order(ids, usual.collect())?;
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
        Ok(())
    }

    /// How many buttons the page shows for the combinations from 1 on.
    pub fn set_general_count(&mut self, count: u8) {
        self.combinations.general_count = count.min(MAX_BUTTONS);
        self.combinations_changed();
    }

    /// The same for the combinations of one manual.
    pub fn set_divisional_count(&mut self, manual: &str, count: u8) -> Result<()> {
        let mut manuals = self.organ.manuals.iter();
        let manual = manuals.find(|m| m.id == manual).context("No such manual")?;
        let counts = &mut self.combinations.divisional_counts;
        counts.insert(manual.id.clone(), count.min(MAX_BUTTONS));
        self.combinations_changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_leave_the_same_stops_alone_on_an_added_manual() {
        let stop = |id: &str| Stop {
            id_str: id.to_string(),
            ..Default::default()
        };
        let organ = Organ {
            stops: vec![stop("a"), stop("b")],
            unstored_in_generals: [ConsoleElement::Stop(1)].into(),
            ..Default::default()
        };
        let solo = |stops: &[&str]| ConsoleLayout {
            added_manuals: vec![AddedManual {
                id: "added1".to_string(),
                stops: stops.iter().map(|id| id.to_string()).collect(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let organ = organ.with_additions(&solo(&["a", "b"]));
        let both = [ConsoleElement::Stop(1), ConsoleElement::Stop(3)];
        assert_eq!(organ.unstored_in_generals, both.into());
        // The copies of before don't count
        let organ = organ.with_additions(&solo(&["b", "a"]));
        let both = [ConsoleElement::Stop(1), ConsoleElement::Stop(2)];
        assert_eq!(organ.unstored_in_generals, both.into());
        assert!(organ.unstored_in_divisionals.is_empty());
    }
}
