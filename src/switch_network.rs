//! The switches of a Hauptwerk console and what happens between them.
//!
//! A Hauptwerk definition describes a console as a network: switches act on
//! other switches through links, combinations set many switches when their
//! own switch turns on, and continuous controls (pedals, sliders) turn
//! switches on and off as they pass certain values. Free combinations, fixed
//! combinations, a crescendo and the like are all built from these parts, so
//! they work once the network does.
//!
//! Unlike the switches of GrandOrgue (`organ_switches`), a link acts at the
//! moment its source changes. The state of a switch is therefore not a
//! function of the others, and changes are passed on one after the other.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::organ_switches::set_member;

/// The highest value of a continuous control.
pub const CONTROL_MAX: f32 = 127.0;

/// How many changes one action of the player may cause. Links can form circles
/// that never come to rest.
const MAX_CHANGES: usize = 200_000;

/// How long a chain of switches that turn each other can be.
const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAction {
    Engage,
    Disengage,
    Nothing,
}

/// Acts on `dest` when `source` changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub source: usize,
    pub dest: usize,
    /// The state of the source in which the link is active.
    pub source_on: bool,
    /// A switch and the state it has to be in for the link to act.
    pub condition: Option<(usize, bool)>,
    /// Whether a change of the condition acts like one of the source.
    pub reevaluates: bool,
    pub on_activation: LinkAction,
    pub on_deactivation: LinkAction,
}

impl Link {
    /// A link that makes `dest` follow `source`.
    #[cfg(test)]
    pub fn follow(source: usize, dest: usize) -> Self {
        Self {
            source,
            dest,
            source_on: true,
            condition: None,
            reevaluates: true,
            on_activation: LinkAction::Engage,
            on_deactivation: LinkAction::Disengage,
        }
    }

    /// Keeps its destination on for as long as it is active.
    fn holds(&self) -> bool {
        self.on_activation == LinkAction::Engage && self.on_deactivation == LinkAction::Disengage
    }

    fn is_active(&self, engaged: &BTreeSet<usize>) -> bool {
        engaged.contains(&self.source) == self.source_on && self.is_allowed(engaged)
    }

    fn is_allowed(&self, engaged: &BTreeSet<usize>) -> bool {
        self.condition
            .is_none_or(|(switch, on)| engaged.contains(&switch) == on)
    }
}

/// One switch that a combination sets.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSwitch {
    pub switch: usize,
    /// The switch whose state is the stored one, e.g. a knob on a page where
    /// the player programs the combination.
    pub memory: Option<usize>,
    /// The stored state if there is no memory switch.
    pub stored: bool,
    pub inverted: bool,
}

/// Sets its switches to their stored states when the activating switch turns on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetworkCombination {
    pub activator: usize,
    pub can_engage: bool,
    pub can_disengage: bool,
    /// Whether it is a stage of a crescendo. When a stage is left, the highest
    /// of the stages before it that is still on is recalled.
    pub is_stage: bool,
    pub elements: Vec<StoredSwitch>,
}

/// Switches a switch when a control passes a value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stage {
    /// Index of the control
    pub control: usize,
    pub value: f32,
    pub switch: usize,
    /// What happens when the control rises to the value or above it.
    pub engage_rising: bool,
    pub disengage_rising: bool,
    /// What happens when the control falls to the value or below it.
    pub engage_falling: bool,
    pub disengage_falling: bool,
}

/// How two controls are combined into one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlOperation {
    Add,
    Subtract,
    Multiply,
}

/// Where a control takes its value from: `(value + increment) * coefficient`
/// of each source, and the same again for the result.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlLink {
    pub source: usize,
    pub increment: f32,
    pub coefficient: f32,
    /// Counts the source from its highest value down.
    pub inverted: bool,
    pub second: Option<(ControlOperation, usize, f32, f32)>,
    pub dest: usize,
    pub dest_increment: f32,
    pub dest_coefficient: f32,
    /// The link only acts while this switch is in this state.
    pub condition: Option<(usize, bool)>,
}

