//! Speakers beyond the first two. The outputs of a sound card are used as stereo pairs, and each
//! of the places where the pipes were recorded can have its own one. The rest plays on the first.

/// How many outputs can be chosen.
pub const OUTPUT_COUNTS: [u16; 4] = [2, 4, 6, 8];

const TEST_TONE_SECS: f32 = 0.5;
const TEST_TONE_LEVEL: f32 = 0.1;
/// For the left and the right speaker
const TEST_TONE_HZ: [f32; 2] = [440.0, 660.0];

/// The pair of a perspective unless the player chooses another one.
pub fn default_pair(perspective: usize, pair_count: usize) -> usize {
    if perspective < pair_count {
        perspective
    } else {
        0
    }
}

/// How players know the pair, as outputs are counted from 1.
pub fn pair_name(pair: usize) -> String {
    format!("{}+{}", pair * 2 + 1, pair * 2 + 2)
}

/// What the player can choose for a device with `most` outputs. The current choice stays, as the
/// device may only be switched off.
pub fn list_output_counts(most: u16, chosen: u16) -> Vec<u16> {
    let counts = OUTPUT_COUNTS.into_iter();
    counts
        .filter(|count| *count <= most.max(2) || *count == chosen)
        .collect()
}

/// Returns the channels to open a device with and how many of them to use, or nothing if it
/// can't even play stereo.
pub fn choose_channels(wanted: u16, default: u16, available: &[u16]) -> Option<(u16, u16)> {
    // Only whole pairs
    let wanted = wanted / 2 * 2;
    if wanted <= 2 {
        // Others stay silent
        let is_usable = default >= 2 && available.contains(&default);
        let stereo = available.iter().copied().filter(|count| *count >= 2).min();
        return Some((if is_usable { default } else { stereo? }, 2));
    }
    let enough = available.iter().copied().filter(|count| *count >= wanted);
    if let Some(count) = enough.min() {
        return Some((count, wanted));
    }
    let most = available
        .iter()
        .copied()
        .max()
        .filter(|count| *count >= 2)?;
    Some((most, most / 2 * 2))
}

struct Route {
    pair: usize,
    wanted: usize,
}

struct TestTone {
    pair: usize,
    position: usize,
}

/// Collects the sound of each pair of outputs.
pub struct OutputMixer {
    /// Interleaved stereo samples
    pairs: Vec<Vec<f32>>,
    routes: Vec<Route>,
    test_tone: Option<TestTone>,
    sample_rate: u32,
}

impl OutputMixer {
    pub fn new(
        pair_count: usize,
        perspective_count: usize,
        buffer_size_frames: usize,
        sample_rate: u32,
    ) -> Self {
        let to_route = |perspective| {
            let pair = default_pair(perspective, pair_count);
            Route { pair, wanted: pair }
        };
        Self {
            pairs: vec![vec![0.0; buffer_size_frames * 2]; pair_count.max(1)],
            routes: (0..perspective_count).map(to_route).collect(),
            test_tone: None,
            sample_rate,
        }
    }

    pub fn pair_count(&self) -> usize {
        self.pairs.len()
    }

    pub fn set_pair(&mut self, perspective: usize, pair: usize) {
        if let Some(route) = self.routes.get_mut(perspective)
            && pair < self.pairs.len()
        {
            route.wanted = pair;
        }
    }

    /// Moves a perspective to its new pair once it is silent, as held notes would click. Returns
    /// whether it may sound, or has to become silent for that.
    pub fn is_settled(&mut self, perspective: usize, volume: f32) -> bool {
        let Some(route) = self.routes.get_mut(perspective) else {
            return true;
        };
        if volume == 0.0 {
            route.pair = route.wanted;
        }
        route.pair == route.wanted
    }

    pub fn clear(&mut self) {
        for samples in &mut self.pairs {
            samples.fill(0.0);
        }
    }

    /// Where the sound of the pipes of a perspective is added.
    pub fn buffer_of(&mut self, perspective: Option<usize>) -> &mut [f32] {
        let route = perspective.and_then(|index| self.routes.get(index));
        &mut self.pairs[route.map_or(0, |route| route.pair)]
    }

    pub fn buffers(&mut self) -> impl Iterator<Item = &mut Vec<f32>> {
        self.pairs.iter_mut()
    }

    /// All pairs together in stereo, for recordings.
    pub fn write_stereo(&self, stereo: &mut [f32]) {
        stereo.fill(0.0);
        for samples in &self.pairs {
            for (sum, sample) in stereo.iter_mut().zip(samples) {
                *sum += sample;
            }
        }
    }

    pub fn start_test_tone(&mut self, pair: usize) {
        if pair < self.pairs.len() {
            self.test_tone = Some(TestTone { pair, position: 0 });
        }
    }

