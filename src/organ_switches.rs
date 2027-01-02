//! Switches of the console and the elements that follow them, as in GrandOrgue.

use std::collections::{BTreeSet, HashMap, HashSet};

/// A knob or button of the console, or a helper between others.
#[derive(Debug, Clone, Default)]
pub struct Switch {
    pub id: String,
    pub name: String,
    /// The switches it follows, or `None` if the player operates it.
    pub follows: Option<SwitchLogic>,
    /// The manual (index into `Organ::manuals`) whose combinations it belongs to.
    pub manual: Option<usize>,
    pub default_engaged: bool,
    /// What cancelling the registration sets it to, `None` leaves it alone.
    pub cancel_state: Option<bool>,
    /// A button that is only on while it is pressed.
    pub momentary: bool,
    /// Whether it only follows other switches of a network (`Organ::switch_network`),
    /// so that the player can't turn it and its state isn't saved.
    pub is_driven: bool,
    /// Whether it only shows a state of the console, like a lamp.
    pub is_indicator: bool,
    /// The switch that shows what a button has turned on, if it isn't the
    /// button itself.
    pub lamp: Option<usize>,
}

impl Switch {
    /// Whether the player turns it, not other switches.
    pub fn is_operated(&self) -> bool {
        self.keeps_state() && !self.is_indicator
    }