impl ControlLink {
    pub fn new(source: usize, dest: usize) -> Self {
        Self {
            source,
            increment: 0.0,
            coefficient: 1.0,
            inverted: false,
            second: None,
            dest,
            dest_increment: 0.0,
            dest_coefficient: 1.0,
            condition: None,
        }
    }

    fn value(&self, values: &[f32]) -> Option<f32> {
        let mut first = *values.get(self.source)?;
        if self.inverted {
            first = CONTROL_MAX - first;
        }
        let mut result = (first + self.increment) * self.coefficient;
        if let Some((operation, source, increment, coefficient)) = self.second {
            let second = (*values.get(source)? + increment) * coefficient;
            result = match operation {
                ControlOperation::Add => result + second,
                ControlOperation::Subtract => result - second,
                ControlOperation::Multiply => result * second,
            };
        }
        let result = (result + self.dest_increment) * self.dest_coefficient;
        result.is_finite().then(|| result.clamp(0.0, CONTROL_MAX))
    }
}

/// A pedal, slider or value that is calculated from others (0 to 127).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Control {
    pub id: String,
    pub name: String,
    pub default: f32,
}

/// What changes in a network.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    Switch(usize, bool),
    Control(usize, f32),
}

/// The switches that are on and the values of the controls.
pub struct NetworkState<'a> {
    pub engaged: &'a mut BTreeSet<usize>,
    pub values: &'a mut Vec<f32>,
}

#[derive(Debug, Default)]
pub struct SwitchNetwork {
    links: Vec<Link>,
    combinations: Vec<NetworkCombination>,
    pub controls: Vec<Control>,
    stages: Vec<Stage>,
    control_links: Vec<ControlLink>,
    /// Indices of the links by the switch that is their source.
    links_from: HashMap<usize, Vec<usize>>,
    links_to: HashMap<usize, Vec<usize>>,
    /// Those that act again when this switch, their condition, changes.
    links_if: HashMap<usize, Vec<usize>>,
    combinations_of: HashMap<usize, Vec<usize>>,
    /// Indices of the stages by their control.
    stages_of: HashMap<usize, Vec<usize>>,
    control_links_from: HashMap<usize, Vec<usize>>,
    control_links_if: HashMap<usize, Vec<usize>>,
    /// Switches that only follow others, so their states need not be kept.
    driven: Vec<usize>,
}

impl SwitchNetwork {
    /// `operated` are the switches that the player can turn.
    pub fn new(
        links: Vec<Link>,
        combinations: Vec<NetworkCombination>,
        controls: Vec<Control>,
        stages: Vec<Stage>,
        control_links: Vec<ControlLink>,
        operated: &HashSet<usize>,
    ) -> Self {
        let mut network = Self {
            links,
            combinations,
            controls,
            stages,
            control_links,
            ..Default::default()
        };
        for (index, link) in network.links.iter().enumerate() {
            network.links_from.entry(link.source).or_default().push(index);
            network.links_to.entry(link.dest).or_default().push(index);
            if let Some((condition, _)) = link.condition.filter(|_| link.reevaluates) {
                network.links_if.entry(condition).or_default().push(index);
            }
        }
        for (index, combination) in network.combinations.iter().enumerate() {
            let of_activator = network.combinations_of.entry(combination.activator);
            of_activator.or_default().push(index);
        }
        for (index, stage) in network.stages.iter().enumerate() {
            network.stages_of.entry(stage.control).or_default().push(index);
        }
        for (index, link) in network.control_links.iter().enumerate() {
            let mut sources = vec![link.source];
            sources.extend(link.second.map(|second| second.1));
            for source in sources {
                let from = network.control_links_from.entry(source).or_default();
                if !from.contains(&index) {
                    from.push(index);
                }
            }
            if let Some((condition, _)) = link.condition {
                let of_condition = network.control_links_if.entry(condition);
                of_condition.or_default().push(index);
            }
        }
        network.driven = network.find_driven(operated);
        network
    }

