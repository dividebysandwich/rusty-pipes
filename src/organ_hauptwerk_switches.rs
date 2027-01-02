//! Reads the switches of a Hauptwerk console and how they act on each other
//! into a `SwitchNetwork`.
//!
//! A definition has a switch for every key and every pipe as well. Only those
//! are taken that are shown on a page or lead to a stop, a coupler or a tremulant.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use crate::organ::{Enclosure, Organ, PipeVoicing, Setting, TremulantFades, VoicedLevel, Voicing};
use crate::organ_hauptwerk::{Fields, field, field_num, numeric};
use crate::organ_switches::{Switch, SwitchFunction, SwitchLogic};
use crate::switch_network::{
    CONTROL_MAX, Control, ControlLink, ControlOperation, Link, LinkAction, Motion, Moving,
    NetworkCombination, NetworkState, Stage, StoredSwitch, SwitchNetwork,
};
use crate::wind::{
    Bellows, Compartment, PASCAL_PER_INCH, PipeWind, Valve, WindLink, WindModel, WindState,
};

/// More switches than any console has. A definition that needs more is
/// played without its network.
const MAX_SWITCHES: usize = 30_000;

/// How long a step of a control takes whose link gives it a speed.
const SPEED_FIELD: &str = "WillisTypeIncSpeedInMillisecondsPerStepWithOneStepDiff";

/// How far the switch that delays a pipe can be from the one that opens it.
const MAX_DELAY_DISTANCE: usize = 6;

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
    pub pipes: PipeOutputs<'a>,
}

/// What the definition sets for single pipes, each given by the ID of its
/// rank and its note.
#[derive(Default, Clone)]
pub(crate) struct PipeOutputs<'a> {
    /// The ID of the control that retunes the pipe, and the part of its
    /// frequency that a step of the control adds
    pub pitches: Vec<(&'a str, u8, &'a str, f32)>,
    /// The ID of the control that adds to the level of its overtones, and the
    /// frequency where these begin
    pub tones: Vec<(&'a str, u8, &'a str, f32)>,
    /// The ID of the switch that opens the pipe
    pub pallets: Vec<(&'a str, u8, &'a str)>,
    /// The ID of the compartment that the pipe takes its wind from, and what
    /// it does with it
    pub winds: Vec<(&'a str, u8, &'a str, PipeWind)>,
}

