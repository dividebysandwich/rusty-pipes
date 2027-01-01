//! Reads the switches of a Hauptwerk console and how they act on each other
//! into a `SwitchNetwork`.
//!
//! A definition has a switch for every key and every pipe as well. Only those
//! are taken that are shown on a page or lead to a stop, a coupler or a tremulant.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use crate::organ::{Enclosure, Organ, VoicedLevel, Voicing};
use crate::organ_hauptwerk::{Fields, field, field_num, numeric};
use crate::organ_switches::{Switch, SwitchFunction, SwitchLogic};
use crate::switch_network::{
    CONTROL_MAX, Control, ControlLink, ControlOperation, Link, LinkAction, NetworkCombination,
    NetworkState, Stage, StoredSwitch, SwitchNetwork,
};

/// More switches than any console has. A definition that needs more is
/// played without its network.
const MAX_SWITCHES: usize = 30_000;

/// How many switches that are not knobs are offered in the lists.
const MAX_SHARED_SWITCHES: usize = 48;

/// How far a knob can be from what it turns on.
const MAX_KNOB_DISTANCE: usize = 12;

/// What the stops, couplers and tremulants are turned on by.
pub(crate) struct Outputs<'a> {
    /// Index of the stop -> ID of its switch
    pub stops: Vec<(usize, &'a str)>,
    pub couplers: Vec<(usize, &'a str)>,
    pub tremulants: Vec<(&'a str, &'a str)>,
    /// ID of the control of the shutters -> index of the enclosure
    pub enclosures: Vec<(&'a str, usize)>,
    /// ID of the control that scales the volume of a rank, and the ID of the rank
    pub levels: Vec<(&'a str, &'a str)>,
}

/// Where the switches and controls of the definition ended up.
#[derive(Default)]
pub(crate) struct NetworkRefs {
    /// ID of the switch -> index into `Organ::switches`
    pub switches: HashMap<String, usize>,
    /// ID of the control -> index into `Organ::enclosures`
    pub enclosures: HashMap<String, usize>,
}

fn is_yes(fields: &Fields, name: &str) -> bool {
    field(fields, name) == Some("Y")
}

fn normalized(name: &str) -> String {
    let words: Vec<_> = name.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

struct Source<'a> {
    extras: &'a HashMap<String, Vec<Fields>>,
}

impl<'a> Source<'a> {
    fn list(&self, name: &str) -> &'a [Fields] {
        self.extras.get(name).map_or(&[], Vec::as_slice)
    }

    /// The rows of a list by the value of one of their fields.
    fn group(&self, list: &str, key: &str) -> HashMap<&'a str, Vec<&'a Fields>> {
        let mut groups: HashMap<&str, Vec<&Fields>> = HashMap::new();
        for row in self.list(list) {
            if let Some(value) = field(row, key) {
                groups.entry(value).or_default().push(row);
            }
        }
        groups
    }
}

/// The switches and controls that the console needs, by their IDs.
struct Needed<'a> {
    switches: HashSet<&'a str>,
    controls: HashSet<&'a str>,
}

fn find_needed<'a>(source: &Source<'a>, outputs: &Outputs<'a>) -> Needed<'a> {
    // Keys are played through the manuals, not through their switches
    let mut keys: HashSet<&str> = HashSet::new();
    for list in ["DivisionInput", "KeyboardKey"] {
        keys.extend(source.list(list).iter().filter_map(|k| field(k, "SwitchID")));
    }
    let links_to = source.group("SwitchLinkage", "DestSwitchID");
    let elements_of = source.group("CombinationElement", "ControlledSwitchID");
    let combinations: HashMap<&str, &Fields> = source
        .list("Combination")
        .iter()
        .filter_map(|c| Some((field(c, "CombinationID")?, c)))
        .collect();
    let stages_of = source.group("ContinuousControlStageSwitch", "ControlledSwitchID");
    let control_links_to = source.group("ContinuousControlLinkage", "DestControlID");
    let double_links_to = source.group("ContinuousControlDoubleLinkage", "DestControl_ID");

    let mut needed = Needed {
        switches: HashSet::new(),
        controls: HashSet::new(),
    };
    let mut switches: VecDeque<&str> = VecDeque::new();
    let mut controls: VecDeque<&str> = VecDeque::new();
    switches.extend(outputs.stops.iter().map(|(_, id)| *id));
    switches.extend(outputs.couplers.iter().map(|(_, id)| *id));
    switches.extend(outputs.tremulants.iter().map(|(_, id)| *id));
    let shown = source.list("Switch").iter();
    let shown = shown.filter(|s| field(s, "Disp_ImageSetInstanceID").is_some());
    switches.extend(shown.filter_map(|s| field(s, "SwitchID")));
    controls.extend(outputs.enclosures.iter().map(|(id, _)| *id));
    controls.extend(outputs.levels.iter().map(|(id, _)| *id));
    let shown = source.list("ContinuousControl").iter();
    let shown = shown.filter(|c| field(c, "ImageSetInstanceID").is_some());
    controls.extend(shown.filter_map(|c| field(c, "ControlID")));

    loop {
        if let Some(id) = switches.pop_front() {
            if keys.contains(id) || !needed.switches.insert(id) {
                continue;
            }
            if needed.switches.len() > MAX_SWITCHES {
                break;
            }
            for link in links_to.get(id).into_iter().flatten() {
                switches.extend(field(link, "SourceSwitchID"));
                switches.extend(field(link, "ConditionSwitchID"));
            }
            for element in elements_of.get(id).into_iter().flatten() {
                let combination = field(element, "CombinationID");
                let combination = combination.and_then(|id| combinations.get(id));
                switches.extend(combination.and_then(|c| field(c, "ActivatingSwitchID")));
                switches.extend(field(element, "MemorySwitchID"));
            }
            for stage in stages_of.get(id).into_iter().flatten() {
                controls.extend(field(stage, "ContinuousControlID"));
            }
        } else if let Some(id) = controls.pop_front() {
            if !needed.controls.insert(id) {
                continue;
            }
            for link in control_links_to.get(id).into_iter().flatten() {
                controls.extend(field(link, "SourceControlID"));
                switches.extend(field(link, "ConditionSwitchID"));
            }
            for link in double_links_to.get(id).into_iter().flatten() {
                controls.extend(field(link, "FirstSourceControl_ID"));
                controls.extend(field(link, "SecondSourceControl_ID"));
            }
        } else {
            break;
        }
    }
    needed
}

