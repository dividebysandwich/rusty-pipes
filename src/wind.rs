//! The wind of an organ: the blower, the bellows and the chests that the
//! pipes stand on, as far as a sample set describes them (Hauptwerk).
//!
//! Air flows between compartments through openings, some of which are valves.
//! A bellows keeps its pressure with the weight of its board, which rises and
//! falls with the air in it. Each sounding pipe takes air from its chest, so
//! the pressure there drops while many of them sound, and with it their
//! pitch and their level. Without the blower the organ runs out of wind.

use std::sync::Arc;

/// Pascal per inch of water, the unit that organ builders measure wind in.
pub const PASCAL_PER_INCH: f32 = 249.089;

const ATMOSPHERE: f64 = 101_325.0;
/// Kilograms per cubic metre
const AIR_DENSITY: f64 = 1.204;
const GRAVITY: f64 = 9.806_65;

/// How long a step of the calculation is at most, in seconds.
const MAX_STEP: f64 = 0.0001;

/// Below this difference of pressure (Pa) the flow through an opening is
/// taken to grow evenly with it, so that it doesn't swing around nothing.
const SMALL_DIFFERENCE: f64 = 1.0;

/// How long the wind gets to come to rest before the organ is played.
const SECONDS_TO_REST: f32 = 60.0;

/// The moving board of a bellows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bellows {
    /// Square metres
    pub area: f32,
    /// How far it can rise, in metres
    pub max_extension: f32,
    /// The kilograms that weigh on the air
    pub weight: f32,
    /// The kilograms that have to be moved
    pub inertia: f32,
    /// How much of its speed it loses per second
    pub damping: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Compartment {
    /// The pressure (Pa above that of the air around the organ) of one that
    /// never runs out, like the blower or the open air.
    pub fixed_pressure: Option<f32>,
    /// Cubic metres, without what a bellows adds
    pub volume: f32,
    pub bellows: Option<Bellows>,
}

/// What opens and closes an opening between two compartments.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Valve {
    #[default]
    Open,
    /// A switch of the console (index into `Organ::switches`)
    Switch { switch: usize, open_if_on: bool },
    /// A control of the console's network, fully open at its highest value
    Control { control: usize },
    /// It follows the bellows of a compartment, e.g. to close when that is
    /// full: how far it is open for each of the evenly spaced heights of the
    /// board, from the lowest to the highest.
    Bellows { compartment: usize, openings: Vec<f32> },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindLink {
    pub from: usize,
    pub to: usize,
    /// Kilograms per second at the reference difference of pressure (Pa)
    pub flow: f32,
    pub reference: f32,
    pub valve: Valve,
    /// How far the valve is open before anything is touched
    pub initial_opening: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindModel {
    pub compartments: Vec<Compartment>,
    pub links: Vec<WindLink>,
}

/// What the wind does to a pipe.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PipeWind {
    /// Index into `WindModel::compartments` of its chest
    pub compartment: usize,
    /// Kilograms per second that it takes at its reference pressure (Pa)
    pub flow: f32,
    pub reference: f32,
    /// The pressure (Pa) of its chest while nothing sounds. The pipe was
    /// recorded like that, so this is where it sounds as it is.
    pub rest: f32,
    /// The percentage of its usual wind at which it begins to sound
    pub sounds_from: f32,
    /// Cents that it gets lower by for each percent that is missing
    pub cents_per_percent: f32,
    /// Decibels that its overtones lose for each percent that is missing
    pub tone_db_per_percent: f32,
    /// The frequency (Hz) where these overtones begin
    pub overtones_from: f32,
}

impl PipeWind {
    /// What the pipe takes, as a factor for the square root of the pressure.
    pub fn demand(&self) -> f32 {
        if self.reference > 0.0 {
            self.flow / self.reference.sqrt()
        } else {
            0.0
        }
    }

    /// The percentage of its usual wind that the pipe gets at a pressure.
    fn percent(&self, pressure: f32) -> f32 {
        if self.rest <= 0.0 {
            return 100.0;
        }
        let part = pressure.max(0.0) / self.rest;
        // What is left of a swing after it has come to rest doesn't count
        if (part - 1.0).abs() < 2e-4 {
            return 100.0;
        }
        100.0 * part.sqrt()
    }

