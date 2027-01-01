//! The tone of a pipe in a swell box. Closing the box doesn't only make a pipe
//! softer, its overtones also get weaker than its fundamental.

use std::sync::Arc;

use crate::organ::SwellFilter;
use crate::voice::CHANNEL_COUNT;

/// Weakens what lies above a corner frequency, more so the further the box closes.
pub struct SwellTone {
    boxes: Arc<[(usize, SwellFilter)]>,
    /// Index of the tone of the pipe that a slider of the console sets
    shaped_by: Option<usize>,
    coefficient: f32,
    state: [f32; CHANNEL_COUNT],
    /// False while the box is open and the filter is left out
    is_running: bool,
}

impl SwellTone {
    /// Without a box that changes the tone there is nothing to do, unless
    /// something else does, like a slider of the console or the wind. Then
    /// `overtones_from` is the frequency where the overtones of the pipe
    /// begin, and `shaped_by` the index of the tone that a slider sets.
    pub fn new(
        boxes: &Arc<[(usize, SwellFilter)]>,
        shaped_by: Option<usize>,
        overtones_from: Option<f32>,
        sample_rate: u32,
    ) -> Option<Self> {
        // One filter is enough: several boxes only differ in how much they take
        let filters = boxes.iter().map(|(_, filter)| filter);
        let strongest = filters.min_by(|a, b| a.closed_gain.total_cmp(&b.closed_gain));
        let corner_hz = match (strongest, overtones_from) {
            (Some(strongest), _) => strongest.corner_hz,
            (None, Some(from_hz)) => from_hz,
            (None, None) => return None,
        };
        let corner = (corner_hz / sample_rate as f32).clamp(0.0, 0.49);
        let g = (std::f32::consts::PI * corner).tan();
        Some(Self {
            boxes: Arc::clone(boxes),
            shaped_by,
            coefficient: g / (1.0 + g),
            state: [0.0; CHANNEL_COUNT],
            is_running: false,
        })
    }

    /// Gain of the high frequencies for the positions of all boxes (1.0 = open)
    /// and the tones that the sliders of the console ask for.
    pub fn treble_at(&self, positions: &[f32], tones: &[f32]) -> f32 {
        let gain = |&(index, filter): &(usize, SwellFilter)| {
            let position = positions.get(index).copied().unwrap_or(1.0);
            filter.closed_gain + (1.0 - filter.closed_gain) * position
        };
        let shaped = self.shaped_by.and_then(|index| tones.get(index));
        self.boxes.iter().map(gain).product::<f32>() * shaped.copied().unwrap_or(1.0)
    }

    /// At a treble of 1.0 nothing changes, so the filter can be left out until
    /// then without a click.
    #[inline]
    pub fn process(&mut self, left: f32, right: f32, treble: f32) -> (f32, f32) {
        if !self.is_running {
            // It starts from the sound as it is, not from what it was long ago
            self.state = [left, right];
            self.is_running = true;
        }
        let mut shape = |channel: usize, sample: f32| {
            let step = (sample - self.state[channel]) * self.coefficient;
            let low = self.state[channel] + step;
            self.state[channel] = low + step;
            low + treble * (sample - low)
        };
        (shape(0, left), shape(1, right))
    }

    /// To be called once per block: in silence the state would end up as tiny
    /// numbers that are slow to calculate with.
    /// To be called for a block that is left out.
    pub fn pause(&mut self) {
        self.is_running = false;
    }

    pub fn settle(&mut self) {
        for state in &mut self.state {
            if state.abs() < 1e-15 {
                *state = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn tone(boxes: &[(usize, SwellFilter)]) -> SwellTone {
        SwellTone::new(&boxes.into(), None, None, RATE).unwrap()
    }

    fn closed_box(max_hz: f32, min_hz: f32) -> SwellTone {
        tone(&[(0, SwellFilter::new(max_hz, min_hz, 7.0))])
    }

    /// How much a tone loses in a closed box.
    fn loss_db(mut tone: SwellTone, frequency: f32) -> f32 {
        let treble = tone.treble_at(&[0.0], &[]);
        let (mut before, mut after) = (0.0, 0.0);
        for i in 0..RATE {
            let x = (std::f32::consts::TAU * frequency * i as f32 / RATE as f32).sin();
            let (y, _) = tone.process(x, x, treble);
            if i > RATE / 2 {
                before += x * x;
                after += y * y;
            }
        }
        10.0 * (before / after).log10()
    }

    #[test]
    fn overtones_lose_more_than_the_fundamental() {
        for (frequency, loss) in [
            (20.0, 0.0..0.2),
            (100.0, 0.5..1.5),
            (265.0, 3.0..4.0),
            (700.0, 5.5..6.5),
            (6000.0, 6.8..7.1),
        ] {
            let lost = loss_db(closed_box(100.0, 700.0), frequency);
            assert!(loss.contains(&lost), "{} Hz lost {} dB", frequency, lost);
        }
    }

    #[test]
    fn the_highest_pipes_lose_their_overtones_too() {
        let lost = loss_db(closed_box(4186.0, 22_000.0), 23_000.0);
        assert!((6.5..7.1).contains(&lost), "{}", lost);
    }

    #[test]
    fn without_frequencies_everything_gets_softer() {
        for frequency in [30.0, 3000.0] {
            let lost = loss_db(tone(&[(0, SwellFilter::plain(7.0))]), frequency);
            assert!((lost - 7.0).abs() < 0.01, "{}", lost);
        }
    }

    #[test]
    fn each_box_takes_its_own_share() {
        let strong = SwellFilter::new(100.0, 700.0, 12.0);
        let boxes = tone(&[(0, strong), (2, SwellFilter::plain(0.0))]);
        assert_eq!(boxes.treble_at(&[1.0, 0.0, 0.0], &[]), 1.0);
        assert_eq!(boxes.treble_at(&[0.0, 0.0, 1.0], &[]), strong.closed_gain);
        assert!(SwellTone::new(&Arc::default(), None, None, RATE).is_none());
    }

    #[test]
    fn a_slider_makes_the_overtones_stronger_or_weaker() {
        // A pipe of 100 Hz whose overtones get 6 dB
        for (gain, frequency, loss) in [(2.0, 100.0, -2.0..0.0), (2.0, 4000.0, -6.1..-5.7), (0.5, 4000.0, 5.7..6.1)] {
            let mut tone = SwellTone::new(&Arc::default(), Some(1), Some(250.0), RATE).unwrap();
            let treble = tone.treble_at(&[], &[1.0, gain]);
            let (mut before, mut after) = (0.0, 0.0);
            for i in 0..RATE {
                let x = (std::f32::consts::TAU * frequency * i as f32 / RATE as f32).sin();
                let (y, _) = tone.process(x, x, treble);
                before += x * x;
                after += y * y;
            }
            let lost = 10.0 * (before / after).log10();
            assert!(loss.contains(&lost), "{} Hz lost {} dB", frequency, lost);
        }
    }

    #[test]
    fn silence_clears_the_state() {
        let mut tone = closed_box(50.0, 350.0);
        tone.process(1.0, 1.0, 0.5);
        for _ in 0..RATE / 128 {
            for _ in 0..128 {
                tone.process(0.0, 0.0, 0.5);
            }
            tone.settle();
        }
        assert_eq!(tone.state, [0.0; CHANNEL_COUNT]);
    }
}
