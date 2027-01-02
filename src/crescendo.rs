//! Crescendo pedals: those that the player adds to an organ, and those of the organ with steps
//! that the player has changed. The further one is open, the later the step that plays together
//! with the stops that are drawn.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::app::{AppMessage, WsMessage};
use crate::app_state::AppState;
use crate::crescendo_order::{RankedStop, spread};
use crate::organ::{Coupler, Enclosure, Organ};
use crate::switch_network::CONTROL_MAX;

pub const MAX_STEPS: u8 = 60;

/// The steps that something plays in, by its ID.
type StepsById = BTreeMap<String, BTreeSet<u8>>;

/// Where the steps of a pedal are on its way.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct StepScale {
    pub step_count: u8,
    /// Where each step begins, as a MIDI value, for a crescendo of the organ. Empty if the steps
    /// divide the way evenly.
    pub starts: Vec<u8>,
}

impl Default for StepScale {
    fn default() -> Self {
        Self {
            step_count: 10,
            starts: Vec::new(),
        }
    }
}

impl StepScale {
    /// The step at a position from 0 to 1, or 0 while the pedal is closed.
    pub fn find_step(&self, position: f32) -> u8 {
        let value = (position * CONTROL_MAX).round();
        let step = match self.starts.is_empty() {
            // The position of a step can be a little above it after rounding
            true => (position * f32::from(self.step_count) - 0.001).ceil() as u8,
            false => self
                .starts
                .iter()
                .filter(|s| f32::from(**s) <= value)
                .count() as u8,
        };
        step.min(self.step_count)
    }