/// Where the switches and controls of the definition ended up.
#[derive(Default)]
pub(crate) struct NetworkRefs {
    /// ID of the switch -> index into `Organ::switches`
    pub switches: HashMap<String, usize>,
    /// ID of the control -> index into `Organ::enclosures`
    pub enclosures: HashMap<String, usize>,
    /// The switches that are on while a key is held: ID of the division, note
    /// and index into `Organ::switches`
    pub keys: Vec<(String, u8, usize)>,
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
    // Keys are played through the manuals, not through their switches. Those
    // of the divisions are still there for what else follows the keys, and
    // are turned as the keys are played.
    let list_keys = |list: &str| -> HashSet<&str> {
        let keys = source.list(list).iter();
        keys.filter_map(|k| field(k, "SwitchID")).collect()
    };
    let keys = list_keys("KeyboardKey");
    let division_keys = list_keys("DivisionInput");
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
    controls.extend(outputs.pipes.pitches.iter().map(|(_, _, id, _)| *id));
    controls.extend(outputs.pipes.tones.iter().map(|(_, _, id, _)| *id));
    // What opens and closes the valves of the wind
    for valve in source.list("WindCompartmentLinkage") {
        switches.extend(field(valve, "ValveControllingSwitchID"));
        controls.extend(field(valve, "ValveControllingContinuousControlID"));
    }
    for bellows in source.list("WindCompartment") {
        controls.extend(field(bellows, "Bellows_ExtensionOutputContinuousControlID"));
    }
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
            if division_keys.contains(id) {
                continue;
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
        // Only a plain link rescales. The others take time to follow.
        let link_type = field(row, "LinkTypeCode");
        let is_plain = link_type == Some("1");
        let motion = match link_type {
            Some("2") => Motion::Speed {
                ms_per_step: number(row, SPEED_FIELD, 0.0).max(0.0),
            },
            Some("3") => Motion::Inertia {
                pull: number(row, "InertiaModelTypePositiveAcceleratingCoeff", 0.0),
                damping: number(row, "InertiaModelTypePositiveDampingCoeff", 0.0),
            },
            _ => Motion::Instant,
        };
        links.push(ControlLink {
            motion,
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

/// How many heights of a bellows the opening of its valve is known for.
const VALVE_STEPS: usize = 32;

/// Reads the blower, the bellows and the chests with the openings between
/// them. Also returns the indices of the compartments by their IDs.
fn read_wind<'a>(
    source: &Source<'a>,
    network: &SwitchNetwork,
    defaults: &BTreeSet<usize>,
    switches: &HashMap<String, usize>,
    index_of_control: &dyn Fn(&str) -> Option<usize>,
) -> Option<(WindModel, HashMap<&'a str, usize>)> {
    let number = |row: &Fields, name: &str| {
        let value = field_num::<f32>(row, name).filter(|v| v.is_finite());
        value.unwrap_or(0.0).max(0.0)
    };
    let mut model = WindModel::default();
    let mut indices: HashMap<&str, usize> = HashMap::new();
    // The control that tells how high each bellows is
    let mut heights: Vec<(usize, usize)> = Vec::new();
    for row in source.list("WindCompartment") {
        let Some(id) = field(row, "WindCompartmentID") else {
            continue;
        };
        let index = model.compartments.len();
        indices.insert(id, index);
        let has_bellows = is_yes(row, "Bellows_HasBellows");
        let area = number(row, "Bellows_FrameBaseWidthMetres")
            * number(row, "Bellows_FrameBaseLengthMetres");
        let bellows = Bellows {
            area,
            max_extension: number(row, "Bellows_MaximumExtensionMetres"),
            weight: number(row, "Bellows_MassOfMovingBoardActedOnByGravityKg"),
            inertia: number(row, "Bellows_MassOfMovingBoardGivingRiseToInertiaKg"),
            damping: number(row, "Bellows_PositiveDampingCoefficient"),
        };
        let is_fixed = is_yes(row, "InfiniteVolume");
        let pressure = number(row, "DefaultAirPressureInches") * PASCAL_PER_INCH;
        model.compartments.push(Compartment {
            fixed_pressure: is_fixed.then_some(pressure),
            volume: number(row, "StandardVolumeMetresCubed"),
            bellows: (has_bellows && area > 0.0).then_some(bellows),
        });
        let height = field(row, "Bellows_ExtensionOutputContinuousControlID");
        if let Some(control) = height.and_then(index_of_control) {
            heights.push((index, control));
        }
    }

    let at_rest = network.evaluate_controls(defaults, &[]);
    let mut engaged = defaults.clone();
    network.start(&mut engaged);
    for row in source.list("WindCompartmentLinkage") {
        let compartment = |name: &str| field(row, name).and_then(|id| indices.get(id)).copied();
        let (Some(from), Some(to)) =
            (compartment("FirstWindCompartmentID"), compartment("SecondWindCompartmentID"))
        else {
            continue;
        };
        let (valve, initial_opening) = match field(row, "ValveControlTypeCode") {
            Some("2") => {
                let switch = field(row, "ValveControllingSwitchID");
                let Some(&switch) = switch.and_then(|id| switches.get(id)) else {
                    continue;
                };
                let open_if_on = field(row, "ValveOpenIfControllingSwitchEngaged") != Some("N");
                let is_open = engaged.contains(&switch) == open_if_on;
                (Valve::Switch { switch, open_if_on }, is_open as u8 as f32)
            }
            Some("3") => {
                let control = field(row, "ValveControllingContinuousControlID");
                let Some(control) = control.and_then(index_of_control) else {
                    continue;
                };
                // A valve that follows a bellows is left to the wind itself
                let opening_at = |height: usize, step: usize| {
                    let value = step as f32 * CONTROL_MAX / VALVE_STEPS as f32;
                    let values = network.evaluate_controls(defaults, &[(height, value)]);
                    values[control] / CONTROL_MAX
                };
                let follows = |(_, height): &&(usize, usize)| {
                    opening_at(*height, 0) != opening_at(*height, VALVE_STEPS)
                };
                match heights.iter().find(follows) {
                    Some(&(compartment, height)) => {
                        let steps = 0..=VALVE_STEPS;
                        let openings = steps.map(|step| opening_at(height, step)).collect();
                        let valve = Valve::Bellows {
                            compartment,
                            openings,
                        };
                        (valve, 1.0)
                    }
                    None => (Valve::Control { control }, at_rest[control] / CONTROL_MAX),
                }
            }
            _ => (Valve::Open, 1.0),
        };
        model.links.push(WindLink {
            from,
            to,
            flow: number(row, "MassFlowRateKilogramsPerSecAtReferencePressureDiff"),
            reference: number(row, "ReferencePressureDifferenceInches") * PASCAL_PER_INCH,
            valve,
            initial_opening,
        });
    }
    (!model.links.is_empty()).then_some((model, indices))
}

/// Tells the pipes what the wind does to them. They were recorded with the
/// wind at rest, so that is where they sound as they are. Returns nothing if
/// the wind doesn't reach the pipes even with all valves open: then it isn't
/// understood, and the organ is played without it.
fn place_pipes(
    organ: &mut Organ,
    model: WindModel,
    pipes: Vec<(&str, u8, PipeWind)>,
) -> Option<std::sync::Arc<WindModel>> {
    let mut open = model.clone();
    for link in &mut open.links {
        link.initial_opening = 1.0;
    }
    let rest = WindState::new(std::sync::Arc::new(open));
    let rest = rest.pressures();
    let is_fixed = |compartment: usize| model.compartments[compartment].fixed_pressure.is_some();
    // One that stands on a compartment that never runs out always sounds the same
    let pipes: Vec<(&str, u8, PipeWind)> = pipes
        .into_iter()
        .filter(|(_, _, wind)| !is_fixed(wind.compartment))
        .map(|(rank, note, wind)| {
            let rest = rest[wind.compartment];
            (rank, note, PipeWind { rest, ..wind })
        })
        .collect();
    let is_blown = |wind: &PipeWind| (0.5..1.5).contains(&(wind.rest / wind.reference));
    let blown = pipes.iter().filter(|(_, _, wind)| is_blown(wind)).count();
    log::debug!("Wind: {} of {} pipes get their wind", blown, pipes.len());
    if pipes.is_empty() || blown * 10 < pipes.len() * 9 {
        if !pipes.is_empty() {
            log::warn!("The wind of the organ is left out: it doesn't reach the pipes");
        }
        return None;
    }
    for (rank, note, wind) in pipes {
        let rank = organ.ranks.get_mut(rank);
        if let Some(pipe) = rank.and_then(|r| r.pipes.get_mut(&note)) {
            pipe.voicing.wind = Some(wind);
        }
    }
    Some(std::sync::Arc::new(model))
}

/// The compartments whose pressure depends on the valves that these controls open. The
/// definition doesn't tell on which side of a valve the chest is.
fn list_blown(model: &WindModel, controls: &BTreeSet<usize>) -> BTreeSet<usize> {
    let is_moved = |link: &WindLink| match &link.valve {
        Valve::Control { control } => controls.contains(control),
        _ => false,
    };
    if !model.links.iter().any(is_moved) {
        return BTreeSet::new();
    }
    let pressures_with = |opening: f32| {
        let mut model = model.clone();
        for link in &mut model.links {
            link.initial_opening = if is_moved(link) { opening } else { 1.0 };
        }
        WindState::new(std::sync::Arc::new(model))
            .pressures()
            .to_vec()
    };
    let (open, shut) = (pressures_with(1.0), pressures_with(0.0));
    let is_blown = |index: &usize| {
        let (open, shut) = (open[*index].abs(), shut[*index].abs());
        (open - shut).abs() > MIN_BLOWN_PART * open.max(shut)
    };
    (0..model.compartments.len()).filter(is_blown).collect()
}

/// Whether a pedal changes something that is heard: it moves a swell box, a level or a valve of
/// the wind, or it turns a switch. All but the last can also be done by what follows it.
fn has_effect(organ: &Organ, network: &SwitchNetwork, pedal: usize) -> bool {
    let is_heard = |index: usize| {
        !organ.enclosures[index].blown_ranks.is_empty()
            || organ.voicing.sliders.contains(&index)
            || organ.ranks.values().any(|r| r.enclosures.contains(&index))
    };
    let followers = match organ.enclosures[pedal].control {
        Some(control) => network.list_followers(control),
        None => return is_heard(pedal),
    };
    let follows = |e: &Enclosure| {
        e.control
            .is_some_and(|control| followers.contains(&control))
    };
    let mut enclosures = organ.enclosures.iter().enumerate();
    enclosures.any(|(index, e)| follows(e) && is_heard(index))
        || followers.iter().any(|control| network.has_stages(*control))
}

/// How much of its pressure a chest at least loses when its valve is shut.
const MIN_BLOWN_PART: f32 = 0.01;

/// The longest that the levels of ranks are watched for after a switch was turned.
const MAX_FADE_MS: f32 = 20_000.0;

/// Turns a tremulant on and off again, and sees how long the levels of the
/// ranks take to rise and to fall after each. Nothing if they don't take time.
fn measure_fades(
    network: &SwitchNetwork,
    defaults: &BTreeSet<usize>,
    knob: usize,
    watched: &[usize],
) -> Option<TremulantFades> {
    const STEP_MS: f32 = 10.0;
    let mut engaged = defaults.clone();
    let mut values = network.start(&mut engaged);
    let mut state = NetworkState {
        engaged: &mut engaged,
        values: &mut values,
        moving: &mut Moving::default(),
    };
    let mut turn = |on: bool| -> (f32, f32) {
        network.set_switch(&mut state, knob, on);
        let (mut risen, mut fallen) = (0.0, 0.0);
        let mut ms = 0.0;
        while ms < MAX_FADE_MS {
            let before: Vec<f32> = watched.iter().map(|c| state.values[*c]).collect();
            let is_moving = network.advance(&mut state, STEP_MS);
            ms += STEP_MS;
            for (control, old) in watched.iter().zip(before) {
                let new = state.values[*control];
                if new > old {
                    risen = ms;
                } else if new < old {
                    fallen = ms;
                }
            }
            if !is_moving {
                break;
            }
        }
        network.settle(&mut state);
        (risen, fallen)
    };
    let fades = TremulantFades {
        on: turn(true),
        off: turn(false),
    };
    (fades != TremulantFades::default()).then_some(fades)
}

/// How long a pipe waits after its key, and the ID of the switch that has to
/// be on for it to wait at all.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PipeDelay<'a> {
    on_ms: f32,
    off_ms: f32,
    switch: Option<&'a str>,
}

/// Finds the delays between the keys and the pipes. A definition builds one
/// from a control that rises while a switch is on and falls while it is off,
/// and that turns another switch on at the top and off at the bottom. Keys
/// are not played through the switches, so these delays are found here and
/// left to the pipes.
struct DelaySearch<'a> {
    links_to: HashMap<&'a str, Vec<&'a Fields>>,
    stages_of: HashMap<&'a str, Vec<&'a Fields>>,
    control_links_to: HashMap<&'a str, Vec<&'a Fields>>,
    defaults: HashMap<&'a str, f32>,
    keys: HashSet<&'a str>,
    /// By the switch that a control turns
    of_switch: HashMap<&'a str, Option<PipeDelay<'a>>>,
    of_pallet: HashMap<&'a str, Option<PipeDelay<'a>>>,
}

impl<'a> DelaySearch<'a> {
    fn new(source: &Source<'a>) -> Self {
        let controls = source.list("ContinuousControl").iter();
        let defaults = controls.filter_map(|c| {
            Some((field(c, "ControlID")?, field_num::<f32>(c, "DefaultValue").unwrap_or(0.0)))
        });
        let keys = source.list("DivisionInput").iter();
        Self {
            links_to: source.group("SwitchLinkage", "DestSwitchID"),
            stages_of: source.group("ContinuousControlStageSwitch", "ControlledSwitchID"),
            control_links_to: source.group("ContinuousControlLinkage", "DestControlID"),
            defaults: defaults.collect(),
            keys: keys.filter_map(|k| field(k, "SwitchID")).collect(),
            of_switch: HashMap::new(),
            of_pallet: HashMap::new(),
        }
    }