    fn find_driven(&self, operated: &HashSet<usize>) -> Vec<usize> {
        let set_by_combination: HashSet<usize> = self
            .combinations
            .iter()
            .flat_map(|c| c.elements.iter().map(|e| e.switch))
            .collect();
        let set_by_stage: HashSet<usize> = self.stages.iter().map(|s| s.switch).collect();
        let mut driven: Vec<usize> = self
            .links_to
            .iter()
            .filter(|(switch, links)| {
                let follows = |&l: &usize| {
                    let link = &self.links[l];
                    link.holds() && (link.condition.is_none() || link.reevaluates)
                };
                !operated.contains(switch)
                    && !set_by_combination.contains(switch)
                    && !set_by_stage.contains(switch)
                    && links.iter().all(follows)
            })
            .map(|(switch, _)| *switch)
            .collect();
        driven.sort_unstable();
        driven
    }

    /// Whether a switch only follows others.
    pub fn is_driven(&self, switch: usize) -> bool {
        self.driven.binary_search(&switch).is_ok()
    }

    /// The state in which nothing has been touched yet.
    pub fn start(&self, engaged: &mut BTreeSet<usize>) -> Vec<f32> {
        let mut values: Vec<f32> = self.controls.iter().map(|c| c.default).collect();
        self.derive(engaged);
        let mut state = NetworkState {
            engaged,
            values: &mut values,
        };
        // Controls that are calculated from others, and the switches of all of them
        let mut count = 0;
        for index in 0..self.control_links.len() {
            self.follow_control_link(index, &mut state, 0, &mut count);
        }
        for control in 0..self.controls.len() {
            for change in self.pass_stages(control, -1.0, state.values[control]) {
                self.apply(&mut state, change, 0, &mut count);
            }
        }
        values
    }

    /// The values of all controls while the given ones are set and nothing else
    /// has been touched. `defaults` are the switches that are on at first.
    pub fn evaluate_controls(&self, defaults: &BTreeSet<usize>, set: &[(usize, f32)]) -> Vec<f32> {
        let mut engaged = defaults.clone();
        let mut values = self.start(&mut engaged);
        let mut state = NetworkState {
            engaged: &mut engaged,
            values: &mut values,
        };
        for (control, value) in set {
            self.set_control(&mut state, *control, *value);
        }
        values
    }

    /// Brings the switches that only follow others up to date, after the states
    /// of the other switches were set without acting on anything.
    pub fn derive(&self, engaged: &mut BTreeSet<usize>) {
        for _ in 0..=self.driven.len().min(64) {
            let mut has_changed = false;
            for &switch in &self.driven {
                let links = self.links_to.get(&switch).into_iter().flatten();
                let on = links.into_iter().any(|&l| self.links[l].is_active(engaged));
                if on != engaged.contains(&switch) {
                    set_member(engaged, switch, on);
                    has_changed = true;
                }
            }
            if !has_changed {
                return;
            }
        }
    }

    /// Turns a switch and lets everything act that follows from it.
    pub fn set_switch(&self, state: &mut NetworkState, switch: usize, on: bool) {
        self.run(state, Change::Switch(switch, on));
    }

    /// Moves a control and lets everything act that follows from it.
    pub fn set_control(&self, state: &mut NetworkState, control: usize, value: f32) {
        let value = value.clamp(0.0, CONTROL_MAX);
        self.run(state, Change::Control(control, value));
    }

    fn run(&self, state: &mut NetworkState, change: Change) {
        let mut count = 0;
        if !self.apply(state, change, 0, &mut count) {
            log::warn!("The switches of the console don't come to rest");
        }
    }

    /// Makes a change with all that follows from it, before anything else happens.
    /// Returns false if that takes too long.
    fn apply(&self, state: &mut NetworkState, change: Change, depth: usize, count: &mut usize) -> bool {
        *count += 1;
        if *count > MAX_CHANGES || depth > MAX_DEPTH {
            return false;
        }
        match change {
            Change::Switch(switch, on) => {
                if state.engaged.contains(&switch) == on {
                    return true;
                }
                set_member(state.engaged, switch, on);
                self.switch_changed(switch, on, state, depth, count)
            }
            Change::Control(control, value) => {
                let Some(slot) = state.values.get_mut(control) else {
                    return true;
                };
                let old = *slot;
                if old == value {
                    return true;
                }
                *slot = value;
                for change in self.pass_stages(control, old, value) {
                    if !self.apply(state, change, depth + 1, count) {
                        return false;
                    }
                }
                let links = self.control_links_from.get(&control);
                for &index in links.into_iter().flatten() {
                    if !self.follow_control_link(index, state, depth, count) {
                        return false;
                    }
                }
                true
            }
        }
    }