    /// Where the pedal has to stand for a step.
    pub fn find_position(&self, step: u8) -> f32 {
        let value = match self.starts.get(usize::from(step).wrapping_sub(1)) {
            Some(start) => f32::from(*start),
            None => {
                let part = f32::from(step) / f32::from(self.step_count.max(1));
                (CONTROL_MAX * part).floor()
            }
        };
        (value / CONTROL_MAX).clamp(0.0, 1.0)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AddedPedal {
    /// Never used again once the pedal is removed, as others may still refer to it.
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub scale: StepScale,
    /// Steps count from 1.
    pub stops: StepsById,
    pub couplers: StepsById,
}

/// What a step of a crescendo changes: a stop or a coupler, by its ID.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StepTarget<'a> {
    Stop(&'a str),
    Coupler(&'a str),
}

/// Indices of the stops and couplers that crescendo pedals play.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Played {
    pub stops: BTreeSet<usize>,
    pub couplers: BTreeSet<usize>,
}

/// Switches something from one step on, until it has been the same anyway.
fn switch_from(steps: &mut BTreeSet<u8>, from: u8, active: bool, step_count: u8) {
    for step in from..=step_count {
        let is_changed = match active {
            true => steps.insert(step),
            false => steps.remove(&step),
        };
        if !is_changed {
            break;
        }
    }
}

impl AddedPedal {
    /// The step at a position from 0 to 1, or none while the pedal is closed.
    pub fn find_step(&self, position: f32) -> Option<u8> {
        Some(self.scale.find_step(position)).filter(|step| *step > 0)
    }

    fn check_step(&self, step: u8) -> Result<()> {
        let has_step = (1..=self.scale.step_count).contains(&step);
        ensure!(has_step, "The pedal has no step {}", step);
        Ok(())
    }

    pub fn set(&mut self, target: StepTarget, step: u8, active: bool) {
        let (rows, id) = match target {
            StepTarget::Stop(id) => (&mut self.stops, id),
            StepTarget::Coupler(id) => (&mut self.couplers, id),
        };
        let steps = rows.entry(id.to_string()).or_default();
        switch_from(steps, step, active, self.scale.step_count);
        if steps.is_empty() {
            rows.remove(id);
        }
    }

    /// Makes a step sound like the stops and couplers that are given, together with the steps
    /// after it that were the same. Later ones that differ were set on purpose and stay.
    pub fn take(&mut self, step: u8, stops: &BTreeSet<String>, couplers: &BTreeSet<String>) {
        let last = (step..=self.scale.step_count)
            .take_while(|&other| self.is_same_step(step, other))
            .last()
            .unwrap_or(step);
        for (rows, taken) in [(&mut self.stops, stops), (&mut self.couplers, couplers)] {
            for id in taken {
                rows.entry(id.clone()).or_default();
            }
            rows.retain(|id, steps| {
                match taken.contains(id) {
                    true => steps.extend(step..=last),
                    false => steps.retain(|other| !(step..=last).contains(other)),
                }
                !steps.is_empty()
            });
        }
    }

    fn is_same_step(&self, a: u8, b: u8) -> bool {
        let mut rows = self.stops.values().chain(self.couplers.values());
        rows.all(|steps| steps.contains(&a) == steps.contains(&b))
    }

    /// Replaces all steps by stops that each play from a step on.
    pub fn fill(&mut self, stops: Vec<(String, u8)>) {
        let last = self.scale.step_count;
        let stops = stops.into_iter().filter(|(_, from)| *from <= last);
        self.stops = stops
            .map(|(id, from)| (id, (from..=last).collect()))
            .collect();
        self.couplers.clear();
    }

    /// New steps sound like the last one.
    pub fn set_step_count(&mut self, count: u8) {
        let last = self.scale.step_count;
        if count == last {
            return;
        }
        self.scale = StepScale {
            step_count: count,
            starts: Vec::new(),
        };
        for rows in [&mut self.stops, &mut self.couplers] {
            rows.retain(|_, steps| {
                if steps.contains(&last) {
                    steps.extend(last..=count);
                }
                steps.retain(|&step| step <= count);
                !steps.is_empty()
            });
        }
    }
}

impl Played {
    pub fn is_empty(&self) -> bool {
        self.stops.is_empty() && self.couplers.is_empty()
    }
}

impl Organ {
    /// The steps that came with the organ for a crescendo pedal, by the ID of its enclosure.
    pub fn find_crescendo(&self, id: &str) -> Option<&AddedPedal> {
        self.crescendos.iter().find(|pedal| pedal.id == id)
    }

    /// Whether a pedal or slider moves a crescendo, which others may move as well. A setting only
    /// changes how it plays.
    pub fn is_crescendo(&self, enclosure: &Enclosure) -> bool {
        let opens = |control| {
            let network = self.switch_network.as_ref();
            network.is_some_and(|network| !network.list_crescendo_steps(control).is_empty())
        };
        let is_pedal = enclosure.setting.is_none();
        enclosure.is_added || is_pedal && enclosure.control.is_some_and(opens)
    }
}

/// What the pedals play at their positions, which are those of the enclosures of the organ.
pub fn find_played<'a>(
    organ: &Organ,
    pedals: impl Iterator<Item = &'a AddedPedal>,
    positions: &[f32],
) -> Played {
    let mut played = Played::default();
    for pedal in pedals {
        let index = organ.enclosures.iter().position(|e| e.id == pedal.id);
        let position = index.and_then(|index| positions.get(index));
        let Some(step) = position.and_then(|position| pedal.find_step(*position)) else {
            continue;
        };
        let plays = |rows: &StepsById, id: &str| rows.get(id).is_some_and(|s| s.contains(&step));
        let stops = organ.stops.iter().enumerate();
        let stops = stops.filter(|(_, stop)| plays(&pedal.stops, &stop.id_str));
        played.stops.extend(stops.map(|(index, _)| index));
        let couplers = organ.couplers.iter().enumerate();
        let couplers = couplers.filter(|(_, coupler)| plays(&pedal.couplers, &coupler.id));
        played.couplers.extend(couplers.map(|(index, _)| index));
    }
    played
}

impl AppState {
    /// Adds a crescendo pedal without steps and returns its ID.
    pub fn add_pedal(&mut self, name: String, audio_tx: &Sender<AppMessage>) -> String {
        let layout = &mut self.console.layout;
        layout.added_count += 1;
        let id = format!("crescendo{}", layout.added_count);
        layout.added_pedals.push(AddedPedal {
            id: id.clone(),
            name,
            ..Default::default()
        });
        self.layout_changed(audio_tx);
        id
    }

    fn find_added_pedal(&mut self, id: &str) -> Result<&mut AddedPedal> {
        let mut pedals = self.console.layout.added_pedals.iter_mut();
        pedals
            .find(|pedal| pedal.id == id)
            .context("No pedal with this ID was added")
    }

