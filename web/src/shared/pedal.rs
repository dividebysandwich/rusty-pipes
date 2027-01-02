//! Moving pedals.

use crate::shared::api::StepScale;
use crate::shared::connection::operate_quietly;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

const OPEN: f64 = 127.0;

/// Counts as the server does.
impl StepScale {
    /// The step at a position from 0 to 1, or 0 while the pedal is closed.
    pub fn find_step(&self, position: f64) -> u8 {
        let value = (position * OPEN).round();
        let step = match self.starts.is_empty() {
            // The position of a step can be a little above it after rounding
            true => (position * f64::from(self.step_count) - 0.001).ceil() as u8,
            false => self
                .starts
                .iter()
                .filter(|s| f64::from(**s) <= value)
                .count() as u8,
        };
        step.min(self.step_count)
    }

    /// Where the pedal has to stand for a step.
    pub fn find_position(&self, step: u8) -> f64 {
        let value = match self.starts.get(usize::from(step).wrapping_sub(1)) {
            Some(start) => f64::from(*start),
            None => (OPEN * f64::from(step) / f64::from(self.step_count.max(1))).floor(),
        };
        (value / OPEN).clamp(0.0, 1.0)
    }
}

/// How a pedal is shown: in percent, or in MIDI values if it is a crescendo, so that it reaches
/// each of its steps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PedalScale(pub Option<StepScale>);

impl PedalScale {
    /// The value when the pedal is open.
    pub fn open(&self) -> f64 {
        self.0.as_ref().map_or(100.0, |_| OPEN)
    }

    pub fn to_value(&self, position: f64) -> f64 {
        match self.0 {
            Some(_) => position * OPEN,
            None => (position * 100.0).round(),
        }
    }

    pub fn describe(&self, value: f64) -> String {
        match &self.0 {
            Some(steps) => format!("{} / {}", steps.find_step(value / OPEN), steps.step_count),
            None => format!("{value:.0}%"),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Movement {
    is_sending: bool,
    wanted: Option<(usize, f64)>,
}

/// Returns what moves a box, given by its index, to a position from 0 to 1. It sends one
/// request at a time, and only the newest position.
pub fn create_pedal_mover() -> impl Fn(usize, f64) + Copy + Send + Sync + 'static {
    let movement = StoredValue::new(Movement::default());
    move |index, position| {
        let is_sending = movement.try_update_value(|movement| {
            movement.wanted = Some((index, position));
            std::mem::replace(&mut movement.is_sending, true)
        });
        if is_sending != Some(false) {
            return;
        }
        spawn_local(async move {
            while let Some((index, position)) = movement
                .try_update_value(|movement| movement.wanted.take())
                .flatten()
            {
                // The next movement tries again.
                let _ = operate_quietly(
                    json!({ "action": "set_enclosure", "index": index, "position": position }),
                )
                .await;
            }
            movement.try_update_value(|movement| movement.is_sending = false);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pedal_reaches_all_steps() {
        for step_count in 1..=60 {
            let scale = StepScale {
                step_count,
                starts: Vec::new(),
            };
            for step in 0..=step_count {
                assert_eq!(scale.find_step(scale.find_position(step)), step);
            }
        }
        let uneven = StepScale {
            step_count: 2,
            starts: vec![64, 127],
        };
        assert_eq!(
            [0.4, 0.51, 0.99, 1.0].map(|p| uneven.find_step(p)),
            [0, 1, 1, 2]
        );
        assert_eq!(uneven.find_position(2), 1.0);
    }

    #[test]
    fn a_crescendo_shows_the_step_that_plays() {
        let steps = StepScale {
            step_count: 12,
            starts: Vec::new(),
        };
        let shown = |scale: PedalScale, position| scale.describe(scale.to_value(position));
        for step in 0..=12 {
            let position = steps.find_position(step);
            let scale = PedalScale(Some(steps.clone()));
            assert_eq!(shown(scale, position), format!("{step} / 12"));
        }
        assert_eq!(shown(PedalScale(None), 0.512), "51%");
    }
}