fn link_action(fields: &Fields, name: &str, default: LinkAction) -> LinkAction {
    match field(fields, name) {
        Some("1") => LinkAction::Engage,
        Some("2") => LinkAction::Disengage,
        Some(_) => LinkAction::Nothing,
        None => default,
    }
}

/// A switch with the state that a link or another object wants it in.
fn condition(
    fields: &Fields,
    switches: &HashMap<String, usize>,
) -> Result<Option<(usize, bool)>, ()> {
    match field(fields, "ConditionSwitchID") {
        None => Ok(None),
        Some(id) => {
            let index = *switches.get(id).ok_or(())?;
            Ok(Some((index, field(fields, "ConditionSwitchLinkIfEngaged") != Some("N"))))
        }
    }
}

fn read_links(source: &Source, switches: &HashMap<String, usize>) -> Vec<Link> {
    let mut links = Vec::new();
    for row in source.list("SwitchLinkage") {
        let index = |name: &str| field(row, name).and_then(|id| switches.get(id)).copied();
        let (Some(from), Some(dest)) = (index("SourceSwitchID"), index("DestSwitchID")) else {
            continue;
        };
        let Ok(condition) = condition(row, switches) else {
            continue;
        };
        links.push(Link {
            source: from,
            dest,
            source_on: field(row, "SourceSwitchLinkIfEngaged") != Some("N"),
            condition,
            reevaluates: field(row, "ReevaluateIfCondSwitchChangesState") != Some("N"),
            on_activation: link_action(row, "EngageLinkActionCode", LinkAction::Engage),
            on_deactivation: link_action(row, "DisengageLinkActionCode", LinkAction::Disengage),
        });
    }
    links
}

/// The combinations that the console recalls by itself. `captured` are the IDs of
/// those that the player stores registrations in, which are kept apart.
fn read_combinations(
    source: &Source,
    switches: &HashMap<String, usize>,
    captured: &HashSet<&str>,
) -> Vec<NetworkCombination> {
    let elements_of = source.group("CombinationElement", "CombinationID");
    let mut combinations = Vec::new();
    // The stages of a crescendo are numbered in their order
    let mut rows: Vec<&Fields> = source.list("Combination").iter().collect();
    rows.sort_by_key(|row| numeric(field(row, "CombinationID").unwrap_or("")));
    for row in rows {
        let Some(id) = field(row, "CombinationID").filter(|id| !captured.contains(id)) else {
            continue;
        };
        let activator = field(row, "ActivatingSwitchID").and_then(|id| switches.get(id));
        let Some(&activator) = activator else {
            continue;
        };
        let elements = elements_of.get(id).into_iter().flatten();
        let elements = elements.filter_map(|element| {
            let switch = *switches.get(field(element, "ControlledSwitchID")?)?;
            let memory = field(element, "MemorySwitchID");
            Some(StoredSwitch {
                switch,
                memory: memory.and_then(|id| switches.get(id)).copied(),
                stored: is_yes(element, "InitialStoredStateIsEngaged"),
                inverted: is_yes(element, "InvertStoredStateWhenActivating"),
            })
        });
        combinations.push(NetworkCombination {
            activator,
            can_engage: field(row, "CanEngageControlledSwitches") != Some("N"),
            can_disengage: field(row, "CanDisengageControlledSwitches") != Some("N"),
            is_stage: field(row, "CombinationTypeCode") == Some("4"),
            elements: elements.collect(),
        });
    }
    combinations
}

fn read_control_links(
    source: &Source,
    controls: &HashMap<&str, usize>,
    switches: &HashMap<String, usize>,
) -> Vec<ControlLink> {
    let mut links = Vec::new();
    let number = |row: &Fields, name: &str, default: f32| {
        let value = field_num::<f32>(row, name).filter(|v| v.is_finite());
        value.unwrap_or(default)
    };
    for row in source.list("ContinuousControlLinkage") {
        let index = |name: &str| field(row, name).and_then(|id| controls.get(id)).copied();
        let (Some(from), Some(dest)) = (index("SourceControlID"), index("DestControlID")) else {
            continue;
        };
        let Ok(condition) = condition(row, switches) else {
            continue;
        };
        // Only a plain link rescales. The others follow with a delay, which is left out.
        let is_plain = field(row, "LinkTypeCode") == Some("1");
        links.push(ControlLink {
            increment: number(row, "SourceControlValueIncrement", 0.0) * is_plain as u8 as f32,
            coefficient: if is_plain {
                number(row, "SourceControlValueCoefficient", 1.0)
            } else {
                1.0
            },
            inverted: is_plain && is_yes(row, "InvertSourceControlValue"),
            condition,
            ..ControlLink::new(from, dest)
        });
    }
    for row in source.list("ContinuousControlDoubleLinkage") {
        let index = |name: &str| field(row, name).and_then(|id| controls.get(id)).copied();
        let (Some(first), Some(second), Some(dest)) = (
            index("FirstSourceControl_ID"),
            index("SecondSourceControl_ID"),
            index("DestControl_ID"),
        ) else {
            continue;
        };
        let operation = match field(row, "BinaryOperationCode") {
            Some("1") => ControlOperation::Add,
            Some("2") => ControlOperation::Subtract,
            _ => ControlOperation::Multiply,
        };
        links.push(ControlLink {
            increment: number(row, "FirstSourceControl_Increment", 0.0),
            coefficient: number(row, "FirstSourceControl_Coefficient", 1.0),
            second: Some((
                operation,
                second,
                number(row, "SecondSourceControl_Increment", 0.0),
                number(row, "SecondSourceControl_Coefficient", 1.0),
            )),
            dest_increment: number(row, "DestControl_Increment", 0.0),
            dest_coefficient: number(row, "DestControl_Coefficient", 1.0),
            ..ControlLink::new(first, dest)
        });
    }
    links
}

