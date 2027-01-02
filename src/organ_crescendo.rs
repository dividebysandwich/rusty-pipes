//! The crescendo pedals that an organ brings along (Hauptwerk). The switches of its console play
//! them, see `SwitchNetwork`. Here their steps are read, so that the player can change them.

use std::collections::HashSet;

use crate::console_state::{ConsoleSettings, ConsoleState};
use crate::crescendo::{AddedPedal, MAX_STEPS, Played, StepScale};
use crate::organ::Organ;
use crate::switch_network::{CONTROL_MAX, SwitchNetwork};

/// Reads the steps of all crescendos of the organ. Each has the ID of its enclosure.
pub fn add_crescendos(organ: &mut Organ) {
    let stops = organ.stops.iter().filter_map(|s| s.follows.as_ref());
    let couplers = organ.couplers.iter().filter_map(|c| c.follows.as_ref());
    let followed = stops.chain(couplers).flat_map(|logic| &logic.switches);
    if let Some(network) = &mut organ.switch_network {
        network.set_sounding(followed.copied());
    }
    organ.crescendos = read_crescendos(organ);
}

fn read_crescendos(organ: &Organ) -> Vec<AddedPedal> {
    let Some(network) = &organ.switch_network else {
        return Vec::new();
    };
    // The same crescendo can also have a slider on a page of the console. It belongs to the pedal
    // in the lists.
    let pedals = organ.enclosures.iter().enumerate();
    let pedals = pedals.filter(|(_, pedal)| organ.is_crescendo(pedal));
    let mut pedals: Vec<usize> = pedals.map(|(index, _)| index).collect();
    pedals.sort_by_key(|&index| organ.enclosures[index].is_unlisted);
    let mut found = HashSet::new();
    pedals.retain(|&index| {
        let steps = organ.enclosures[index]
            .control
            .map(|c| network.list_crescendo_steps(c));
        steps.is_some_and(|steps| !steps.is_empty() && found.insert(steps))
    });
    pedals
        .into_iter()
        .filter_map(|index| read_crescendo(organ, network, index))
        .collect()
}

/// Moves the pedal of an organ that nobody has touched yet through its stages.
fn read_crescendo(organ: &Organ, network: &SwitchNetwork, index: usize) -> Option<AddedPedal> {
    let enclosure = &organ.enclosures[index];
    let control = enclosure.control.filter(|_| !enclosure.is_fixed)?;
    let mut console = ConsoleState::new(organ, &ConsoleSettings::default());
    for (switch, on) in network.list_crescendo_conditions(control) {
        console.set_switch(organ, switch, on);
    }
    let move_to = |console: &mut ConsoleState, value: u8| {
        console.enclosure_positions[index] = f32::from(value) / CONTROL_MAX;
        console.move_control(organ, index);
        console.advance(organ, None);
        network.find_crescendo_step(control, &console.control_values)
    };
    let list_played = |console: &mut ConsoleState| {
        console.follow_switches(organ);
        Played {
            stops: console.engaged_stops.clone(),
            couplers: console.engaged_couplers.clone(),
        }
    };
    let mut reached = move_to(&mut console, 0);
    let closed = list_played(&mut console);
    // The pedal can move the control with the stages in another range, so each place is tried
    let mut stages = Vec::new();
    for value in 1..=CONTROL_MAX as u8 {
        let step = move_to(&mut console, value);
        if step == reached {
            continue;
        }
        reached = step;
        let played = list_played(&mut console);
        let played = Played {
            stops: &played.stops - &closed.stops,
            couplers: &played.couplers - &closed.couplers,
        };
        stages.push((value, played));
    }
    if stages.iter().all(|(_, played)| played.is_empty()) {
        return None;
    }
    let (scale, steps) = to_steps(stages);
    let mut pedal = AddedPedal {
        id: enclosure.id.clone(),
        name: enclosure.name.clone(),
        scale,
        ..Default::default()
    };
    for (step, played) in (1..).zip(&steps) {
        for &stop in &played.stops {
            let steps = pedal.stops.entry(organ.stops[stop].id_str.clone());
            steps.or_default().insert(step);
        }
        for &coupler in &played.couplers {
            let steps = pedal.couplers.entry(organ.couplers[coupler].id.clone());
            steps.or_default().insert(step);
        }
    }
    Some(pedal)
}