    fn switch_changed(
        &self,
        switch: usize,
        on: bool,
        state: &mut NetworkState,
        depth: usize,
        count: &mut usize,
    ) -> bool {
        for &index in self.links_from.get(&switch).into_iter().flatten() {
            let link = &self.links[index];
            let is_allowed = link.is_allowed(state.engaged);
            let action = if on == link.source_on {
                is_allowed.then_some(link.on_activation)
            } else if is_allowed || !link.reevaluates {
                // One that doesn't watch its condition may have been active
                Some(link.on_deactivation)
            } else {
                None
            };
            if !self.act(index, action, state, depth, count) {
                return false;
            }
        }
        // A link that watches its condition acts again as if its source had changed,
        // also if it was not active before: another link may have turned its
        // destination on and not be active any more.
        for &index in self.links_if.get(&switch).into_iter().flatten() {
            let link = &self.links[index];
            if link.source == switch {
                continue;
            }
            let action = if link.is_active(state.engaged) {
                link.on_activation
            } else {
                link.on_deactivation
            };
            if !self.act(index, Some(action), state, depth, count) {
                return false;
            }
        }
        for &index in self.combinations_of.get(&switch).into_iter().flatten() {
            let recalled = if on {
                Some(index)
            } else if self.combinations[index].is_stage {
                let mut before = self.combinations[..index].iter();
                let is_on = |c: &&NetworkCombination| {
                    c.is_stage && state.engaged.contains(&c.activator)
                };
                before.rposition(|c| is_on(&c))
            } else {
                None
            };
            let Some(recalled) = recalled else {
                continue;
            };
            let combination = &self.combinations[recalled];
            // The stored states are those of the moment it is recalled
            let wanted: Vec<(usize, bool)> = combination
                .elements
                .iter()
                .map(|element| {
                    let memory = element.memory;
                    let stored = memory.map_or(element.stored, |m| state.engaged.contains(&m));
                    (element.switch, stored != element.inverted)
                })
                .collect();
            for (element, wanted) in wanted {
                let can_set = if wanted {
                    combination.can_engage
                } else {
                    combination.can_disengage
                };
                let change = Change::Switch(element, wanted);
                if can_set && !self.apply(state, change, depth + 1, count) {
                    return false;
                }
            }
        }
        for &index in self.control_links_if.get(&switch).into_iter().flatten() {
            if !self.follow_control_link(index, state, depth, count) {
                return false;
            }
        }
        true
    }

    fn act(
        &self,
        index: usize,
        action: Option<LinkAction>,
        state: &mut NetworkState,
        depth: usize,
        count: &mut usize,
    ) -> bool {
        let link = &self.links[index];
        let on = match action {
            Some(LinkAction::Engage) => true,
            Some(LinkAction::Disengage) => {
                // A switch stays on while another link holds it. One that turns it
                // off on purpose does so anyway.
                let is_release = link.on_activation == LinkAction::Engage;
                let others = self.links_to.get(&link.dest).into_iter().flatten();
                let mut others = others.filter(|&&other| other != index);
                let is_held = |&other: &usize| {
                    let other = &self.links[other];
                    other.holds() && other.is_active(state.engaged)
                };
                if is_release && others.any(is_held) {
                    return true;
                }
                false
            }
            Some(LinkAction::Nothing) | None => return true,
        };
        self.apply(state, Change::Switch(link.dest, on), depth + 1, count)
    }