    /// Factors for the level and the pitch of the pipe at a pressure of its
    /// chest, and the gain of its overtones.
    pub fn sound_at(&self, pressure: f32) -> (f32, f32, f32) {
        let percent = self.percent(pressure);
        if percent == 100.0 {
            return (1.0, 1.0, 1.0);
        }
        let missing = 100.0 - percent;
        let span = (100.0 - self.sounds_from).max(1.0);
        let level = ((percent - self.sounds_from) / span).clamp(0.0, 1.0 + 1.0 / span);
        // A pipe without wind is silent, whatever its pitch would be
        let cents = (-missing * self.cents_per_percent).clamp(-200.0, 50.0);
        let pitch = 2f32.powf(cents / 1200.0);
        let tone_db = (-missing * self.tone_db_per_percent).clamp(-24.0, 6.0);
        (level, pitch, 10f32.powf(tone_db / 20.0))
    }
}

/// The wind while the organ is played.
pub struct WindState {
    model: Arc<WindModel>,
    /// Kilograms of air in each compartment
    mass: Vec<f64>,
    /// Height (m) and speed (m/s) of the boards of the bellows
    extension: Vec<f64>,
    speed: Vec<f64>,
    /// How far each opening is open, as the console says
    openings: Vec<f32>,
    /// Pa above the air around the organ
    pressures: Vec<f32>,
    /// Kept for the calculation, so that it needs no memory while the organ
    /// is played
    scratch: [Vec<f64>; 3],
}

impl WindState {
    /// The wind as it is after the console has been left alone for a while.
    pub fn new(model: Arc<WindModel>) -> Self {
        let openings = model.links.iter().map(|l| l.initial_opening).collect();
        let mut state = Self::empty(model, openings);
        state.rest();
        state
    }

    /// Without any wind yet.
    fn empty(model: Arc<WindModel>, openings: Vec<f32>) -> Self {
        let count = model.compartments.len();
        let mass = model.compartments.iter().map(|c| AIR_DENSITY * c.volume.max(1e-6) as f64);
        let mut state = Self {
            mass: mass.collect(),
            extension: vec![0.0; count],
            speed: vec![0.0; count],
            openings,
            pressures: vec![0.0; count],
            scratch: [vec![0.0; count], vec![0.0; count], vec![0.0; count]],
            model,
        };
        state.measure();
        state
    }

    /// Lets the wind come to rest with the valves as they are.
    pub fn rest(&mut self) {
        let demand = vec![0.0; self.model.compartments.len()];
        self.advance(SECONDS_TO_REST, &demand);
    }

    pub fn set_opening(&mut self, link: usize, opening: f32) {
        if let Some(slot) = self.openings.get_mut(link) {
            *slot = opening.clamp(0.0, 1.0);
        }
    }

    pub fn pressures(&self) -> &[f32] {
        &self.pressures
    }

    fn volume(&self, index: usize) -> f64 {
        let compartment = &self.model.compartments[index];
        let bellows = compartment.bellows.map_or(0.0, |b| b.area as f64 * self.extension[index]);
        (compartment.volume as f64 + bellows).max(1e-6)
    }

    fn pressure(&self, index: usize) -> f64 {
        match self.model.compartments[index].fixed_pressure {
            Some(pressure) => pressure as f64,
            None => ATMOSPHERE * (self.mass[index] / (AIR_DENSITY * self.volume(index)) - 1.0),
        }
    }

    /// How much a kilogram of air raises the pressure, or nothing if the
    /// compartment never runs out.
    fn stiffness(&self, index: usize) -> f64 {
        match self.model.compartments[index].fixed_pressure {
            Some(_) => 0.0,
            None => ATMOSPHERE / (AIR_DENSITY * self.volume(index)),
        }
    }

    fn measure(&mut self) {
        for index in 0..self.pressures.len() {
            self.pressures[index] = self.pressure(index) as f32;
        }
    }