    /// Whether its state can't be told from the other switches.
    pub fn keeps_state(&self) -> bool {
        self.follows.is_none() && !self.is_driven
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchFunction {
    And,
    Or,
    Not,
    Nand,
    Nor,
    Xor,
}

/// Turns an element on or off depending on switches (indices into `Organ::switches`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchLogic {
    pub function: SwitchFunction,
    pub switches: Vec<usize>,
}

impl SwitchLogic {
    pub fn is_on(&self, engaged: &BTreeSet<usize>) -> bool {
        let mut states = self.switches.iter().map(|i| engaged.contains(i));
        match self.function {
            SwitchFunction::And => states.all(|on| on),
            SwitchFunction::Nand => !states.all(|on| on),
            SwitchFunction::Or => states.any(|on| on),
            SwitchFunction::Nor | SwitchFunction::Not => !states.any(|on| on),
            SwitchFunction::Xor => states.filter(|on| *on).count() % 2 == 1,
        }
    }
}

/// Brings the switches that follow others up to date.
pub fn update_engaged(switches: &[Switch], engaged: &mut BTreeSet<usize>) {
    // They can be listed in any order. Ones that follow each other in a circle
    // may never settle, so the number of rounds is limited.
    for _ in 0..=switches.len() {
        let mut has_changed = false;
        for (index, switch) in switches.iter().enumerate() {
            let Some(logic) = &switch.follows else {
                continue;
            };
            let on = logic.is_on(engaged);
            if on != engaged.contains(&index) {
                set_member(engaged, index, on);
                has_changed = true;
            }
        }
        if !has_changed {
            return;
        }
    }
}

/// For each element the switch that the player would use to turn it on: of those
/// that help to turn it on, the one that does so for the fewest others, and rather one
/// that is off at first. A blower is only the knob of what has no other.
pub fn find_knobs(switches: &[Switch], elements: &[Option<&SwitchLogic>]) -> Vec<Option<usize>> {
    let inputs: Vec<Vec<usize>> = elements
        .iter()
        .map(|logic| logic.map_or_else(Vec::new, |logic| list_inputs(switches, logic, true)))
        .collect();
    let mut use_counts: HashMap<usize, usize> = HashMap::new();
    for index in inputs.iter().flatten() {
        *use_counts.entry(*index).or_default() += 1;
    }
    let rank = |index: &usize| (use_counts[index], switches[*index].default_engaged);
    inputs
        .iter()
        .map(|inputs| inputs.iter().copied().min_by_key(rank))
        .collect()
}

/// The switches that the player operates but doesn't see as the knob of everything
/// they help to turn on, e.g. the blower.
pub fn find_shared_switches(
    switches: &[Switch],
    elements: &[Option<&SwitchLogic>],
    knobs: &[Option<usize>],
) -> Vec<usize> {
    let mut found = BTreeSet::new();
    for (logic, knob) in elements.iter().zip(knobs) {
        let Some(logic) = logic else {
            continue;
        };
        let others = list_inputs(switches, logic, true).into_iter();
        found.extend(others.filter(|index| Some(*index) != *knob));
        let inverted = list_inputs(switches, logic, false).into_iter();
        found.extend(inverted.filter(|index| !knobs.contains(&Some(*index))));
    }
    found.into_iter().collect()
}

/// Whether the element stays off without this switch, whatever else is on.
pub fn needs_switch(switches: &[Switch], logic: &SwitchLogic, index: usize) -> bool {
    needs_switch_within(switches, logic, index, &mut HashMap::new())
}

/// `known` has the answers for the switches. Those that follow each other in a circle find
/// `false` there.
fn needs_switch_within(
    switches: &[Switch],
    logic: &SwitchLogic,
    index: usize,
    known: &mut HashMap<usize, bool>,
) -> bool {
    let needs = |&input: &usize| {
        if input == index {
            return true;
        }
        if let Some(needs) = known.get(&input) {
            return *needs;
        }
        known.insert(input, false);
        let follows = switches
            .get(input)
            .and_then(|switch| switch.follows.as_ref());
        let needs = follows.is_some_and(|f| needs_switch_within(switches, f, index, known));
        known.insert(input, needs);
        needs
    };
    match logic.function {
        SwitchFunction::And => logic.switches.iter().any(needs),
        SwitchFunction::Or => !logic.switches.is_empty() && logic.switches.iter().all(needs),
        _ => false,
    }
}

/// Turns an element on with everything that helps, unless it already is.
pub fn turn_on(switches: &[Switch], logic: &SwitchLogic, engaged: &mut BTreeSet<usize>) {
    update_engaged(switches, engaged);
    if !logic.is_on(engaged) {
        engaged.extend(list_inputs(switches, logic, true));
        update_engaged(switches, engaged);
    }
}

/// The switches operated by the player that have to be on to turn `logic` on
/// (or off, if `wanted` is false).
fn list_inputs(switches: &[Switch], logic: &SwitchLogic, wanted: bool) -> Vec<usize> {
    let mut found = Vec::new();
    collect_inputs(switches, logic, wanted, &mut HashSet::new(), &mut found);
    found
}

fn collect_inputs(
    switches: &[Switch],
    logic: &SwitchLogic,
    wanted: bool,
    visited: &mut HashSet<(usize, bool)>,
    found: &mut Vec<usize>,
) {
    let wanted_states: &[bool] = match logic.function {
        SwitchFunction::And | SwitchFunction::Or => &[wanted],
        SwitchFunction::Not | SwitchFunction::Nand | SwitchFunction::Nor => &[!wanted],
        SwitchFunction::Xor => &[true, false],
    };
    for &index in &logic.switches {
        for &state in wanted_states {
            if !visited.insert((index, state)) {
                continue;
            }
            match switches.get(index).map(|switch| &switch.follows) {
                Some(Some(next)) => collect_inputs(switches, next, state, visited, found),
                Some(None) if state => found.push(index),
                _ => {}
            }
        }
    }
}

/// Adds or removes `value` from a set.
pub fn set_member<T: Ord>(set: &mut BTreeSet<T>, value: T, on: bool) {
    if on {
        set.insert(value);
    } else {
        set.remove(&value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logic(function: SwitchFunction, switches: &[usize]) -> SwitchLogic {
        let switches = switches.to_vec();
        SwitchLogic { function, switches }
    }

    fn follower(function: SwitchFunction, switches: &[usize]) -> Switch {
        Switch {
            follows: Some(logic(function, switches)),
            ..Default::default()
        }
    }

    #[test]
    fn a_circle_of_switches_is_looked_at_once() {
        // Each of 60 switches follows all others, the last one also follows the switch 60
        let follows = |index: usize| {
            let others = (0..60).filter(|other| *other != index);
            let switches = others.chain((index == 59).then_some(60)).collect();
            let function = SwitchFunction::And;
            Some(SwitchLogic { function, switches })
        };
        let mut switches: Vec<Switch> = (0..60)
            .map(|index| Switch {
                follows: follows(index),
                ..Default::default()
            })
            .collect();
        switches.extend([Switch::default(), Switch::default()]);
        let element = switches[0].follows.clone().unwrap();
        assert!(needs_switch(&switches, &element, 60));
        assert!(!needs_switch(&switches, &element, 61));
    }

    #[test]
    fn functions_match_those_of_grandorgue() {
        use SwitchFunction::*;
        // None, one and both of two switches on
        for (function, expected) in [
            (And, [false, false, true]),
            (Nand, [true, true, false]),
            (Or, [false, true, true]),
            (Nor, [true, false, false]),
            (Xor, [false, true, false]),
        ] {
            let states = [vec![], vec![1], vec![0, 1]];
            let results =
                states.map(|on| logic(function, &[0, 1]).is_on(&on.into_iter().collect()));
            assert_eq!(results, expected, "{function:?}");
        }
        assert!(logic(Not, &[0]).is_on(&BTreeSet::new()));
        assert!(!logic(Not, &[0]).is_on(&BTreeSet::from([0])));
    }

    #[test]
    fn switches_follow_in_any_order() {
        let switches = [
            follower(SwitchFunction::And, &[1, 3]),
            follower(SwitchFunction::Not, &[2]),
            Switch::default(),
            Switch::default(),
        ];
        let mut engaged = BTreeSet::from([3]);
        update_engaged(&switches, &mut engaged);
        assert_eq!(engaged, BTreeSet::from([0, 1, 3]));
        engaged.insert(2);
        update_engaged(&switches, &mut engaged);
        assert_eq!(engaged, BTreeSet::from([2, 3]));

        // One that contradicts itself doesn't hang the program
        update_engaged(&[follower(SwitchFunction::Not, &[0])], &mut engaged);
    }

    #[test]
    fn the_knob_is_the_most_specific_switch() {
        // Blower, Aeoline, Vox coelestis, which already contains the Aeoline
        let switches = [
            Switch::default(),
            Switch::default(),
            Switch::default(),
            follower(SwitchFunction::Not, &[2]),
            follower(SwitchFunction::And, &[1, 3]),
        ];
        let aeoline = logic(SwitchFunction::And, &[0, 4]);
        let vox = logic(SwitchFunction::And, &[0, 2]);
        let key_noise = logic(SwitchFunction::Nor, &[1, 2]);
        let elements = [Some(&aeoline), Some(&vox), Some(&key_noise), None];
        let knobs = find_knobs(&switches, &elements);
        assert_eq!(knobs, [Some(1), Some(2), None, None]);
        assert_eq!(find_shared_switches(&switches, &elements, &knobs), [0]);

        // It stays one of them even if something has no other knob
        let motor = logic(SwitchFunction::And, &[0]);
        let elements = [elements[0], elements[1], Some(&motor)];
        let knobs = find_knobs(&switches, &elements);
        assert_eq!(knobs, [Some(1), Some(2), Some(0)]);
        assert_eq!(find_shared_switches(&switches, &elements, &knobs), [0]);
    }
}