    fn follow_control_link(
        &self,
        index: usize,
        state: &mut NetworkState,
        depth: usize,
        count: &mut usize,
    ) -> bool {
        let link = &self.control_links[index];
        let is_allowed = link
            .condition
            .is_none_or(|(switch, on)| state.engaged.contains(&switch) == on);
        match link.value(state.values).filter(|_| is_allowed) {
            Some(value) => self.apply(state, Change::Control(link.dest, value), depth + 1, count),
            None => true,
        }
    }

    /// What a control does to its switches on the way from `old` to `new`.
    fn pass_stages(&self, control: usize, old: f32, new: f32) -> Vec<Change> {
        let mut changes = Vec::new();
        let is_rising = new > old;
        let stages = self.stages_of.get(&control).into_iter().flatten();
        let mut stages: Vec<&Stage> = stages.map(|&index| &self.stages[index]).collect();
        stages.sort_by(|a, b| a.value.total_cmp(&b.value));
        let actions = |stage: &Stage| {
            if is_rising {
                (stage.engage_rising, stage.disengage_rising)
            } else {
                (stage.engage_falling, stage.disengage_falling)
            }
        };

        // A switch is on from its value up, or below it. Nothing is below 0, so
        // there it is the value itself that counts.
        let is_passed = |stage: &&Stage| {
            if is_rising {
                old < stage.value && stage.value <= new
            } else if stage.value <= 0.0 {
                new <= stage.value && stage.value < old
            } else {
                new < stage.value && stage.value <= old
            }
        };
        let is_press = |stage: &&Stage| actions(stage) == (true, true);
        let mut passed: Vec<&Stage> = stages.iter().copied().filter(is_passed).collect();
        if !is_rising {
            passed.reverse();
        }
        for stage in passed.into_iter().filter(|stage| !is_press(stage)) {
            let (engages, disengages) = actions(stage);
            if engages || disengages {
                changes.push(Change::Switch(stage.switch, engages));
            }
        }

        // One that does both is pressed for a moment, e.g. a step of the
        // crescendo: the step that the control has arrived at.
        let step_at = |value: f32| -> Option<&Stage> {
            let steps = stages.iter().copied().filter(|stage| is_press(&stage));
            steps.filter(|stage| stage.value <= value).last()
        };
        if let Some(step) = step_at(new) {
            let is_new = step_at(old).is_none_or(|before| !std::ptr::eq(before, step));
            if is_new {
                changes.push(Change::Switch(step.switch, true));
                changes.push(Change::Switch(step.switch, false));
            }
        }
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(links: Vec<Link>, combinations: Vec<NetworkCombination>) -> SwitchNetwork {
        let operated = HashSet::from([0, 1]);
        SwitchNetwork::new(links, combinations, vec![], vec![], vec![], &operated)
    }

    fn pulse(source: usize, dest: usize, action: LinkAction) -> Link {
        Link {
            on_activation: action,
            on_deactivation: LinkAction::Nothing,
            ..Link::follow(source, dest)
        }
    }

    fn set(network: &SwitchNetwork, engaged: &mut BTreeSet<usize>, switch: usize, on: bool) {
        let mut state = NetworkState {
            engaged,
            values: &mut Vec::new(),
        };
        network.set_switch(&mut state, switch, on);
    }

    #[test]
    fn twins_on_two_pages_turn_each_other() {
        let network = network(vec![Link::follow(0, 1), Link::follow(1, 0)], vec![]);
        let mut engaged = BTreeSet::new();
        set(&network, &mut engaged, 0, true);
        assert_eq!(engaged, BTreeSet::from([0, 1]));
        set(&network, &mut engaged, 1, false);
        assert!(engaged.is_empty());
        set(&network, &mut engaged, 1, true);
        set(&network, &mut engaged, 0, false);
        assert!(engaged.is_empty());
    }

    #[test]
    fn a_switch_stays_on_while_another_link_holds_it() {
        // A stop (2) that is drawn by hand (0) and by the crescendo (1), if
        // the crescendo is turned on (3)
        let crescendo = Link {
            condition: Some((3, true)),
            ..Link::follow(1, 2)
        };
        let network = network(vec![Link::follow(0, 2), crescendo], vec![]);
        let mut engaged = BTreeSet::from([3]);
        set(&network, &mut engaged, 0, true);
        set(&network, &mut engaged, 1, true);
        set(&network, &mut engaged, 1, false);
        assert!(engaged.contains(&2));
        set(&network, &mut engaged, 0, false);
        assert!(!engaged.contains(&2));

        // The condition acts like the source
        set(&network, &mut engaged, 1, true);
        assert!(engaged.contains(&2));
        set(&network, &mut engaged, 3, false);
        assert!(!engaged.contains(&2));
        set(&network, &mut engaged, 3, true);
        assert!(engaged.contains(&2));
        assert!(network.is_driven(2) && !network.is_driven(0));
    }

    #[test]
    fn a_condition_takes_back_what_another_link_turned_on() {
        // Two combinations (0 and 1 are their lamps) with a knob each (2 and 3)
        // for the same stop (4)
        let programmed = |knob, lamp| Link {
            condition: Some((lamp, true)),
            ..Link::follow(knob, 4)
        };
        let network = network(vec![programmed(2, 0), programmed(3, 1)], vec![]);
        let mut engaged = BTreeSet::from([2]);
        set(&network, &mut engaged, 0, true);
        assert!(engaged.contains(&4));
        set(&network, &mut engaged, 0, false);
        assert!(!engaged.contains(&4));
        // The stop stays on if the other combination has it as well
        engaged.insert(3);
        set(&network, &mut engaged, 0, true);
        set(&network, &mut engaged, 1, true);
        set(&network, &mut engaged, 0, false);
        assert!(engaged.contains(&4));
    }

    #[test]
    fn buttons_that_exclude_each_other() {
        // Buttons 0 and 1 light the lamps 2 and 3, and a lamp puts out the other
        let links = vec![
            pulse(0, 2, LinkAction::Engage),
            pulse(1, 3, LinkAction::Engage),
            pulse(2, 3, LinkAction::Disengage),
            pulse(3, 2, LinkAction::Disengage),
        ];
        let network = network(links, vec![]);
        let mut engaged = BTreeSet::new();
        for (button, lamp) in [(0, 2), (1, 3), (0, 2)] {
            set(&network, &mut engaged, button, true);
            set(&network, &mut engaged, button, false);
            assert_eq!(engaged, BTreeSet::from([lamp]));
        }
        assert!(!network.is_driven(2));
    }

    #[test]
    fn a_link_can_act_while_its_source_is_off() {
        let inverted = Link {
            source_on: false,
            ..Link::follow(0, 2)
        };
        let network = network(vec![inverted], vec![]);
        let mut engaged = BTreeSet::new();
        network.derive(&mut engaged);
        assert_eq!(engaged, BTreeSet::from([2]));
        set(&network, &mut engaged, 0, true);
        assert_eq!(engaged, BTreeSet::from([0]));
        set(&network, &mut engaged, 0, false);
        assert_eq!(engaged, BTreeSet::from([2]));
    }

    #[test]
    fn combinations_take_their_states_from_memory_switches() {
        // The piston 0 sets the stops 4 and 5 to what 2 and 3 are programmed to
        let element = |switch, memory| StoredSwitch {
            switch,
            memory: Some(memory),
            stored: false,
            inverted: false,
        };
        let fixed = StoredSwitch {
            switch: 6,
            memory: None,
            stored: true,
            inverted: false,
        };
        let combination = NetworkCombination {
            activator: 0,
            can_engage: true,
            can_disengage: true,
            is_stage: false,
            elements: vec![element(4, 2), element(5, 3), fixed],
        };
        let network = network(vec![], vec![combination]);
        let mut engaged = BTreeSet::from([2, 5]);
        set(&network, &mut engaged, 0, true);
        assert_eq!(engaged, BTreeSet::from([0, 2, 4, 6]));
        // Only pressing it acts
        engaged.remove(&4);
        set(&network, &mut engaged, 0, false);
        assert_eq!(engaged, BTreeSet::from([2, 6]));
    }

    fn stage(value: f32, switch: usize, flags: &str) -> Stage {
        let flags: Vec<bool> = flags.chars().map(|c| c == 'Y').collect();
        Stage {
            control: 0,
            value,
            switch,
            engage_rising: flags[0],
            engage_falling: flags[1],
            disengage_rising: flags[2],
            disengage_falling: flags[3],
        }
    }

    #[test]
    fn a_pedal_switches_as_it_passes_its_stages() {
        // 0 is on from 40 up, 1 is on below 40, 2 is pressed at 80
        let stages = vec![
            stage(40.0, 0, "YNNY"),
            stage(40.0, 1, "NYYN"),
            stage(80.0, 2, "YYYY"),
        ];
        let pressed = NetworkCombination {
            activator: 2,
            can_engage: true,
            can_disengage: true,
            is_stage: false,
            elements: vec![StoredSwitch {
                switch: 3,
                memory: None,
                stored: true,
                inverted: false,
            }],
        };
        let control = Control {
            default: 0.0,
            ..Default::default()
        };
        let indicator = ControlLink {
            inverted: true,
            ..ControlLink::new(0, 1)
        };
        let controls = vec![control.clone(), control];
        let network = SwitchNetwork::new(
            vec![],
            vec![pressed],
            controls,
            stages,
            vec![indicator],
            &HashSet::new(),
        );
        let mut engaged = BTreeSet::new();
        let mut values = network.start(&mut engaged);
        assert_eq!(values, [0.0, 127.0]);
        let mut move_to = |value: f32, engaged: &mut BTreeSet<usize>| {
            let mut state = NetworkState {
                engaged,
                values: &mut values,
            };
            network.set_control(&mut state, 0, value);
            let indicator = state.values[1];
            (engaged.clone(), indicator)
        };
        assert_eq!(move_to(40.0, &mut engaged), (BTreeSet::from([0]), 87.0));
        assert_eq!(move_to(39.0, &mut engaged).0, BTreeSet::from([1]));
        assert_eq!(move_to(100.0, &mut engaged).0, BTreeSet::from([0, 3]));
        // It is pressed again when the control comes back to its step
        engaged.remove(&3);
        assert_eq!(move_to(90.0, &mut engaged).0, BTreeSet::from([0]));
        assert_eq!(move_to(79.0, &mut engaged).0, BTreeSet::from([0]));
        assert_eq!(move_to(80.0, &mut engaged).0, BTreeSet::from([0, 3]));
    }

    #[test]
    fn controls_are_calculated_from_each_other() {
        let control = |default: f32| Control {
            default,
            ..Default::default()
        };
        // 2 = 0 * 1 / 127, and 3 takes the value of 0 while the switch 0 is on
        let product = ControlLink {
            second: Some((ControlOperation::Multiply, 1, 0.0, 1.0)),
            dest_coefficient: 1.0 / 127.0,
            ..ControlLink::new(0, 2)
        };
        let preset = ControlLink {
            condition: Some((0, true)),
            ..ControlLink::new(0, 3)
        };
        let controls = vec![control(127.0), control(64.0), control(0.0), control(5.0)];
        let network = SwitchNetwork::new(
            vec![],
            vec![],
            controls,
            vec![],
            vec![product, preset],
            &HashSet::from([0]),
        );
        let mut engaged = BTreeSet::new();
        let mut values = network.start(&mut engaged);
        assert_eq!(values, [127.0, 64.0, 64.0, 5.0]);
        let mut state = NetworkState {
            engaged: &mut engaged,
            values: &mut values,
        };
        network.set_control(&mut state, 1, 127.0);
        network.set_switch(&mut state, 0, true);
        network.set_switch(&mut state, 0, false);
        network.set_control(&mut state, 0, 100.0);
        assert_eq!(values, [100.0, 127.0, 100.0, 127.0]);
    }

    #[test]
    fn switches_in_a_circle_come_to_an_end() {
        let inverted = Link {
            source_on: false,
            ..Link::follow(1, 0)
        };
        let network = network(vec![Link::follow(0, 1), inverted], vec![]);
        let mut engaged = BTreeSet::new();
        set(&network, &mut engaged, 0, true);
    }
}