    fn opening_of(&self, link: usize) -> f64 {
        let opening = match &self.model.links[link].valve {
            Valve::Bellows {
                compartment,
                openings,
            } => {
                let bellows = self.model.compartments[*compartment].bellows;
                let highest = bellows.map_or(0.0, |b| b.max_extension as f64);
                let height = if highest > 0.0 {
                    (self.extension[*compartment] / highest).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                // Between the two heights that are known
                let last = openings.len().saturating_sub(1);
                let place = height * last as f64;
                let below = (place.floor() as usize).min(last);
                let above = (below + 1).min(last);
                let (low, high) = (openings.get(below), openings.get(above));
                let (low, high) = (low.copied().unwrap_or(1.0), high.copied().unwrap_or(1.0));
                low as f64 + (high - low) as f64 * (place - below as f64)
            }
            _ => self.openings[link] as f64,
        };
        opening.clamp(0.0, 1.0)
    }

    /// Lets `seconds` pass. `demand` is what the sounding pipes of each
    /// compartment take together (see `PipeWind::demand`); it goes out into
    /// the open.
    pub fn advance(&mut self, seconds: f32, demand: &[f32]) {
        let model = Arc::clone(&self.model);
        let count = model.compartments.len();
        let steps = (seconds as f64 / MAX_STEP).ceil().max(1.0);
        let dt = seconds as f64 / steps;
        // What flows into each compartment per second, and how much less of
        // it would flow for each Pa that its pressure rises by
        let [mut pressures, mut inflow, mut resistance] = std::mem::take(&mut self.scratch);
        for _ in 0..steps as usize {
            for index in 0..count {
                pressures[index] = self.pressure(index);
                inflow[index] = 0.0;
                resistance[index] = 0.0;
            }
            // The flow through an opening grows with the square root of the
            // difference of pressure
            for (index, link) in model.links.iter().enumerate() {
                let opening = self.opening_of(index);
                if opening <= 0.0 || link.reference <= 0.0 || link.from == link.to {
                    continue;
                }
                let size = link.flow as f64 * opening / (link.reference as f64).sqrt();
                let difference = pressures[link.from] - pressures[link.to];
                let conductance = size / difference.abs().max(SMALL_DIFFERENCE).sqrt();
                inflow[link.from] -= conductance * difference;
                inflow[link.to] += conductance * difference;
                resistance[link.from] += conductance;
                resistance[link.to] += conductance;
            }
            for (index, compartment) in model.compartments.iter().enumerate() {
                if compartment.fixed_pressure.is_some() {
                    continue;
                }
                let taken = demand.get(index).copied().unwrap_or(0.0) as f64;
                if taken > 0.0 {
                    let pressure = pressures[index].max(0.0);
                    let conductance = taken / pressure.max(SMALL_DIFFERENCE).sqrt();
                    inflow[index] -= conductance * pressure;
                    resistance[index] += conductance;
                }
                // Held back, so that a small compartment can't overshoot
                // within one step and swing
                let stiffness = self.stiffness(index);
                let moved = inflow[index] * dt / (1.0 + 2.0 * resistance[index] * dt * stiffness);
                self.mass[index] = (self.mass[index] + moved).max(0.0);

                let Some(bellows) = compartment.bellows else {
                    continue;
                };
                if bellows.area <= 0.0 || bellows.inertia <= 0.0 {
                    continue;
                }
                // The air lifts the board, its weight presses it down
                let force = self.pressure(index) * bellows.area as f64
                    - bellows.weight as f64 * GRAVITY;
                let damping = bellows.damping.max(0.0) as f64;
                let speed = &mut self.speed[index];
                *speed += (force / bellows.inertia as f64 - damping * *speed) * dt;
                let height = self.extension[index] + *speed * dt;
                let highest = bellows.max_extension.max(0.0) as f64;
                if height <= 0.0 || height >= highest {
                    *speed = 0.0;
                }
                self.extension[index] = height.clamp(0.0, highest);
            }
        }
        self.scratch = [pressures, inflow, resistance];
        self.measure();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INCH: f32 = PASCAL_PER_INCH;

    fn fixed(inches: f32) -> Compartment {
        Compartment {
            fixed_pressure: Some(inches * INCH),
            ..Default::default()
        }
    }

    fn chest(volume: f32) -> Compartment {
        Compartment {
            volume,
            ..Default::default()
        }
    }

    fn link(from: usize, to: usize, flow: f32) -> WindLink {
        WindLink {
            from,
            to,
            flow,
            reference: INCH,
            valve: Valve::Open,
            initial_opening: 1.0,
        }
    }

    /// A blower of 4 inches (0), a chest (1) and the open air (2).
    fn blower_and_chest() -> WindState {
        let model = WindModel {
            compartments: vec![fixed(4.0), chest(1.0), fixed(0.0)],
            links: vec![link(0, 1, 0.3)],
        };
        WindState::new(Arc::new(model))
    }

    fn inches(state: &WindState, index: usize) -> f32 {
        state.pressures()[index] / INCH
    }

    #[test]
    fn a_chest_has_the_pressure_of_its_blower() {
        let state = blower_and_chest();
        assert!((inches(&state, 1) - 4.0).abs() < 0.001, "{}", inches(&state, 1));
    }

    #[test]
    fn pipes_take_wind_from_their_chest() {
        let mut state = blower_and_chest();
        // Pipes that take a tenth of what comes through the opening at one inch
        let pipe = PipeWind {
            compartment: 1,
            flow: 0.06,
            reference: 4.0 * INCH,
            rest: 4.0 * INCH,
            sounds_from: 60.0,
            cents_per_percent: 1.0,
            tone_db_per_percent: 0.5,
            overtones_from: 0.0,
        };
        let demand = [0.0, pipe.demand(), 0.0];
        state.advance(5.0, &demand);
        // What comes in is what goes out: 0.3 * sqrt(4 - p) = 0.03 * sqrt(p)
        let expected = 4.0 / 1.01;
        assert!((inches(&state, 1) - expected).abs() < 0.001, "{}", inches(&state, 1));
        let (level, pitch, tone) = pipe.sound_at(state.pressures()[1]);
        // Half a percent of the wind is missing
        assert!((0.98..0.99).contains(&level), "{}", level);
        let cents = 1200.0 * pitch.log2();
        assert!((-0.51..-0.48).contains(&cents), "{}", cents);
        assert!((0.96..0.98).contains(&tone), "{}", tone);

        // It comes back when they stop
        state.advance(5.0, &[]);
        assert!((inches(&state, 1) - 4.0).abs() < 0.001);
        assert_eq!(pipe.sound_at(4.0 * INCH), (1.0, 1.0, 1.0));
    }

    #[test]
    fn without_the_blower_the_wind_runs_out() {
        let mut state = blower_and_chest();
        let pipe = PipeWind {
            compartment: 1,
            flow: 0.06,
            reference: 4.0 * INCH,
            rest: 4.0 * INCH,
            sounds_from: 60.0,
            ..Default::default()
        };
        state.set_opening(0, 0.0);
        state.advance(0.05, &[0.0, pipe.demand(), 0.0]);
        let soon = inches(&state, 1);
        assert!((1.0..3.9).contains(&soon), "{}", soon);
        state.advance(3.0, &[0.0, pipe.demand(), 0.0]);
        assert!(inches(&state, 1) < 0.01);
        assert_eq!(pipe.sound_at(state.pressures()[1]).0, 0.0);
        // And comes back with it
        state.set_opening(0, 1.0);
        state.advance(3.0, &[]);
        assert!((inches(&state, 1) - 4.0).abs() < 0.001);
    }

    /// The bellows (1) between a blower of 7 inches (0) and a chest (2) is
    /// filled through a valve that closes as its board rises.
    fn organ_with_bellows() -> WindState {
        let bellows = Bellows {
            area: 1.0,
            max_extension: 0.3,
            // As heavy as 3.5 inches of water on a square metre
            weight: 3.5 * INCH / GRAVITY as f32,
            inertia: 3.5 * INCH / GRAVITY as f32,
            damping: 22.0,
        };
        let regulator = WindLink {
            valve: Valve::Bellows {
                compartment: 1,
                openings: vec![1.0, 1.0, 0.0],
            },
            ..link(0, 1, 0.3)
        };
        let model = WindModel {
            compartments: vec![
                fixed(7.0),
                Compartment {
                    volume: 0.2,
                    bellows: Some(bellows),
                    ..Default::default()
                },
                chest(0.2),
                fixed(0.0),
            ],
            links: vec![regulator, link(1, 2, 0.3)],
        };
        WindState::new(Arc::new(model))
    }

    #[test]
    fn a_bellows_keeps_the_pressure_of_its_weight() {
        let mut state = organ_with_bellows();
        assert!((inches(&state, 1) - 3.5).abs() < 0.01, "{}", inches(&state, 1));
        assert!((inches(&state, 2) - 3.5).abs() < 0.01, "{}", inches(&state, 2));
        // The board rests where the valve lets in what gets lost: nothing
        assert!((0.29..0.3001).contains(&state.extension[1]), "{}", state.extension[1]);

        // While pipes sound it sinks to where enough comes in, and the
        // pressure of the bellows stays
        let pipe = PipeWind {
            compartment: 2,
            flow: 0.05,
            reference: 3.5 * INCH,
            ..Default::default()
        };
        state.advance(10.0, &[0.0, 0.0, pipe.demand()]);
        assert!((0.15..0.29).contains(&state.extension[1]), "{}", state.extension[1]);
        assert!((inches(&state, 1) - 3.5).abs() < 0.01, "{}", inches(&state, 1));
        let sag = 3.5 - inches(&state, 2);
        assert!((0.02..0.2).contains(&sag), "{}", sag);
    }

    #[test]
    fn the_pressure_does_not_swing_when_nothing_happens() {
        let mut state = organ_with_bellows();
        let before = inches(&state, 2);
        for _ in 0..200 {
            state.advance(0.005, &[]);
            assert!((inches(&state, 2) - before).abs() < 0.002);
        }
    }
}