/// The switch that the player turns for each of the `outputs`: the nearest one
/// that turns it on, and rather one with its name.
fn find_knobs(
    organ: &Organ,
    links: &[Link],
    is_knob: &dyn Fn(usize) -> bool,
    outputs: &[(usize, String)],
) -> Vec<Option<usize>> {
    let mut sources: HashMap<usize, Vec<usize>> = HashMap::new();
    for link in links {
        if link.on_activation == LinkAction::Engage && link.source_on {
            sources.entry(link.dest).or_default().push(link.source);
        }
    }
    let find = |switch: usize, name: &str| {
        let name = normalized(name);
        let mut seen = HashSet::from([switch]);
        let mut frontier = vec![switch];
        let mut nearest = None;
        for _ in 0..=MAX_KNOB_DISTANCE {
            let candidates = frontier.iter().copied().filter(|&s| is_knob(s));
            let mut candidates: Vec<usize> = candidates.collect();
            candidates.sort_unstable();
            // The loader may have put the division in front of the name of a stop
            let has_name = |&s: &usize| {
                let own = normalized(&organ.switches[s].name);
                !own.is_empty() && (name.ends_with(&own) || own.ends_with(&name))
            };
            if let Some(found) = candidates.iter().copied().find(has_name) {
                return Some(found);
            }
            nearest = nearest.or(candidates.first().copied());
            let next = frontier.iter().flat_map(|s| sources.get(s).into_iter().flatten());
            frontier = next.copied().filter(|s| seen.insert(*s)).collect();
            if frontier.is_empty() || frontier.len() > 256 {
                break;
            }
        }
        nearest
    };
    outputs.iter().map(|(switch, name)| find(*switch, name)).collect()
}

/// The switch that lets the pipes of a stop sound. The switch of a stop can be its
/// knob, which then acts on its pipes through others that follow it and that e.g.
/// a crescendo turns on as well.
fn find_sounding_switch<'a>(source: &Source<'a>, switch: &'a str) -> &'a str {
    let shown: HashSet<&str> = source
        .list("Switch")
        .iter()
        .filter(|s| field(s, "Disp_ImageSetInstanceID").is_some())
        .filter_map(|s| field(s, "SwitchID"))
        .collect();
    let links_from = source.group("SwitchLinkage", "SourceSwitchID");
    let mut found = switch;
    for _ in 0..MAX_KNOB_DISTANCE {
        let links = links_from.get(found).into_iter().flatten();
        let follows = |link: &&&Fields| {
            link_action(link, "EngageLinkActionCode", LinkAction::Engage) == LinkAction::Engage
                && field(link, "SourceSwitchLinkIfEngaged") != Some("N")
        };
        let next = links.filter(follows).filter_map(|l| field(l, "DestSwitchID"));
        let next: Vec<&str> = next.filter(|id| !shown.contains(id)).collect();
        match next.as_slice() {
            [only] if *only != switch => found = only,
            _ => break,
        }
    }
    found
}