/// Each stage is a step that begins where the builder has set it. If there are too many, they are
/// spread over as many steps as possible.
fn to_steps(stages: Vec<(u8, Played)>) -> (StepScale, Vec<Played>) {
    if stages.len() <= usize::from(MAX_STEPS) {
        let (starts, steps): (Vec<u8>, Vec<Played>) = stages.into_iter().unzip();
        let scale = StepScale {
            step_count: steps.len() as u8,
            starts,
        };
        return (scale, steps);
    }
    let scale = StepScale {
        step_count: MAX_STEPS,
        starts: Vec::new(),
    };
    let played_at = |step: u8| {
        let position = CONTROL_MAX * f32::from(step) / f32::from(MAX_STEPS);
        let stage = stages
            .iter()
            .rev()
            .find(|(value, _)| f32::from(*value) <= position);
        stage.map(|(_, played)| played.clone()).unwrap_or_default()
    };
    (scale, (1..=MAX_STEPS).map(played_at).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::{Enclosure, Stop};
    use crate::organ_switches::{Switch, SwitchFunction, SwitchLogic};
    use crate::switch_network::{
        Control, ControlLink, NetworkCombination, Stage, StoredSwitch, SwitchNetwork,
    };

    /// A pedal that moves the control with the stages to half of its own value
    fn organ_with_half_way() -> Organ {
        let step = |activator, switches: &[usize]| NetworkCombination {
            activator,
            can_engage: true,
            can_disengage: true,
            is_stage: true,
            elements: [0, 1]
                .map(|switch| StoredSwitch {
                    switch,
                    memory: None,
                    stored: switches.contains(&switch),
                    inverted: false,
                })
                .into(),
        };
        let stage = |(value, switch)| Stage {
            control: 1,
            value,
            switch,
            engage_rising: true,
            disengage_rising: true,
            engage_falling: true,
            disengage_falling: true,
        };
        let half = ControlLink {
            coefficient: 0.5,
            ..ControlLink::new(0, 1)
        };
        let network = SwitchNetwork::new(
            Vec::new(),
            vec![step(2, &[]), step(3, &[0]), step(4, &[0, 1])],
            vec![Control::default(), Control::default()],
            [(0.0, 2), (20.0, 3), (40.0, 4)].map(stage).into(),
            vec![half],
            &HashSet::new(),
        );
        let stops = [0, 1].map(|index: usize| Stop {
            id_str: index.to_string(),
            follows: Some(SwitchLogic {
                switches: vec![index],
                function: SwitchFunction::Or,
            }),
            ..Default::default()
        });
        Organ {
            stops: stops.into(),
            switches: (0..5).map(|_| Switch::default()).collect(),
            switch_network: Some(network),
            enclosures: vec![Enclosure {
                id: "pedal".into(),
                control: Some(0),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn steps_count_on_the_way_of_the_pedal() {
        let mut organ = organ_with_half_way();
        add_crescendos(&mut organ);
        let crescendo = &organ.crescendos[0];
        assert_eq!(crescendo.scale.starts, [40, 80]);
        assert_eq!(crescendo.stops["0"], [1, 2].into());
        assert_eq!(crescendo.stops["1"], [2].into());
    }

    #[test]
    fn steps_begin_where_the_stages_do() {
        let stage = |value, stop| {
            let played = Played {
                stops: [stop].into(),
                ..Default::default()
            };
            (value, played)
        };
        let to_stops = |steps: Vec<Played>| -> Vec<Option<usize>> {
            let steps = steps.into_iter();
            steps.map(|step| step.stops.first().copied()).collect()
        };
        let (scale, steps) = to_steps(vec![stage(64, 1), stage(96, 2), stage(127, 3)]);
        assert_eq!((scale.step_count, scale.starts), (3, vec![64, 96, 127]));
        assert_eq!(to_stops(steps), [Some(1), Some(2), Some(3)]);

        let long = (1..=100).map(|i| stage(i, usize::from(i))).collect();
        let (scale, steps) = to_steps(long);
        assert_eq!((scale.step_count, scale.starts.len()), (60, 0));
        assert_eq!(to_stops(steps)[59], Some(100));
    }
}