    /// The switches that can turn this one on, or have to be on for that.
    fn before(&self, switch: &str) -> impl Iterator<Item = &'a str> + '_ {
        let links = self.links_to.get(switch).into_iter().flatten();
        links.flat_map(|link| {
            let source = field(link, "SourceSwitchID");
            source.into_iter().chain(field(link, "ConditionSwitchID"))
        })
    }

    /// The delay of the pipe that a switch opens: the nearest one before it.
    fn find(&mut self, pallet: &'a str) -> Option<PipeDelay<'a>> {
        if let Some(found) = self.of_pallet.get(pallet) {
            return *found;
        }
        let mut found = None;
        let mut seen: HashSet<&str> = HashSet::from([pallet]);
        let mut next = vec![pallet];
        for _ in 0..MAX_DELAY_DISTANCE {
            let mut further = Vec::new();
            for switch in next {
                found = found.or_else(|| self.delay_at(switch));
                further.extend(self.before(switch).filter(|s| seen.insert(s)));
            }
            if found.is_some() || further.is_empty() || seen.len() > 256 {
                break;
            }
            next = further;
        }
        self.of_pallet.insert(pallet, found);
        found
    }

    /// The value that a control has while nothing happens.
    fn value_at_rest(&self, control: &str, depth: usize) -> f32 {
        let links = self.control_links_to.get(control).into_iter().flatten();
        // One that follows another with inertia has arrived there
        let mut followed = links.filter(|link| {
            field(link, "LinkTypeCode") == Some("3") && field(link, "ConditionSwitchID").is_none()
        });
        match followed.next().and_then(|link| field(link, "SourceControlID")) {
            Some(source) if depth < 4 => self.value_at_rest(source, depth + 1),
            _ => self.defaults.get(control).copied().unwrap_or(0.0),
        }
    }

    /// The delay with which a switch follows a key, if it does.
    fn delay_at(&mut self, switch: &'a str) -> Option<PipeDelay<'a>> {
        if let Some(found) = self.of_switch.get(switch) {
            return *found;
        }
        let found = self.read_delay(switch);
        self.of_switch.insert(switch, found);
        found
    }

    fn read_delay(&self, switch: &'a str) -> Option<PipeDelay<'a>> {
        let stages = self.stages_of.get(switch)?;
        let stage = |flag: &str| {
            let mut stages = stages.iter().filter(|s| is_yes(s, flag));
            let stage = stages.next()?;
            let value = field_num::<f32>(stage, "ContinuousControlValue")?;
            Some((field(stage, "ContinuousControlID")?, value))
        };
        let (control, top) = stage("EngageWhenValueIncreasing")?;
        let (falling_control, bottom) = stage("DisengageWhenValueDecreasing")?;
        if control != falling_control || top <= bottom {
            return None;
        }
        // The links that move the control, by the state of the switch that sets it off
        let mut trigger = None;
        let (mut on_ms, mut off_ms) = (None, None);
        for link in self.control_links_to.get(control)? {
            if field(link, "LinkTypeCode") != Some("2") {
                continue;
            }
            let condition = field(link, "ConditionSwitchID")?;
            if *trigger.get_or_insert(condition) != condition {
                return None;
            }
            let source = field(link, "SourceControlID")?;
            let push = self.value_at_rest(source, 0) - CONTROL_MAX / 2.0;
            let ms_per_step = field_num::<f32>(link, SPEED_FIELD).unwrap_or(0.0).max(0.0);
            let ms = (top - bottom) * ms_per_step / push.abs();
            let is_on = field(link, "ConditionSwitchLinkIfEngaged") != Some("N");
            match (is_on, push > 0.0) {
                (true, true) => on_ms = Some(ms),
                (false, false) => off_ms = Some(ms),
                _ => return None,
            }
        }
        let (on_ms, off_ms) = (on_ms?, off_ms?);
        if !on_ms.is_finite() || !off_ms.is_finite() {
            return None;
        }

        // It has to follow a key, and may need a switch to be on for that
        let trigger = trigger?;
        let links = self.links_to.get(trigger)?;
        let mut conditions = links.iter().map(|link| {
            let is_on = field(link, "ConditionSwitchLinkIfEngaged") != Some("N");
            field(link, "ConditionSwitchID").filter(|_| is_on)
        });
        let condition = conditions.next()?;
        if conditions.any(|other| other != condition) {
            return None;
        }
        let mut seen: HashSet<&str> = HashSet::from([trigger]);
        let mut next = vec![trigger];
        let mut follows_key = false;
        for _ in 0..4 {
            let mut further = Vec::new();
            for switch in next {
                follows_key |= self.keys.contains(switch);
                further.extend(self.before(switch).filter(|s| seen.insert(s)));
            }
            next = further;
        }
        follows_key.then_some(PipeDelay {
            on_ms,
            off_ms,
            switch: condition,
        })
    }
}

/// The switches that turn others on after a delay, each with the other one: it lets a
/// control move to where that one is turned on.
fn find_delayed(
    control_links: &[ControlLink],
    stages: &[Stage],
    values: &[f32],
) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for link in control_links {
        let (Some((source, true)), Some(target)) = (link.condition, link.value(values)) else {
            continue;
        };
        let is_rising = target > CONTROL_MAX / 2.0;
        let turned_on = stages.iter().filter(|stage| {
            let turns_on = if is_rising {
                stage.engage_rising
            } else {
                stage.engage_falling
            };
            stage.control == link.dest && turns_on
        });
        found.extend(turned_on.map(|stage| (source, stage.switch)));
    }
    found
}

/// The switch that the player turns for each of the `outputs`: the nearest one
/// that turns it on, and rather one with its name.
fn find_knobs(
    organ: &Organ,
    links: &[Link],
    delayed: &[(usize, usize)],
    is_knob: &dyn Fn(usize) -> bool,
    outputs: &[(usize, String)],
) -> Vec<Option<usize>> {
    let mut sources: HashMap<usize, Vec<usize>> = HashMap::new();
    for link in links {
        if link.on_activation == LinkAction::Engage && link.source_on {
            sources.entry(link.dest).or_default().push(link.source);
        }
    }
    for &(source, dest) in delayed {
        sources.entry(dest).or_default().push(source);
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
        pipes: outputs.pipes.clone(),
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
    for key in source.list("DivisionInput") {
        let switch = field(key, "SwitchID").and_then(|id| refs.switches.get(id));
        let note = field_num::<u8>(key, "NormalMIDINoteNumber");
        if let (Some(&switch), Some(division), Some(note)) = (switch, field(key, "DivisionID"), note) {
            refs.keys.push((division.to_string(), note, switch));
        }
    }
    let key_switches: HashSet<usize> = refs.keys.iter().map(|(_, _, switch)| *switch).collect();
    let network = SwitchNetwork::new(
        links.clone(),
        combinations,
        controls,
        stages.clone(),
        control_links.clone(),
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
            is_driven: network.is_driven(index) || key_switches.contains(&index),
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
    let mut engaged: BTreeSet<usize> = organ.switches.iter().enumerate()
        .filter(|(_, s)| s.default_engaged)
        .map(|(i, _)| i)
        .collect();
    let mut values = network.start(&mut engaged);
    let delayed = find_delayed(&control_links, &stages, &values);
    let knobs = find_knobs(organ, &links, &delayed, &is_knob, &named);

    // The knobs have to work: something that isn't modelled may be in their way
    let mut state = NetworkState {
        engaged: &mut engaged,
        values: &mut values,
        moving: &mut Moving::default(),
    };
    let mut working = 0;
    for ((switch, _), knob) in named.iter().zip(&knobs) {
        let Some(knob) = *knob else {
            continue;
        };
        let was_on = state.engaged.contains(&knob);
        network.set_switch(&mut state, knob, true);
        network.settle(&mut state);
        working += state.engaged.contains(switch) as usize;
        network.set_switch(&mut state, knob, was_on);
        network.settle(&mut state);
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
    organ.blower = organ.find_blower();

    // --- Pedals and sliders ---
    for (id, index) in &outputs.enclosures {
        if let Some(control) = control_index.get(id) {
            organ.enclosures[*index].control = Some(*control);
            refs.enclosures.insert(id.to_string(), *index);
        }
    }
    let page_names = source.list("DisplayPage").iter();
    let page_names: HashMap<&str, &str> = page_names
        .filter_map(|p| Some((field(p, "PageID")?, field(p, "Name")?)))
        .collect();
    let to_setting = |row: &Fields| {
        let page = field(row, "ImageSetInstanceID").and_then(|i| pages.get(i));
        let default = field_num::<f32>(row, "DefaultValue").unwrap_or(0.0);
        Setting {
            page: page
                .and_then(|p| page_names.get(p))
                .unwrap_or(&"")
                .trim()
                .to_string(),
            default_position: (default / CONTROL_MAX).clamp(0.0, 1.0),
        }
    };
    for (id, row) in &control_rows {
        if field(row, "ImageSetInstanceID").is_none() || refs.enclosures.contains_key(*id) {
            continue;
        }
        let is_fixed = field(row, "Clickable") == Some("N");
        // The player has to find these
        let is_perspective = organ.perspectives.iter().any(|p| p.id == *id);
        refs.enclosures.insert(id.to_string(), organ.enclosures.len());
        organ.enclosures.push(Enclosure {
            id: format!("control {}", id),
            name: field(row, "Name").unwrap_or("").trim().to_string(),
            min_level: 1.0,
            control: control_index.get(id).copied(),
            blown_ranks: BTreeSet::new(),
            is_unlisted: is_fixed || !(is_yes(row, "AccessibleForInput") || is_perspective),
            setting: (is_yes(row, "RememberStateFromLastLoad") || is_perspective)
                .then(|| to_setting(row)),
            is_fixed,
            is_added: false,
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
    let mut tremulant_knobs: Vec<usize> = organ.tremulants.values().filter_map(|t| t.knob).collect();
    tremulant_knobs.sort_unstable();
    let full = network.evaluate_levels(&defaults, &tremulant_knobs, &all_up(None));
    let rest = network.evaluate_controls(&defaults, &[]);
    // The controls that retune pipes or change their tone, in the order of their IDs
    let list_controls = |of_pipes: &[(&str, u8, &str, f32)]| -> Vec<usize> {
        let ids = of_pipes.iter().map(|(_, _, id, _)| *id);
        let indices: BTreeSet<usize> = ids.filter_map(|id| control_index.get(id).copied()).collect();
        indices.into_iter().collect()
    };
    let pitch_controls = list_controls(&outputs.pipes.pitches);
    let tone_controls = list_controls(&outputs.pipes.tones);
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
        let without = network.evaluate_levels(&defaults, &tremulant_knobs, &all_up(Some(*control)));
        let changed = level_controls.iter().filter(|(_, c)| without[*c] != full[*c]);
        let changed: Vec<usize> = changed.map(|(_, c)| *c).collect();
        let mut others = pitch_controls.iter().chain(&tone_controls);
        if !changed.is_empty() || others.any(|c| without[*c] != full[*c]) {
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
            blown_ranks: BTreeSet::new(),
            is_unlisted: true,
            setting: None,
            is_fixed: true,
            is_added: false,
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
    // Pipes whose control never moves are left alone
    let moves = |control: &usize| voicing.sliders.iter().any(|slider| {
        let control_of_slider = organ.enclosures[*slider].control;
        let without = network.evaluate_levels(&defaults, &tremulant_knobs, &all_up(control_of_slider));
        without[*control] != full[*control]
    });
    let pitch_controls: Vec<usize> = pitch_controls.into_iter().filter(moves).collect();
    let tone_controls: Vec<usize> = tone_controls.into_iter().filter(moves).collect();
    voicing.pitches = pitch_controls.iter().map(|c| (*c, rest[*c])).collect();
    voicing.tones = tone_controls.iter().map(|c| (*c, rest[*c])).collect();
    let slot = |controls: &[usize], id: &str| {
        let control = control_index.get(id)?;
        controls.iter().position(|c| c == control)
    };
    let mut voicings: HashMap<(&str, u8), PipeVoicing> = HashMap::new();
    for (rank, note, id, per_step) in &outputs.pipes.pitches {
        if let Some(slot) = slot(&pitch_controls, id) {
            voicings.entry((rank, *note)).or_default().pitch = Some((slot, *per_step));
        }
    }
    for (rank, note, id, from_hz) in &outputs.pipes.tones {
        if let Some(slot) = slot(&tone_controls, id) {
            voicings.entry((rank, *note)).or_default().tone = Some((slot, *from_hz));
        }
    }

    // --- Pipes that take their time to speak ---
    let mut delays = DelaySearch::new(&source);
    let mut delay_switches: HashMap<Option<usize>, usize> = HashMap::new();
    let mut delayed = Vec::new();
    for (rank, note, pallet) in &outputs.pipes.pallets {
        let Some(delay) = delays.find(pallet) else {
            continue;
        };
        // One that is turned on by a switch the console doesn't have is left out
        let switch = delay.switch.map(|id| refs.switches.get(id).copied());
        if let Some(switch) = switch.map_or(Some(None), |s| s.map(Some)) {
            *delay_switches.entry(switch).or_default() += 1;
            delayed.push((*rank, *note, switch, delay));
        }
    }
    // There is one switch for all of them
    let delay_switch = delay_switches.into_iter().max_by_key(|(switch, count)| (*count, *switch));
    if let Some((delay_switch, _)) = delay_switch {
        voicing.has_delays = true;
        voicing.delay_switch = delay_switch;
        for (rank, note, switch, delay) in delayed {
            if switch == delay_switch {
                let of_pipe = voicings.entry((rank, note)).or_default();
                of_pipe.speech_delay_ms = delay.on_ms;
                of_pipe.release_delay_ms = delay.off_ms;
            }
        }
    }
    log::debug!(
        "Pipes: {} controls for pitch, {} for tone, {} pipes set",
        voicing.pitches.len(),
        voicing.tones.len(),
        voicings.len()
    );
    for ((rank, note), of_pipe) in voicings {
        let rank = organ.ranks.get_mut(rank);
        if let Some(pipe) = rank.and_then(|r| r.pipes.get_mut(&note)) {
            pipe.voicing = PipeVoicing {
                detune: pipe.voicing.detune,
                tempered_note: pipe.voicing.tempered_note,
                ..of_pipe
            };
        }
    }
    // --- Ranks that were recorded with a tremulant, and how they come and go ---
    let watched: BTreeSet<usize> = outputs
        .levels
        .iter()
        .filter_map(|(id, _)| control_index.get(id).copied())
        .collect();
    let watched: Vec<usize> = watched.into_iter().collect();
    for tremulant in organ.tremulants.values_mut() {
        if let Some(knob) = tremulant.knob {
            tremulant.fades = measure_fades(&network, &defaults, knob, &watched);
        }
    }
    voicing.tremulant_knobs = tremulant_knobs;
    organ.voicing = voicing;

    // --- The wind ---
    let index_of_control = |id: &str| control_index.get(id).copied();
    let wind = read_wind(&source, &network, &defaults, &refs.switches, &index_of_control);
    if let Some((model, compartments)) = wind {
        let winds = outputs.pipes.winds.iter();
        let winds: Vec<(&str, u8, PipeWind)> = winds
            .filter_map(|(rank, note, id, wind)| {
                let compartment = *compartments.get(id)?;
                Some((*rank, *note, PipeWind { compartment, ..*wind }))
            })
            .collect();
        organ.wind = place_pipes(organ, model, winds);
    }
    if let Some(model) = &organ.wind {
        for pedal in organ.enclosures.iter_mut().filter(|e| !e.is_fixed) {
            let Some(control) = pedal.control else {
                continue;
            };
            let blown = list_blown(model, &network.list_followers(control));
            let is_blown = |pipe: &crate::organ::Pipe| {
                let wind = pipe.voicing.wind;
                wind.is_some_and(|wind| blown.contains(&wind.compartment))
            };
            let ranks = organ.ranks.iter();
            let ranks = ranks.filter(|(_, rank)| rank.pipes.values().any(is_blown));
            pedal.blown_ranks = ranks.map(|(id, _)| id.clone()).collect();
        }
    }

    // --- Pedals that do nothing, e.g. for a stop that a demo has no pipes for ---
    for &index in refs.enclosures.values() {
        if organ.enclosures[index].setting.is_none() && !has_effect(organ, &network, index) {
            organ.enclosures[index].is_unlisted = true;
        }
    }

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
            instance("31", "2"),
        ];
        let instances: Vec<&[(&str, &str)]> = instances.iter().map(Vec::as_slice).collect();
        let extras: HashMap<String, Vec<Fields>> = [
            ("Switch", rows(&switches)),
            ("SwitchLinkage", rows(&links)),
            ("ImageSetInstance", rows(&instances)),
            (
                "DisplayPage",
                rows(&[&[("PageID", "2"), ("Name", "Settings")]]),
            ),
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
                        ("RememberStateFromLastLoad", "Y"),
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
            pipes: PipeOutputs::default(),
        };
        let refs = build_switch_network(&mut organ, &extras, &outputs, &HashSet::new());
        assert_eq!(refs.unwrap().enclosures["20"], 0);
        organ
    }

    #[test]
    fn a_switch_is_found_behind_its_delay() {
        // The control 2 rises while the switch 0 is on and falls while it is off
        let link = |source, on| ControlLink {
            condition: Some((0, on)),
            motion: Motion::Speed { ms_per_step: 20.0 },
            ..ControlLink::new(source, 2)
        };
        let stage = |value, switch, engage_rising, engage_falling| Stage {
            control: 2,
            value,
            switch,
            engage_rising,
            engage_falling,
            disengage_rising: false,
            disengage_falling: false,
        };
        let stages = [stage(127.0, 5, true, false), stage(0.0, 6, false, true)];
        let links = [link(0, true), link(1, false)];
        assert_eq!(find_delayed(&links, &stages, &[127.0, 0.0, 0.0]), [(0, 5)]);
        // The other way round
        assert_eq!(
            find_delayed(&links, &stages, &[0.0, 127.0, 127.0]),
            [(0, 6)]
        );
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
        assert!(!pedal.is_unlisted && pedal.setting.is_none() && !pedal.is_fixed);
    }

    #[test]
    fn sliders_set_the_levels_of_ranks() {
        let organ = console();
        // The slider of the page and the level, which is kept as an enclosure
        let names: Vec<&str> = organ.enclosures.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Crescendo", "Noise", "Level of the noise"]);
        assert!(organ.enclosures[1].is_unlisted && organ.enclosures[2].is_fixed);
        // The file says that this one stays as it was left
        let setting = organ.enclosures[1].setting.as_ref().unwrap();
        assert_eq!(
            (setting.page.as_str(), setting.default_position),
            ("Settings", 64.0 / 127.0)
        );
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

    /// A stop (1) whose pipe is opened by the switch 6. That one follows the
    /// key (3) at once, or with a delay while the switch 2 is on: then the
    /// switch 5 lets the control 30 rise until it turns the switch 6 on. The
    /// slider 20 retunes the pipe through the control 23.
    fn console_with_voiced_pipes() -> Organ {
        let extras: HashMap<String, Vec<Fields>> = [
            (
                "Switch",
                rows(&[
                    &[("SwitchID", "1"), ("Name", "Flute 8"), ("Disp_ImageSetInstanceID", "1")],
                    &[
                        ("SwitchID", "2"),
                        ("Name", "Pipe delays"),
                        ("Disp_ImageSetInstanceID", "2"),
                        ("DefaultToEngaged", "Y"),
                    ],
                    &[("SwitchID", "3"), ("Name", "Key")],
                    &[("SwitchID", "4"), ("Name", "Routed")],
                    &[("SwitchID", "5"), ("Name", "Trigger")],
                    &[("SwitchID", "6"), ("Name", "Pallet")],
                ]),
            ),
            (
                "DivisionInput",
                rows(&[&[("SwitchID", "3"), ("DivisionID", "1"), ("NormalMIDINoteNumber", "60")]]),
            ),
            (
                "SwitchLinkage",
                rows(&[
                    &[("SourceSwitchID", "3"), ("DestSwitchID", "4"), ("ConditionSwitchID", "1")],
                    &[("SourceSwitchID", "4"), ("DestSwitchID", "5"), ("ConditionSwitchID", "2")],
                    &[
                        ("SourceSwitchID", "4"),
                        ("DestSwitchID", "6"),
                        ("ConditionSwitchID", "2"),
                        ("ConditionSwitchLinkIfEngaged", "N"),
                    ],
                ]),
            ),
            (
                "ContinuousControl",
                rows(&[
                    &[("ControlID", "20"), ("Name", "Detuning"), ("ImageSetInstanceID", "30")],
                    &[("ControlID", "21"), ("Name", "Up")],
                    &[("ControlID", "22"), ("Name", "Down"), ("DefaultValue", "127")],
                    &[("ControlID", "23"), ("Name", "Sharp")],
                    &[("ControlID", "24"), ("Name", "On"), ("DefaultValue", "127")],
                    &[("ControlID", "25"), ("Name", "Off")],
                    &[("ControlID", "30"), ("Name", "Delay")],
                    &[
                        ("ControlID", "31"),
                        ("Name", "Clarinet"),
                        ("ImageSetInstanceID", "31"),
                        ("AccessibleForInput", "Y"),
                        ("DefaultValue", "127"),
                    ],
                    &[
                        ("ControlID", "32"),
                        ("Name", "Valve"),
                        ("DefaultValue", "127"),
                    ],
                    &[
                        ("ControlID", "33"),
                        ("Name", "Without pipes"),
                        ("ImageSetInstanceID", "33"),
                        ("AccessibleForInput", "Y"),
                    ],
                ]),
            ),
            (
                "ContinuousControlLinkage",
                rows(&[
                    &[
                        ("SourceControlID", "20"),
                        ("DestControlID", "23"),
                        ("LinkTypeCode", "1"),
                        ("SourceControlValueIncrement", "63"),
                    ],
                    // These two have long arrived where they go with inertia
                    &[("SourceControlID", "24"), ("DestControlID", "21"), ("LinkTypeCode", "3")],
                    &[("SourceControlID", "25"), ("DestControlID", "22"), ("LinkTypeCode", "3")],
                    &[
                        ("SourceControlID", "21"),
                        ("DestControlID", "30"),
                        ("LinkTypeCode", "2"),
                        (SPEED_FIELD, "10"),
                        ("ConditionSwitchID", "5"),
                    ],
                    &[
                        ("SourceControlID", "22"),
                        ("DestControlID", "30"),
                        ("LinkTypeCode", "2"),
                        (SPEED_FIELD, "2"),
                        ("ConditionSwitchID", "5"),
                        ("ConditionSwitchLinkIfEngaged", "N"),
                    ],
                    &[
                        ("SourceControlID", "31"),
                        ("DestControlID", "32"),
                        ("LinkTypeCode", "1"),
                    ],
                ]),
            ),
            (
                "WindCompartment",
                rows(&[
                    &[("WindCompartmentID", "1"), ("InfiniteVolume", "Y")],
                    &[
                        ("WindCompartmentID", "2"),
                        ("InfiniteVolume", "Y"),
                        ("DefaultAirPressureInches", "4"),
                    ],
                    &[("WindCompartmentID", "3"), ("StandardVolumeMetresCubed", "0.5")],
                    &[("WindCompartmentID", "4"), ("StandardVolumeMetresCubed", "0.1")],
                ]),
            ),
            (
                "WindCompartmentLinkage",
                rows(&[
                    &[
                        ("FirstWindCompartmentID", "2"),
                        ("SecondWindCompartmentID", "3"),
                        ("ValveControlTypeCode", "2"),
                        ("ValveControllingSwitchID", "2"),
                        ("MassFlowRateKilogramsPerSecAtReferencePressureDiff", "0.3"),
                        ("ReferencePressureDifferenceInches", "1"),
                    ],
                    &[
                        // The chest doesn't have to be the second one
                        ("FirstWindCompartmentID", "4"),
                        ("SecondWindCompartmentID", "3"),
                        ("ValveControlTypeCode", "3"),
                        ("ValveControllingContinuousControlID", "32"),
                        ("MassFlowRateKilogramsPerSecAtReferencePressureDiff", "0.2"),
                        ("ReferencePressureDifferenceInches", "1"),
                    ],
                ]),
            ),
            (
                "ContinuousControlStageSwitch",
                rows(&[
                    &[
                        ("ContinuousControlID", "30"),
                        ("ContinuousControlValue", "127"),
                        ("ControlledSwitchID", "6"),
                        ("EngageWhenValueIncreasing", "Y"),
                    ],
                    &[
                        ("ContinuousControlID", "30"),
                        ("ContinuousControlValue", "0"),
                        ("ControlledSwitchID", "6"),
                        ("DisengageWhenValueDecreasing", "Y"),
                    ],
                ]),
            ),
        ]
        .map(|(name, rows)| (name.to_string(), rows))
        .into();
        let mut rank = crate::organ::Rank::default();
        for note in [60, 61] {
            rank.pipes.insert(note, crate::organ::Pipe::default());
        }
        let mut clarinet = crate::organ::Rank::default();
        clarinet.pipes.insert(60, crate::organ::Pipe::default());
        let wind = PipeWind {
            flow: 0.001,
            reference: 4.0 * PASCAL_PER_INCH,
            ..Default::default()
        };
        let mut organ = Organ {
            stops: vec![Stop {
                name: "Flute 8".to_string(),
                ..Default::default()
            }],
            ranks: [("r1".to_string(), rank), ("r2".to_string(), clarinet)].into(),
            ..Default::default()
        };
        let outputs = Outputs {
            stops: vec![(0, "1")],
            couplers: Vec::new(),
            tremulants: Vec::new(),
            enclosures: Vec::new(),
            levels: Vec::new(),
            pipes: PipeOutputs {
                pitches: vec![("r1", 60, "23", 0.001)],
                tones: Vec::new(),
                pallets: vec![("r1", 60, "6"), ("r1", 61, "4")],
                winds: vec![("r1", 60, "3", wind), ("r2", 60, "4", wind)],
            },
        };
        build_switch_network(&mut organ, &extras, &outputs, &HashSet::new()).unwrap();
        organ
    }

    #[test]
    fn a_slider_retunes_pipes() {
        let organ = console_with_voiced_pipes();
        let voicing = &organ.voicing;
        assert_eq!(organ.enclosures[0].name, "Detuning");
        assert_eq!(voicing.sliders, [0]);
        // The control that retunes is at 63 while the slider is down
        let sharp = organ.switch_network.as_ref().unwrap();
        let sharp = sharp.controls.iter().position(|c| c.name == "Sharp").unwrap();
        assert_eq!(voicing.pitches, [(sharp, 63.0)]);
        assert_eq!(organ.ranks["r1"].pipes[&60].voicing.pitch, Some((0, 0.001)));
        assert_eq!(organ.ranks["r1"].pipes[&61].voicing.pitch, None);

        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        assert_eq!(console.pitch_offsets, [0.0]);
        console.enclosure_positions[0] = 0.5;
        console.move_control(&organ, 0);
        console.follow_controls(&organ);
        assert_eq!(console.pitch_offsets, [64.0]);
    }

    #[test]
    fn pipes_stand_on_the_wind_of_their_chest() {
        // For this test the switch for the delays is the one of the blower
        let organ = console_with_voiced_pipes();
        let model = organ.wind.as_ref().unwrap();
        assert_eq!(model.compartments.len(), 4);
        let valve = Valve::Switch {
            switch: 1,
            open_if_on: true,
        };
        assert_eq!((&model.links[0].valve, model.links[0].initial_opening), (&valve, 1.0));
        // The chest has the pressure of the blower while nothing sounds
        let wind = organ.ranks["r1"].pipes[&60].voicing.wind.unwrap();
        assert_eq!(wind.compartment, 2);
        assert!((wind.rest / PASCAL_PER_INCH - 4.0).abs() < 0.001, "{}", wind.rest);
        assert_eq!(organ.ranks["r1"].pipes[&61].voicing.wind, None);

        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        assert_eq!(console.wind_valves(&organ), [(0, 1.0), (1, 1.0)]);
        console.set_switch(&organ, 1, false);
        assert_eq!(console.wind_valves(&organ), [(0, 0.0), (1, 1.0)]);
    }

    #[test]
    fn a_pedal_can_open_the_valve_of_a_chest() {
        let organ = console_with_voiced_pipes();
        let find = |name: &str| {
            organ
                .enclosures
                .iter()
                .position(|e| e.name == name)
                .unwrap()
        };
        let clarinet = find("Clarinet");
        // The flute stands before the valve
        assert_eq!(
            organ.enclosures[clarinet].blown_ranks,
            ["r2".to_string()].into()
        );
        assert!(!organ.enclosures[clarinet].is_unlisted);
        assert!(organ.enclosures[find("Without pipes")].is_unlisted);

        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        console.enclosure_positions[clarinet] = 0.0;
        console.move_control(&organ, clarinet);
        console.follow_controls(&organ);
        assert_eq!(console.wind_valves(&organ), [(0, 1.0), (1, 0.0)]);
    }

    #[test]
    fn a_pedal_can_move_a_box_through_other_controls() {
        let control = |name: &str| Control {
            name: name.to_string(),
            ..Default::default()
        };
        let network = SwitchNetwork::new(
            Vec::new(),
            Vec::new(),
            ["Pedal", "Shutters", "Alone"].map(control).into(),
            Vec::new(),
            vec![ControlLink::new(0, 1)],
            &HashSet::new(),
        );
        let moved_by = |control| Enclosure {
            control: Some(control),
            ..Default::default()
        };
        let rank = crate::organ::Rank {
            enclosures: [1].into(),
            ..Default::default()
        };
        let organ = Organ {
            enclosures: [0, 1, 2].map(moved_by).into(),
            ranks: [("r1".to_string(), rank)].into(),
            ..Default::default()
        };
        let effects = [0, 1, 2].map(|pedal| has_effect(&organ, &network, pedal));
        assert_eq!(effects, [true, true, false]);
    }

    #[test]
    fn pipes_take_their_time_after_a_key() {
        let organ = console_with_voiced_pipes();
        // From one end to the other at 63.5 steps for each 10 or 2 milliseconds
        let delayed = organ.ranks["r1"].pipes[&60].voicing;
        assert_eq!((delayed.speech_delay_ms, delayed.release_delay_ms), (20.0, 4.0));
        let at_once = organ.ranks["r1"].pipes[&61].voicing;
        assert_eq!((at_once.speech_delay_ms, at_once.release_delay_ms), (0.0, 0.0));
        assert!(organ.voicing.has_delays);
        assert_eq!(organ.voicing.delay_switch, Some(1));

        // The player can turn the delays off
        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        assert!(console.delays_pipes(&organ));
        console.set_switch(&organ, 1, false);
        assert!(!console.delays_pipes(&organ));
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
        console.turn_switches(&organ, &wanted, &BTreeSet::new());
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

        // What is saved comes back, but a crescendo starts closed
        assert!(turn(&mut console, 6, true));
        turn(&mut console, 0, false);
        let mut settings = ConsoleSettings::default();
        console.store(&organ, &mut settings);
        let saved = settings.switches.as_ref().unwrap();
        assert!(saved.contains_key("1") && !saved.contains_key("3") && !saved.contains_key("9"));
        let mut restored = ConsoleState::new(&organ, &settings);
        assert!(!restored.engaged_stops.contains(&0));
        assert_eq!(restored.engaged_switches, [6].into());
        restored.enclosure_positions[0] = 1.0;
        restored.move_control(&organ, 0);
        restored.follow_switches(&organ);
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
            // The tuning of the recording, unless `RUSTY_PIPES_TEST_TEMPERED`
            // names a temperament
            let mut organ = crate::organ_hauptwerk::load_hauptwerk(
                std::path::Path::new(path),
                false,
                false,
                std::env::var("RUSTY_PIPES_TEST_TEMPERED").is_err(),
                48000,
                &None,
                &PerspectiveSelection::All,
            )
            .unwrap();
            if let Ok(temperament) = std::env::var("RUSTY_PIPES_TEST_TEMPERED") {
                organ.apply_temperament(&temperament);
            }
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
                println!("  tremulant {} knob {:?} fades {:?}", tremulant.name, name(tremulant.knob), tremulant.fades);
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

            let pipes = organ.ranks.values().flat_map(|r| r.pipes.values());
            let pipes: Vec<&crate::organ::Pipe> = pipes.collect();
            let delays = pipes.iter().map(|p| p.voicing.speech_delay_ms).filter(|ms| *ms > 0.0);
            let releases = pipes.iter().map(|p| p.voicing.release_delay_ms).filter(|ms| *ms > 0.0);
            println!(
                "  pipes {}: pitch {} by {} controls, tone {} by {} controls, delays {} up to {:.0} ms, at release up to {:.0} ms, switch {:?}",
                pipes.len(),
                pipes.iter().filter(|p| p.voicing.pitch.is_some()).count(),
                voicing.pitches.len(),
                pipes.iter().filter(|p| p.voicing.tone.is_some()).count(),
                voicing.tones.len(),
                delays.clone().count(),
                delays.fold(0.0, f32::max),
                releases.fold(0.0, f32::max),
                voicing.delay_switch.map(|s| organ.switches[s].name.as_str())
            );

            if let Some(model) = &organ.wind {
                use crate::wind::{PASCAL_PER_INCH, PipeWind, Valve, WindState};
                let mut wind = WindState::new(std::sync::Arc::clone(model));
                let inches = |wind: &WindState| -> Vec<String> {
                    let pressures = wind.pressures().iter();
                    pressures.map(|p| format!("{:.2}", p / PASCAL_PER_INCH)).collect()
                };
                println!("  wind at rest {:?}", inches(&wind));
                for link in &model.links {
                    let valve = match &link.valve {
                        Valve::Bellows { compartment, openings } => {
                            format!("bellows {} {:.2?}", compartment, &openings[..openings.len().min(40)])
                        }
                        other => format!("{:?}", other),
                    };
                    println!("    {} -> {} flow {} open {} {}", link.from, link.to, link.flow, link.initial_opening, valve);
                }
                // What ten and a hundred pipes of each compartment take
                let winds: Vec<PipeWind> = pipes.iter().filter_map(|p| p.voicing.wind).collect();
                for count in [10, 100] {
                    let mut demand = vec![0.0; model.compartments.len()];
                    let mut taken = vec![0; model.compartments.len()];
                    for pipe in &winds {
                        if taken[pipe.compartment] < count {
                            taken[pipe.compartment] += 1;
                            demand[pipe.compartment] += pipe.demand();
                        }
                    }
                    wind.advance(10.0, &demand);
                    let sound = winds.first().map(|p| p.sound_at(wind.pressures()[p.compartment]));
                    println!("  wind with {} pipes each {:?}, the first pipe {:?}", count, inches(&wind), sound);
                }
                println!("  pipes with wind {}", winds.len());
                let wavering: Vec<&PipeWind> = winds.iter().filter(|w| w.flutter.is_some()).collect();
                let keyed = winds.iter().filter(|w| w.initial_flow < 1.0 && w.initial_flow > 0.0);
                println!("  wind wavers for {} pipes, follows the key for {}", wavering.len(), keyed.count());
                if let Some(pipe) = wavering.first() {
                    // How far the first of them gets within a minute
                    let flutter = pipe.flutter.unwrap();
                    let mut state = crate::wind::FlutterState::new(3);
                    let values: Vec<f32> = (0..12_000).map(|_| state.advance(&flutter, 0.005)).collect();
                    let size = (values.iter().map(|v| v * v).sum::<f32>() / values.len() as f32).sqrt();
                    let most = values.iter().fold(0.0f32, |most, v| most.max(v.abs()));
                    let sound = pipe.sound_with(pipe.rest, 1.0 - most);
                    println!("    {:?}: usually {:.4}, at most {:.4} of its wind, then it sounds {:?}", flutter, size, most, sound);
                    println!("    key: {} {} ms {} ms", pipe.initial_flow, pipe.slow_key_ms, pipe.fast_key_ms);
                }
                for tremulant in organ.tremulants.values() {
                    println!("  tremulant {} wavers {:?} {:?}", tremulant.name, tremulant.rate_flutter, tremulant.depth_flutter);
                }
            } else {
                println!("  no wind");
            }

            let errors = pipes.iter().map(|p| 1200.0 * (1.0 + p.voicing.detune).log2());
            let errors: Vec<f32> = errors.filter(|cents| *cents != 0.0).collect();
            let size = errors.iter().map(|e| e.abs()).sum::<f32>() / errors.len().max(1) as f32;
            println!(
                "  out of tune: {} pipes by {:.2} cents on average, {:.2} at most",
                errors.len(),
                size,
                errors.iter().fold(0.0f32, |most, e| most.max(e.abs()))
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
                console.advance(&organ, None);
                console.follow_switches(&organ);
                let is_on = console.engaged_stops.contains(&index);
                console.set_switch(&organ, knob, false);
                console.advance(&organ, None);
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
                    if let Some(key) = step.strip_prefix("key=") {
                        // Manual, note and whether it is pressed
                        let key: Vec<u8> = key.split(',').map(|k| k.parse().unwrap()).collect();
                        if key[2] > 0 {
                            console.key_down(key[0] as usize, key[1], 100);
                        } else {
                            console.key_up(key[0] as usize, key[1]);
                        }
                        let sounding = console.sync(&organ);
                        println!("     notes {}, key switches {}", sounding.len(), organ.key_switches.len());
                    } else if let Some(ms) = step.strip_prefix("wait=") {
                        // Time passes in steps like those of the app
                        let ms: usize = ms.parse().unwrap();
                        for _ in 0..ms / 5 {
                            console.advance(&organ, Some(5.0));
                        }
                        console.follow_controls(&organ);
                        console.follow_switches(&organ);
                    } else if let Some((pedal, position)) = step.split_once('=') {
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
                    // How far the pipes are out of tune, in cents
                    let cents = pipes.iter().filter_map(|p| {
                        let (index, per_step) = p.voicing.pitch?;
                        let steps = console.pitch_offsets.get(index)?;
                        Some(1200.0 * (1.0 + steps * per_step).log2())
                    });
                    let (low, high) = cents.fold((0.0f32, 0.0f32), |(low, high), c| (low.min(c), high.max(c)));
                    println!(
                        "     pitch {:.1} to {:.1} cents, delays {}, moving {}",
                        low,
                        high,
                        console.delays_pipes(&organ),
                        console.is_moving()
                    );
                    if let Ok(filter) = std::env::var("RUSTY_PIPES_TEST_SHOW") {
                        let on = console.engaged_switches.iter();
                        let on = on.map(|&i| organ.switches[i].name.as_str());
                        let on: Vec<&str> = on.filter(|n| n.contains(&filter)).collect();
                        let network = organ.switch_network.as_ref().unwrap();
                        let controls = network.controls.iter().zip(&console.control_values);
                        let between = controls.filter(|(_, v)| v.fract() != 0.0);
                        let between: Vec<String> =
                            between.map(|(c, v)| format!("{} {:.1}", c.name, v)).collect();
                        println!("     {:?} {:?}", on, between);
                    }
                }
            }
        }
    }
}