/// Builds the network of the console. The stops, couplers and tremulants then
/// follow their switches. Returns `None`, and leaves the organ alone, if the
/// definition has no switches to speak of or if its knobs wouldn't turn on the stops,
/// which can be the case if it relies on something that isn't modelled.
pub(crate) fn build_switch_network(
    organ: &mut Organ,
    extras: &HashMap<String, Vec<Fields>>,
    outputs: &Outputs,
    captured_combinations: &HashSet<&str>,
) -> Option<NetworkRefs> {
    let source = Source { extras };
    let stops = outputs.stops.iter();
    let outputs = &Outputs {
        stops: stops
            .map(|(stop, id)| (*stop, find_sounding_switch(&source, id)))
            .collect(),
        couplers: outputs.couplers.clone(),
        tremulants: outputs.tremulants.clone(),
        enclosures: outputs.enclosures.clone(),
        levels: outputs.levels.clone(),
    };
    let needed = find_needed(&source, outputs);
    if needed.switches.is_empty() || needed.switches.len() > MAX_SWITCHES {
        return None;
    }

    // --- Switches ---
    let mut rows: Vec<(&str, &Fields)> = source
        .list("Switch")
        .iter()
        .filter_map(|s| Some((field(s, "SwitchID")?, s)))
        .filter(|(id, _)| needed.switches.contains(id))
        .collect();
    rows.sort_by_key(|(id, _)| numeric(id));
    rows.dedup_by_key(|(id, _)| *id);
    let mut refs = NetworkRefs::default();
    for (index, (id, _)) in rows.iter().enumerate() {
        refs.switches.insert(id.to_string(), index);
    }
    let links = read_links(&source, &refs.switches);
    let combinations = read_combinations(&source, &refs.switches, captured_combinations);

    // --- Controls ---
    // The pressure of the wind is there as long as the blower runs
    let wind = source.list("WindCompartment").iter();
    let pressures: HashSet<&str> = wind
        .filter_map(|w| field(w, "PressureOutputContinuousControlID"))
        .collect();
    let mut control_rows: Vec<(&str, &Fields)> = source
        .list("ContinuousControl")
        .iter()
        .filter_map(|c| Some((field(c, "ControlID")?, c)))
        .filter(|(id, _)| needed.controls.contains(id))
        .collect();
    control_rows.sort_by_key(|(id, _)| numeric(id));
    control_rows.dedup_by_key(|(id, _)| *id);
    let control_index: HashMap<&str, usize> = control_rows
        .iter()
        .enumerate()
        .map(|(index, (id, _))| (*id, index))
        .collect();
    let controls: Vec<Control> = control_rows
        .iter()
        .map(|(id, row)| Control {
            id: id.to_string(),
            name: field(row, "Name").unwrap_or("").to_string(),
            default: if pressures.contains(id) {
                CONTROL_MAX
            } else {
                let default = field_num::<f32>(row, "DefaultValue").unwrap_or(0.0);
                default.clamp(0.0, CONTROL_MAX)
            },
        })
        .collect();
    let mut stages = Vec::new();
    for row in source.list("ContinuousControlStageSwitch") {
        let control = field(row, "ContinuousControlID").and_then(|id| control_index.get(id));
        let switch = field(row, "ControlledSwitchID").and_then(|id| refs.switches.get(id));
        let value = field_num::<f32>(row, "ContinuousControlValue");
        let (Some(&control), Some(&switch), Some(value)) = (control, switch, value) else {
            continue;
        };
        stages.push(Stage {
            control,
            value,
            switch,
            engage_rising: is_yes(row, "EngageWhenValueIncreasing"),
            engage_falling: is_yes(row, "EngageWhenValueDecreasing"),
            disengage_rising: is_yes(row, "DisengageWhenValueIncreasing"),
            disengage_falling: is_yes(row, "DisengageWhenValueDecreasing"),
        });
    }
    let control_links = read_control_links(&source, &control_index, &refs.switches);

    // --- The network ---
    let is_clickable = |row: &Fields| field(row, "Clickable") != Some("N");
    let is_shown = |row: &Fields| field(row, "Disp_ImageSetInstanceID").is_some();
    let operated: HashSet<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, (_, row))| is_clickable(row) && is_shown(row))
        .map(|(index, _)| index)
        .collect();
    let network = SwitchNetwork::new(
        links.clone(),
        combinations,
        controls,
        stages,
        control_links,
        &operated,
    );
    let switches: Vec<Switch> = rows
        .iter()
        .enumerate()
        .map(|(index, (id, row))| Switch {
            id: id.to_string(),
            name: field(row, "Name").unwrap_or("").trim().to_string(),
            default_engaged: is_yes(row, "DefaultToEngaged"),
            momentary: field(row, "Latching") == Some("N"),
            is_driven: network.is_driven(index),
            is_indicator: !operated.contains(&index),
            ..Default::default()
        })
        .collect();

    // --- What follows the switches, and its knobs ---
    let index_of = |id: &str| refs.switches.get(id).copied();
    let stops = outputs.stops.iter();
    let stops: Vec<(usize, usize)> = stops
        .filter_map(|(stop, id)| Some((*stop, index_of(id)?)))
        .collect();
    let couplers = outputs.couplers.iter();
    let couplers: Vec<(usize, usize)> = couplers
        .filter_map(|(coupler, id)| Some((*coupler, index_of(id)?)))
        .collect();
    let tremulants = outputs.tremulants.iter();
    let tremulants: Vec<(&str, usize)> = tremulants
        .filter_map(|(tremulant, id)| Some((*tremulant, index_of(id)?)))
        .collect();
    let stop_names = stops.iter().map(|(i, s)| (*s, organ.stops[*i].name.clone()));
    let coupler_names = couplers.iter();
    let coupler_names = coupler_names.map(|(i, s)| (*s, organ.couplers[*i].name.clone()));
    let tremulant_names = tremulants.iter().map(|(id, s)| {
        let name = organ.tremulants.get(*id).map(|t| t.name.clone());
        (*s, name.unwrap_or_default())
    });
    let named: Vec<(usize, String)> = stop_names
        .chain(coupler_names)
        .chain(tremulant_names)
        .collect();
    let previous = std::mem::replace(&mut organ.switches, switches);
    let is_knob = |s: usize| operated.contains(&s) && !organ.switches[s].momentary;
    let knobs = find_knobs(organ, &links, &is_knob, &named);

    // The knobs have to work: something that isn't modelled may be in their way
    let mut engaged: BTreeSet<usize> = organ.switches.iter().enumerate()
        .filter(|(_, s)| s.default_engaged)
        .map(|(i, _)| i)
        .collect();
    let mut values = network.start(&mut engaged);
    let mut state = NetworkState {
        engaged: &mut engaged,
        values: &mut values,
    };
    let mut working = 0;
    for ((switch, _), knob) in named.iter().zip(&knobs) {
        let Some(knob) = *knob else {
            continue;
        };
        let was_on = state.engaged.contains(&knob);
        network.set_switch(&mut state, knob, true);
        working += state.engaged.contains(switch) as usize;
        network.set_switch(&mut state, knob, was_on);
    }
    if working * 2 < stops.len().max(1) {
        log::warn!(
            "The switches of the console are not used: only {} of {} knobs work",
            working,
            named.len()
        );
        organ.switches = previous;
        return None;
    }

    let follows = |switch: usize| {
        Some(SwitchLogic {
            function: SwitchFunction::And,
            switches: vec![switch],
        })
    };
    let mut knobs = knobs.into_iter();
    for (stop, switch) in &stops {
        let stop = &mut organ.stops[*stop];
        stop.follows = follows(*switch);
        stop.knob = knobs.next().flatten();
        stop.default_engaged = false;
    }
    for (coupler, switch) in &couplers {
        let coupler = &mut organ.couplers[*coupler];
        coupler.follows = follows(*switch);
        coupler.knob = knobs.next().flatten();
        coupler.default_engaged = false;
    }
    for (id, switch) in &tremulants {
        let knob = knobs.next().flatten();
        if let Some(tremulant) = organ.tremulants.get_mut(*id) {
            tremulant.follows = follows(*switch);
            tremulant.knob = knob;
        }
    }
    let stop_knobs = organ.stops.iter().filter_map(|s| s.knob);
    let coupler_knobs = organ.couplers.iter().filter_map(|c| c.knob);
    let tremulant_knobs = organ.tremulants.values().filter_map(|t| t.knob);
    let all_knobs: HashSet<usize> = stop_knobs
        .chain(coupler_knobs)
        .chain(tremulant_knobs)
        .collect();
    for &knob in &all_knobs {
        organ.switches[knob].cancel_state = Some(false);
    }

    // --- Buttons for the lists: those of the main page that aren't knobs ---
    let general = source.list("_General").first();
    let main_page = general.and_then(|g| field(g, "SpecialObjects_DefaultDisplayPageID"));
    let capture = general.and_then(|g| field(g, "SpecialObjects_MasterCaptureSwitchID"));
    let pages: HashMap<&str, &str> = source
        .list("ImageSetInstance")
        .iter()
        .filter_map(|i| Some((field(i, "ImageSetInstanceID")?, field(i, "DisplayPageID")?)))
        .collect();
    // A knob can have a twin on another page that turns with it
    let is_twin = |switch: usize| {
        let mut twins = links.iter().filter(|l| l.condition.is_none() && l.source_on);
        twins.any(|l| {
            (l.source == switch && all_knobs.contains(&l.dest))
                || (l.dest == switch && all_knobs.contains(&l.source))
        })
    };
    let activators: HashSet<&str> = source
        .list("Combination")
        .iter()
        .filter(|c| field(c, "CombinationID").is_some_and(|id| captured_combinations.contains(id)))
        .filter_map(|c| field(c, "ActivatingSwitchID"))
        .collect();
    let mut shared = Vec::new();
    for (index, (id, row)) in rows.iter().enumerate() {
        let page = field(row, "Disp_ImageSetInstanceID").and_then(|i| pages.get(i));
        let is_button = operated.contains(&index)
            && !all_knobs.contains(&index)
            && !is_twin(index)
            && Some(*id) != capture
            && !activators.contains(id);
        if is_button && page.is_some() && page.copied() == main_page {
            shared.push(index);
        }
    }
    shared.truncate(MAX_SHARED_SWITCHES);
    // A button that is only pressed shows what it did with a lamp
    let find_lamp = |button: usize| {
        let lights = |link: &&Link| {
            let lamp = &organ.switches[link.dest];
            link.source == button
                && link.source_on
                && link.on_activation == LinkAction::Engage
                && lamp.is_indicator
                && !lamp.momentary
                && is_shown(rows[link.dest].1)
        };
        links.iter().find(lights).map(|link| link.dest)
    };
    let buttons = shared.iter().filter(|&&s| organ.switches[s].momentary);
    let lamps: Vec<(usize, Option<usize>)> = buttons.map(|&s| (s, find_lamp(s))).collect();
    for (button, lamp) in lamps {
        organ.switches[button].lamp = lamp;
    }
    organ.shared_switches = shared;

    // --- Pedals and sliders ---
    for (id, index) in &outputs.enclosures {
        if let Some(control) = control_index.get(id) {
            organ.enclosures[*index].control = Some(*control);
            refs.enclosures.insert(id.to_string(), *index);
        }
    }
    for (id, row) in &control_rows {
        if field(row, "ImageSetInstanceID").is_none() || refs.enclosures.contains_key(*id) {
            continue;
        }
        let is_fixed = field(row, "Clickable") == Some("N");
        refs.enclosures.insert(id.to_string(), organ.enclosures.len());
        organ.enclosures.push(Enclosure {
            id: format!("control {}", id),
            name: field(row, "Name").unwrap_or("").trim().to_string(),
            min_level: 1.0,
            control: control_index.get(id).copied(),
            is_unlisted: is_fixed || !is_yes(row, "AccessibleForInput"),
            is_fixed,
        });
    }

    // --- Levels of ranks that sliders set ---
    let sliders = organ.enclosures.iter().enumerate();
    let sliders: Vec<(usize, usize)> = sliders
        .filter(|(_, e)| !e.is_fixed)
        .filter_map(|(index, e)| Some((index, e.control?)))
        .collect();
    let switches = organ.switches.iter().enumerate();
    let defaults = switches.filter(|(_, s)| s.default_engaged).map(|(i, _)| i);
    let defaults: BTreeSet<usize> = defaults.collect();
    let all_up = |except: Option<usize>| -> Vec<(usize, f32)> {
        let value = |c: usize| if Some(c) == except { 0.0 } else { CONTROL_MAX };
        sliders.iter().map(|(_, c)| (*c, value(*c))).collect()
    };
    let full = network.evaluate_controls(&defaults, &all_up(None));
    let mut level_controls: Vec<&str> = outputs.levels.iter().map(|(id, _)| *id).collect();
    level_controls.sort_by_key(|id| numeric(id));
    level_controls.dedup();
    let level_controls: Vec<(&str, usize)> = level_controls
        .into_iter()
        .filter_map(|id| Some((id, *control_index.get(id)?)))
        .filter(|(_, control)| full[*control] > 0.0)
        .collect();
    log::debug!(
        "Levels: {} ranks, {} controls, {} sliders",
        outputs.levels.len(),
        level_controls.len(),
        sliders.len()
    );
    // Only the sliders that change a level are watched
    let mut voicing = Voicing::default();
    let mut dependent: HashSet<usize> = HashSet::new();
    for (index, control) in &sliders {
        let without = network.evaluate_controls(&defaults, &all_up(Some(*control)));
        let changed = level_controls.iter().filter(|(_, c)| without[*c] != full[*c]);
        let changed: Vec<usize> = changed.map(|(_, c)| *c).collect();
        if !changed.is_empty() {
            voicing.sliders.push(*index);
            dependent.extend(changed);
        }
    }
    for (id, control) in level_controls {
        if !dependent.contains(&control) {
            continue;
        }
        let enclosure = organ.enclosures.len();
        organ.enclosures.push(Enclosure {
            id: format!("level {}", id),
            name: network.controls[control].name.clone(),
            min_level: 0.0,
            control: None,
            is_unlisted: true,
            is_fixed: true,
        });
        voicing.levels.push(VoicedLevel {
            control,
            full: full[control],
            enclosure,
        });
        for (_, rank) in outputs.levels.iter().filter(|(level, _)| *level == id) {
            if let Some(rank) = organ.ranks.get_mut(*rank) {
                let boxes = rank.enclosures.iter().copied().chain([enclosure]);
                rank.enclosures = boxes.collect();
            }
        }
    }
    organ.voicing = voicing;

    organ.switch_network = Some(network);
    Some(refs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console_state::{ConsoleSettings, ConsoleState};
    use crate::organ::Stop;

    fn rows(rows: &[&[(&str, &str)]]) -> Vec<Fields> {
        let row = |row: &&[(&str, &str)]| {
            let fields = row.iter().map(|(k, v)| (k.to_string(), v.to_string()));
            fields.collect()
        };
        rows.iter().map(row).collect()
    }

    /// A stop with a knob (1), its twin on another page (2) and the switch that
    /// lets it sound (3). A piston (4) lights a lamp (5) that recalls a combination,
    /// that the player programs with a knob of its own (6). A crescendo pedal
    /// turns the stop on as well while it is enabled (7).
    fn console() -> Organ {
        let switch = |id: &'static str, name: &'static str, shown: bool| {
            let mut fields = vec![("SwitchID", id), ("Name", name)];
            if shown {
                fields.push(("Disp_ImageSetInstanceID", id));
            }
            fields
        };
        let mut switches = vec![
            switch("1", "Flute 8", true),
            switch("2", "Flute 8", true),
            switch("3", "Post", false),
            switch("4", "Tutti", true),
            switch("5", "Lamp", true),
            switch("6", "Tutti: Flute 8", true),
            switch("7", "Crescendo on", true),
            switch("8", "PostComb", false),
            switch("9", "Crescendo: 1", false),
            switch("10", "Step", false),
            switch("11", "Key", true),
        ];
        switches[3].push(("Latching", "N"));
        switches[4].push(("Clickable", "N"));
        let switches: Vec<&[(&str, &str)]> = switches.iter().map(Vec::as_slice).collect();
        let link = |source: &'static str, dest: &'static str| {
            vec![("SourceSwitchID", source), ("DestSwitchID", dest)]
        };
        let mut links = vec![
            link("1", "2"),
            link("2", "1"),
            link("1", "3"),
            link("8", "3"),
            link("9", "3"),
            link("4", "5"),
        ];
        links[4].push(("ConditionSwitchID", "7"));
        let links: Vec<&[(&str, &str)]> = links.iter().map(Vec::as_slice).collect();
        let instance = |id: &'static str, page: &'static str| {
            vec![("ImageSetInstanceID", id), ("DisplayPageID", page)]
        };
        let instances = [
            instance("1", "1"),
            instance("2", "2"),
            instance("4", "1"),
            instance("5", "1"),
            instance("6", "2"),
            instance("7", "1"),
        ];
        let instances: Vec<&[(&str, &str)]> = instances.iter().map(Vec::as_slice).collect();
        let extras: HashMap<String, Vec<Fields>> = [
            ("Switch", rows(&switches)),
            ("SwitchLinkage", rows(&links)),
            ("ImageSetInstance", rows(&instances)),
            ("KeyboardKey", rows(&[&[("SwitchID", "11")]])),
            (
                "_General",
                rows(&[&[("SpecialObjects_DefaultDisplayPageID", "1")]]),
            ),
            (
                "Combination",
                rows(&[
                    &[("CombinationID", "1"), ("ActivatingSwitchID", "5")],
                    &[
                        ("CombinationID", "2"),
                        ("ActivatingSwitchID", "10"),
                        ("CombinationTypeCode", "4"),
                    ],
                ]),
            ),
            (
                "CombinationElement",
                rows(&[
                    &[
                        ("CombinationID", "1"),
                        ("ControlledSwitchID", "8"),
                        ("MemorySwitchID", "6"),
                    ],
                    &[
                        ("CombinationID", "2"),
                        ("ControlledSwitchID", "9"),
                        ("InitialStoredStateIsEngaged", "Y"),
                    ],
                ]),
            ),
            (
                "ContinuousControl",
                rows(&[
                    &[
                        ("ControlID", "20"),
                        ("Name", "Crescendo"),
                        ("ImageSetInstanceID", "30"),
                        ("AccessibleForInput", "Y"),
                    ],
                    &[
                        ("ControlID", "21"),
                        ("Name", "Noise"),
                        ("ImageSetInstanceID", "31"),
                        ("DefaultValue", "64"),
                    ],
                    &[("ControlID", "22"), ("Name", "Level of the noise")],
                ]),
            ),
            (
                "ContinuousControlLinkage",
                rows(&[&[("SourceControlID", "21"), ("DestControlID", "22")]]),
            ),
            (
                "ContinuousControlStageSwitch",
                rows(&[&[
                    ("ContinuousControlID", "20"),
                    ("ContinuousControlValue", "64"),
                    ("ControlledSwitchID", "10"),
                    ("EngageWhenValueIncreasing", "Y"),
                    ("DisengageWhenValueIncreasing", "Y"),
                ]]),
            ),
        ]
        .map(|(name, rows)| (name.to_string(), rows))
        .into();
        let mut organ = Organ {
            stops: vec![Stop {
                name: "Great Flute 8".to_string(),
                ..Default::default()
            }],
            ranks: [("r1".to_string(), Default::default())].into(),
            ..Default::default()
        };
        let outputs = Outputs {
            stops: vec![(0, "1")],
            couplers: Vec::new(),
            tremulants: Vec::new(),
            enclosures: Vec::new(),
            levels: vec![("22", "r1")],
        };
        let refs = build_switch_network(&mut organ, &extras, &outputs, &HashSet::new());
        assert_eq!(refs.unwrap().enclosures["20"], 0);
        organ
    }

    #[test]
    fn reads_the_switches_of_a_console() {
        let organ = console();
        let ids: Vec<&str> = organ.switches.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]);
        // The stop follows the switch that is nearest to its pipes
        let stop = &organ.stops[0];
        assert_eq!(stop.follows.as_ref().unwrap().switches, [2]);
        assert_eq!(stop.knob, Some(0));
        assert_eq!(organ.switches[0].cancel_state, Some(false));
        assert!(organ.switches[2].is_driven && !organ.switches[7].is_driven);
        assert!(organ.switches[3].momentary && organ.switches[4].is_indicator);
        // The lists offer the buttons of the main page
        assert_eq!(organ.shared_switches, [3, 6]);
        assert_eq!(organ.switches[3].lamp, Some(4));
        let pedal = &organ.enclosures[0];
        assert_eq!((pedal.name.as_str(), pedal.control), ("Crescendo", Some(0)));
        assert!(!pedal.is_unlisted && !pedal.is_fixed);
    }

    #[test]
    fn sliders_set_the_levels_of_ranks() {
        let organ = console();
        // The slider of the page and the level, which is kept as an enclosure
        let names: Vec<&str> = organ.enclosures.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Crescendo", "Noise", "Level of the noise"]);
        assert!(organ.enclosures[1].is_unlisted && organ.enclosures[2].is_fixed);
        assert_eq!(organ.voicing.sliders, [1]);
        assert_eq!(*organ.ranks["r1"].enclosures, [2]);
        assert!(organ.list_swell_boxes().is_empty());

        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        assert_eq!(console.enclosure_positions[2], 64.0 / 127.0);
        assert_eq!(console.enclosure_gain(&organ, 2), 64.0 / 127.0);
        console.enclosure_positions[1] = 1.0;
        console.move_control(&organ, 1);
        assert_eq!(console.follow_controls(&organ), [2]);
        assert_eq!(console.enclosure_positions[2], 1.0);
    }

    #[test]
    fn plays_the_console() {
        let organ = console();
        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        let turn = |console: &mut ConsoleState, switch: usize, on: bool| {
            console.set_switch(&organ, switch, on);
            console.follow_switches(&organ);
            console.engaged_stops.contains(&0)
        };
        assert!(turn(&mut console, 1, true));
        assert!(console.is_stop_drawn(&organ, 0));
        assert!(!turn(&mut console, 0, false));

        // Cancelling turns the knob, and its twin follows
        turn(&mut console, 0, true);
        let mut wanted = console.engaged_switches.clone();
        wanted.remove(&0);
        console.turn_switches(&organ, &wanted);
        assert!(!console.engaged_switches.contains(&0) && !console.engaged_switches.contains(&1));
        console.follow_switches(&organ);

        // The combination does what it is programmed to
        turn(&mut console, 3, true);
        assert!(!turn(&mut console, 3, false));
        turn(&mut console, 5, true);
        turn(&mut console, 3, true);
        assert!(turn(&mut console, 3, false));
        assert!(!console.is_stop_drawn(&organ, 0));
        turn(&mut console, 5, false);
        turn(&mut console, 3, true);
        assert!(!turn(&mut console, 3, false));

        // The crescendo only acts while it is enabled
        assert_eq!(console.enclosure_positions[0], 0.0);
        console.enclosure_positions[0] = 1.0;
        console.move_control(&organ, 0);
        console.follow_switches(&organ);
        assert!(!console.engaged_stops.contains(&0));
        assert!(turn(&mut console, 6, true));
        assert!(!turn(&mut console, 6, false));

        // What is saved comes back
        turn(&mut console, 6, true);
        let mut settings = ConsoleSettings::default();
        console.store(&organ, &mut settings);
        let saved = settings.switches.as_ref().unwrap();
        assert!(saved.contains_key("9") && !saved.contains_key("3"));
        let restored = ConsoleState::new(&organ, &settings);
        assert_eq!(restored.engaged_switches, console.engaged_switches);
        assert!(restored.engaged_stops.contains(&0));

        // An older version only saved the stops that were drawn
        let old = ConsoleSettings {
            engaged_stops: vec![organ.stops[0].id_str.clone()],
            ..Default::default()
        };
        let restored = ConsoleState::new(&organ, &old);
        assert!(restored.engaged_stops.contains(&0));
        assert!(restored.engaged_switches.is_superset(&BTreeSet::from([0, 1, 2])));
    }
}