    /// Changes the name of an added pedal, or the number of its steps.
    pub fn change_pedal(
        &mut self,
        id: &str,
        name: Option<String>,
        step_count: Option<u8>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        if let Some(name) = name {
            self.find_added_pedal(id)?.name = name;
            self.layout_changed(audio_tx);
        }
        if let Some(count) = step_count {
            self.change_steps(id, audio_tx, |pedal| {
                pedal.set_step_count(count);
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Changes the steps of a crescendo pedal. Those that came with the organ are replaced by a
    /// copy, but only if the change is possible.
    fn change_steps(
        &mut self,
        id: &str,
        audio_tx: &Sender<AppMessage>,
        change: impl FnOnce(&mut AddedPedal) -> Result<()>,
    ) -> Result<()> {
        let layout = &mut self.console.layout;
        let pedals = layout.added_pedals.iter_mut();
        let mut pedals = pedals.chain(&mut layout.changed_crescendos);
        if let Some(pedal) = pedals.find(|pedal| pedal.id == id) {
            change(pedal)?;
        } else {
            let default = self.organ.find_crescendo(id);
            let default = default.context("This is not a crescendo pedal")?;
            let mut pedal = default.clone();
            change(&mut pedal)?;
            if pedal == *default {
                return Ok(());
            }
            layout.changed_crescendos.push(pedal);
            self.layout_changed(audio_tx);
        }
        self.steps_changed(audio_tx);
        Ok(())
    }

    /// Replaces the steps of a crescendo pedal by all stops, see `crescendo_order::rank_stops`.
    pub fn fill_steps(
        &mut self,
        id: &str,
        ranked: &[RankedStop],
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        // They were ranked a moment ago, and added manuals may have come or gone since
        let to_id =
            |(index, from): (usize, u8)| Some((organ.stops.get(index)?.id_str.clone(), from));
        self.change_steps(id, audio_tx, |pedal| {
            let stops = spread(ranked, pedal.scale.step_count).into_iter();
            pedal.fill(stops.filter_map(to_id).collect());
            Ok(())
        })
    }

    /// Gives a crescendo pedal the steps back that came with the organ.
    pub fn reset_steps(&mut self, id: &str, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let default = self.organ.find_crescendo(id);
        ensure!(default.is_some(), "The organ has no steps for this pedal");
        let changed = &mut self.console.layout.changed_crescendos;
        changed.retain(|pedal| pedal.id != id);
        self.layout_changed(audio_tx);
        Ok(())
    }

    pub fn remove_pedal(&mut self, id: &str, audio_tx: &Sender<AppMessage>) -> Result<()> {
        self.find_added_pedal(id)?;
        let layout = &mut self.console.layout;
        layout.added_pedals.retain(|pedal| pedal.id != id);
        layout.pedal_order.retain(|other| other != id);
        self.layout_changed(audio_tx);
        Ok(())
    }

    /// Switches a stop or coupler of a crescendo pedal from a step on: until the end, or until
    /// the step from which it already is. Couplers on the same knob go along.
    pub fn set_step(
        &mut self,
        id: &str,
        step: u8,
        target: StepTarget,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        self.change_steps(id, audio_tx, |pedal| {
            pedal.check_step(step)?;
            match target {
                StepTarget::Stop(stop) => {
                    let is_known = organ.stops.iter().any(|other| other.id_str == stop);
                    ensure!(is_known, "The organ has no such stop");
                    pedal.set(target, step, active);
                }
                StepTarget::Coupler(coupler) => {
                    let coupler = organ.couplers.iter().find(|other| other.id == coupler);
                    let coupler = coupler.context("The organ has no such coupler")?;
                    let has_same_knob = |other: &&Coupler| {
                        other.id == coupler.id || other.knob.is_some() && other.knob == coupler.knob
                    };
                    for other in organ.couplers.iter().filter(has_same_knob) {
                        pedal.set(StepTarget::Coupler(&other.id), step, active);
                    }
                }
            }
            Ok(())
        })
    }

    /// Takes the stops and couplers that are drawn into a step of a crescendo pedal.
    pub fn take_step(&mut self, id: &str, step: u8, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let organ = Arc::clone(&self.organ);
        // The noise of the keys isn't a part of the registration
        let stops = organ.stops.iter().enumerate();
        let stops =
            stops.filter(|(i, s)| !s.is_key_noise && self.console.is_stop_drawn(&organ, *i));
        let stops = stops.map(|(_, stop)| stop.id_str.clone()).collect();
        let couplers = organ.couplers.iter().enumerate();
        let couplers = couplers.filter(|(i, _)| self.console.is_coupler_drawn(&organ, *i));
        let couplers = couplers.map(|(_, coupler)| coupler.id.clone()).collect();
        self.change_steps(id, audio_tx, |pedal| {
            pedal.check_step(step)?;
            pedal.take(step, &stops, &couplers);
            Ok(())
        })
    }

    fn steps_changed(&mut self, audio_tx: &Sender<AppMessage>) {
        let organ = Arc::clone(&self.organ);
        if self.console.move_crescendos(&organ) {
            self.sync_console(audio_tx);
        }
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pedal_with(step_count: u8) -> AddedPedal {
        AddedPedal {
            scale: StepScale {
                step_count,
                starts: Vec::new(),
            },
            ..Default::default()
        }
    }

    fn steps_of(rows: &StepsById, id: &str) -> Vec<u8> {
        rows.get(id).into_iter().flatten().copied().collect()
    }

    #[test]
    fn reaches_every_step_by_its_position() {
        for step_count in 1..=MAX_STEPS {
            let pedal = pedal_with(step_count);
            assert_eq!(pedal.find_step(0.0), None);
            for step in 1..=step_count {
                let position = pedal.scale.find_position(step);
                assert_eq!(pedal.find_step(position), Some(step));
            }
            // The smallest movement of a real pedal
            assert_eq!(pedal.find_step(1.0 / 127.0), Some(1));
            assert_eq!(pedal.find_step(1.0), Some(step_count));
        }
    }

    #[test]
    fn the_way_of_the_pedal_is_divided_into_its_steps() {
        let pedal = pedal_with(3);
        let found = [0, 1, 42, 43, 84, 85, 127].map(|value| pedal.find_step(value as f32 / 127.0));
        let (a, b, c) = (Some(1), Some(2), Some(3));
        assert_eq!(found, [None, a, a, b, b, c, c]);
    }

    #[test]
    fn steps_of_the_organ_begin_where_its_builder_has_set_them() {
        let scale = StepScale {
            step_count: 3,
            starts: vec![64, 96, 127],
        };
        let found = [0, 63, 64, 95, 96, 126, 127].map(|v| scale.find_step(v as f32 / 127.0));
        assert_eq!(found, [0, 0, 1, 1, 2, 2, 3]);
        for step in 0..=3 {
            assert_eq!(scale.find_step(scale.find_position(step)), step);
        }
        let mut pedal = AddedPedal {
            scale,
            ..Default::default()
        };
        pedal.set_step_count(3);
        assert_eq!(pedal.scale.starts.len(), 3);
        pedal.set_step_count(4);
        assert!(pedal.scale.starts.is_empty());
    }

    #[test]
    fn a_stop_sounds_from_a_step_until_it_is_switched_off() {
        let mut pedal = pedal_with(5);
        for (step, active, expected) in [
            (3, true, vec![3, 4, 5]),
            (5, false, vec![3, 4]),
            (1, true, vec![1, 2, 3, 4]),
            (3, true, vec![1, 2, 3, 4]),
            (2, false, vec![1]),
            (4, true, vec![1, 4, 5]),
            (1, false, vec![4, 5]),
        ] {
            pedal.set(StepTarget::Stop("a"), step, active);
            assert_eq!(steps_of(&pedal.stops, "a"), expected);
        }
        pedal.set(StepTarget::Stop("a"), 4, false);
        assert!(pedal.stops.is_empty());
    }

    #[test]
    fn takes_the_drawn_stops_into_a_step() {
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<BTreeSet<_>>();
        let mut pedal = pedal_with(4);
        pedal.take(1, &ids(&["a"]), &ids(&[]));
        pedal.take(3, &ids(&["a", "b"]), &ids(&["c"]));
        assert_eq!(steps_of(&pedal.stops, "a"), [1, 2, 3, 4]);
        assert_eq!(steps_of(&pedal.stops, "b"), [3, 4]);
        assert_eq!(steps_of(&pedal.couplers, "c"), [3, 4]);
        // What was taken into later steps stays
        pedal.take(2, &ids(&["b"]), &ids(&[]));
        assert_eq!(steps_of(&pedal.stops, "a"), [1, 3, 4]);
        assert_eq!(steps_of(&pedal.stops, "b"), [2, 3, 4]);
        assert_eq!(steps_of(&pedal.couplers, "c"), [3, 4]);
        pedal.take(3, &ids(&[]), &ids(&[]));
        assert_eq!(steps_of(&pedal.stops, "a"), [1]);
        assert!(pedal.couplers.is_empty());
    }

    #[test]
    fn more_steps_sound_like_the_last_one() {
        let mut pedal = pedal_with(3);
        pedal.set(StepTarget::Stop("a"), 3, true);
        pedal.set(StepTarget::Stop("b"), 1, true);
        pedal.set(StepTarget::Stop("b"), 2, false);
        pedal.set_step_count(5);
        assert_eq!(steps_of(&pedal.stops, "a"), [3, 4, 5]);
        assert_eq!(steps_of(&pedal.stops, "b"), [1]);
        pedal.set_step_count(2);
        assert_eq!(pedal.stops.len(), 1);
    }
}