    /// First on the left and then on the right speaker.
    pub fn add_test_tone(&mut self) {
        let Some(tone) = &mut self.test_tone else {
            return;
        };
        let length = (TEST_TONE_SECS * self.sample_rate as f32) as usize;
        for frame in self.pairs[tone.pair].chunks_exact_mut(2) {
            let side = tone.position / length;
            if side > 1 {
                self.test_tone = None;
                return;
            }
            let place = (tone.position % length) as f32;
            let swell = (place / length as f32 * std::f32::consts::PI).sin();
            let angle = place / self.sample_rate as f32 * TEST_TONE_HZ[side];
            frame[side] += (angle * std::f32::consts::TAU).sin() * swell * TEST_TONE_LEVEL;
            tone.position += 1;
        }
    }

    /// All outputs in the order that the device plays them.
    pub fn interleave(&self, output: &mut [f32]) {
        let channels = self.pairs.len() * 2;
        for (pair, samples) in self.pairs.iter().enumerate() {
            let frames = output.chunks_exact_mut(channels);
            for (frame, sample) in frames.zip(samples.chunks_exact(2)) {
                frame[pair * 2..pair * 2 + 2].copy_from_slice(sample);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_a_device_with_enough_channels() {
        // Stereo stays as the device has it
        assert_eq!(choose_channels(2, 2, &[1, 2, 6]), Some((2, 2)));
        assert_eq!(choose_channels(2, 6, &[2, 6]), Some((6, 2)));
        assert_eq!(choose_channels(2, 1, &[1, 2]), Some((2, 2)));
        assert_eq!(choose_channels(6, 2, &[2, 6, 8]), Some((6, 6)));
        assert_eq!(choose_channels(4, 2, &[2, 8]), Some((8, 4)));
        assert_eq!(choose_channels(5, 2, &[2, 8]), Some((8, 4)));
        assert_eq!(choose_channels(3, 2, &[2, 8]), Some((2, 2)));
        // Another device than the one that it was set up for
        assert_eq!(choose_channels(6, 2, &[1, 2]), Some((2, 2)));
        assert_eq!(choose_channels(8, 2, &[2, 5]), Some((5, 4)));
        assert_eq!(choose_channels(6, 1, &[1]), None);
    }

    #[test]
    fn a_choice_stays_while_the_device_is_away() {
        assert_eq!(list_output_counts(8, 2), [2, 4, 6, 8]);
        assert_eq!(list_output_counts(5, 2), [2, 4]);
        assert_eq!(list_output_counts(2, 6), [2, 6]);
        assert_eq!(list_output_counts(1, 2), [2]);
    }

    #[test]
    fn plays_each_perspective_on_its_pair() {
        let mut mixer = OutputMixer::new(3, 4, 1, 48_000);
        for (perspective, level) in [(None, 1.0), (Some(1), 2.0), (Some(2), 3.0), (Some(3), 4.0)] {
            for sample in mixer.buffer_of(perspective) {
                *sample += level;
            }
        }
        let mut output = [0.0; 6];
        mixer.interleave(&mut output);
        // There is no fourth pair
        assert_eq!(output, [5.0, 5.0, 2.0, 2.0, 3.0, 3.0]);
        let mut stereo = [9.0; 2];
        mixer.write_stereo(&mut stereo);
        assert_eq!(stereo, [10.0, 10.0]);
    }

    #[test]
    fn a_perspective_moves_when_it_is_silent() {
        let mut mixer = OutputMixer::new(2, 1, 1, 48_000);
        mixer.set_pair(0, 1);
        assert!(!mixer.is_settled(0, 0.5));
        mixer.buffer_of(Some(0)).fill(1.0);
        assert_eq!(mixer.pairs, [[1.0, 1.0], [0.0, 0.0]]);
        assert!(mixer.is_settled(0, 0.0));
        mixer.clear();
        mixer.buffer_of(Some(0)).fill(1.0);
        assert_eq!(mixer.pairs, [[0.0, 0.0], [1.0, 1.0]]);
        // Unknown ones change nothing
        mixer.set_pair(0, 2);
        mixer.set_pair(5, 0);
        assert!(mixer.is_settled(0, 1.0));
    }

    #[test]
    fn the_test_tone_sounds_left_and_then_right() {
        let mut mixer = OutputMixer::new(2, 0, 480, 4_800);
        mixer.start_test_tone(7);
        mixer.start_test_tone(1);
        let mut sides = Vec::new();
        for _ in 0..12 {
            mixer.clear();
            mixer.add_test_tone();
            assert!(mixer.pairs[0].iter().all(|sample| *sample == 0.0));
            let is_loud = |side| {
                let samples = mixer.pairs[1].iter().skip(side).step_by(2);
                samples.fold(0.0f32, |peak, sample| peak.max(sample.abs())) > 0.01
            };
            sides.push((is_loud(0), is_loud(1)));
        }
        let (left, right, off) = ((true, false), (false, true), (false, false));
        assert_eq!(sides[..5], [left; 5]);
        assert_eq!(sides[5..10], [right; 5]);
        assert_eq!(sides[10..], [off; 2]);
    }
}