#[cfg(test)]
mod real_organ_tests {
    use crate::console_state::{ConsoleSettings, ConsoleState};
    use crate::organ::{Organ, PerspectiveSelection};

    fn press(console: &mut ConsoleState, organ: &Organ, name: &str) {
        let index = organ.switches.iter().position(|s| s.name == name && s.is_operated());
        let index = index.unwrap_or_else(|| panic!("no switch {name}"));
        if organ.switches[index].momentary {
            console.set_switch(organ, index, true);
            console.set_switch(organ, index, false);
        } else {
            let on = !console.engaged_switches.contains(&index);
            console.set_switch(organ, index, on);
        }
        console.follow_switches(organ);
    }

    fn stops(console: &ConsoleState, organ: &Organ) -> Vec<String> {
        let stops = console.engaged_stops.iter();
        stops.map(|&i| organ.stops[i].name.clone()).collect()
    }

    /// Prints what the consoles of real organs do. The paths of their definitions,
    /// separated by colons, are in `RUSTY_PIPES_TEST_ORGANS`.
    #[test]
    #[ignore]
    fn real_consoles() {
        let Ok(list) = std::env::var("RUSTY_PIPES_TEST_ORGANS") else {
            return;
        };
        for path in list.split(':') {
            let organ = crate::organ_hauptwerk::load_hauptwerk(
                std::path::Path::new(path),
                false,
                false,
                true,
                48000,
                &None,
                &PerspectiveSelection::Primary,
            )
            .unwrap();
            println!("ORGAN {} network {}", organ.name, organ.switch_network.is_some());
            let driven = organ.switches.iter().filter(|s| s.is_driven).count();
            let operated = organ.switches.iter().filter(|s| s.is_operated()).count();
            println!(
                "  switches {} driven {} operated {} combinations {}",
                organ.switches.len(),
                driven,
                operated,
                organ.combinations.len()
            );
            let name = |knob: Option<usize>| knob.map(|k| organ.switches[k].name.as_str());
            let without: Vec<&str> = organ
                .stops
                .iter()
                .filter(|s| s.knob.is_none())
                .map(|s| s.name.as_str())
                .collect();
            println!("  stops {} without knob {:?}", organ.stops.len(), without);
            for coupler in &organ.couplers {
                println!("  coupler {} knob {:?}", coupler.name, name(coupler.knob));
            }
            for tremulant in organ.tremulants.values() {
                println!("  tremulant {} knob {:?}", tremulant.name, name(tremulant.knob));
            }
            let shared = organ.shared_switches.iter();
            let shared: Vec<&str> = shared.map(|&i| organ.switches[i].name.as_str()).collect();
            println!("  buttons {:?}", shared);
            for enclosure in organ.enclosures.iter().filter(|e| !e.is_unlisted) {
                println!("  pedal {:?}", enclosure);
            }
            let voicing = &organ.voicing;
            let sliders = voicing.sliders.iter();
            let sliders: Vec<&str> = sliders.map(|&i| organ.enclosures[i].name.as_str()).collect();
            let is_voiced = |r: &&crate::organ::Rank| {
                let mut levels = voicing.levels.iter();
                levels.any(|l| r.enclosures.contains(&l.enclosure))
            };
            println!(
                "  levels {} of {} of {} ranks, set by {:?}",
                voicing.levels.len(),
                organ.ranks.values().filter(is_voiced).count(),
                organ.ranks.len(),
                sliders
            );

            for panel in organ.console_graphics.iter().flat_map(|g| &g.panels) {
                use crate::console_graphics::{PanelElement, PanelTarget};
                let mut counts = [0; 5];
                for element in &panel.elements {
                    match element {
                        PanelElement::Button(button) => match &button.target {
                            PanelTarget::Elements(_) => counts[0] += 1,
                            PanelTarget::Fixed(_) => counts[1] += 1,
                            _ => counts[2] += 1,
                        },
                        PanelElement::Enclosure(e) if e.enclosure.is_some() => counts[3] += 1,
                        PanelElement::Enclosure(_) => counts[4] += 1,
                        _ => {}
                    }
                }
                println!(
                    "  page {}: buttons {} fixed {} other {}, pedals {} fixed {}",
                    panel.name, counts[0], counts[1], counts[2], counts[3], counts[4]
                );
            }

            let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
            let mut voiced: Vec<String> = organ
                .ranks
                .values()
                .filter(is_voiced)
                .map(|r| {
                    let level = voicing.levels.iter().find(|l| r.enclosures.contains(&l.enclosure));
                    let position = console.enclosure_positions[level.unwrap().enclosure];
                    format!("{} {:.2}", r.name, position)
                })
                .collect();
            voiced.sort();
            voiced.truncate(40);
            println!("  voiced ranks {:?}", voiced);
            println!("  at first {:?}", stops(&console, &organ));
            let defaults = organ.switches.iter().filter(|s| s.default_engaged).count();
            println!("  on by default {} on {}", defaults, console.engaged_switches.len());
            let mut working = 0;
            for (index, stop) in organ.stops.iter().enumerate() {
                let Some(knob) = stop.knob else { continue };
                console.set_switch(&organ, knob, true);
                console.follow_switches(&organ);
                let is_on = console.engaged_stops.contains(&index);
                console.set_switch(&organ, knob, false);
                console.follow_switches(&organ);
                let is_off = !console.engaged_stops.contains(&index);
                working += (is_on && is_off) as usize;
                if !(is_on && is_off) {
                    println!("  knob of {} fails: on {} off {}", stop.name, is_on, is_off);
                }
            }
            println!("  working knobs {}", working);

            if let Ok(script) = std::env::var("RUSTY_PIPES_TEST_PRESSES") {
                for step in script.split(';') {
                    if let Some((pedal, position)) = step.split_once('=') {
                        let index = organ.enclosures.iter().position(|e| e.name == pedal);
                        let index = index.unwrap_or_else(|| panic!("no pedal {pedal}"));
                        console.enclosure_positions[index] = position.parse().unwrap();
                        console.move_control(&organ, index);
                        console.follow_controls(&organ);
                        console.follow_switches(&organ);
                    } else {
                        press(&mut console, &organ, step);
                    }
                    println!("  {} -> {:?}", step, stops(&console, &organ));
                    let levels = organ.voicing.levels.iter();
                    let levels: Vec<String> = levels
                        .map(|l| format!("{:.2}", console.enclosure_positions[l.enclosure]))
                        .collect();
                    println!("     levels {}", levels.join(" "));
                    if let Ok(filter) = std::env::var("RUSTY_PIPES_TEST_SHOW") {
                        let on = console.engaged_switches.iter();
                        let on = on.map(|&i| organ.switches[i].name.as_str());
                        let on: Vec<&str> = on.filter(|n| n.contains(&filter)).collect();
                        println!("     {:?} {:?}", on, console.control_values);
                    }
                }
            }
        }
    }
}
