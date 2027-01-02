use std::collections::BTreeSet;
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use realfft::RealFftPlanner;

use crate::organ::{Organ, Rank, Stop};
use crate::stop_names;
use crate::wav_converter::load_sample_head;

/// The keys whose pipes are measured, from the middle of the keyboard
const NOTES: [u8; 3] = [48, 60, 67];
const WINDOW: usize = 32768;
const SHORTEST_WINDOW: usize = 4096;
/// Skips the attack, in seconds
const START: f32 = 0.5;
/// Partials above this multiple of the pitch count as high ones
const HIGH_PARTIALS: f32 = 3.5;
/// Reeds have about as much energy in the high partials as below them
const REED_BRIGHTNESS_DB: f32 = -4.0;

/// A pipe to measure. Ranks keep a few, as the console has no other pipes.
#[derive(Debug, Clone)]
pub struct SoundProbe {
    pub note: u8,
    pub path: PathBuf,
    pub gain_db: f32,
    pub sample_rate: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StopSound {
    /// As heard by the ear, only for comparing stops
    pub loudness_db: f32,
    pub is_reed: bool,
}

fn nearest(notes: impl Iterator<Item = u8>, wanted: i16) -> Option<u8> {
    notes.min_by_key(|&note| ((i16::from(note) - wanted).abs(), note))
}

/// Picks the pipes of a rank that are measured. Stops play it with these offsets from the key.
pub fn pick_probes(rank: &Rank, offsets: &BTreeSet<i16>, sample_rate: u32) -> Vec<SoundProbe> {
    let wanted = offsets
        .iter()
        .flat_map(|offset| NOTES.map(|note| i16::from(note) + offset));
    let notes: BTreeSet<u8> = wanted
        .filter_map(|wanted| nearest(rank.pipes.keys().copied(), wanted))
        .collect();
    let to_probe = |note: u8| {
        let pipe = &rank.pipes[&note];
        SoundProbe {
            note,
            path: pipe.attack_sample_path.clone(),
            gain_db: pipe.gain_db + rank.gain_db,
            sample_rate,
        }
    };
    notes.into_iter().map(to_probe).collect()
}

/// How much higher pipes sound that are so many semitones away.
fn to_ratio(semitones: i16) -> f32 {
    2f32.powf(f32::from(semitones) / 12.0)
}

/// The pipe length of a stop in feet, from the organ file if possible.
pub fn length_of(organ: &Organ, stop: &Stop) -> f32 {
    let links = stop.effective_links();
    let length = links.iter().find_map(|link| {
        // It may play the pipes of another stop an octave or a fifth higher
        let length = organ.ranks.get(&link.rank_id)?.length?;
        Some(length / to_ratio(link.note_offset))
    });
    let named = stop_names::find_length(&stop.name);
    match (length, named) {
        // Some 32' are a 16' and a fifth, which sound an octave lower together
        (Some(length), Some(named)) if named >= 32.0 && named > length => named,
        _ => length.or(named).unwrap_or(8.0),
    }
}

/// How sensitive the ear is at a frequency, as a factor of the energy (A-weighting).
fn ear_weight(hz: f32) -> f32 {
    let f2 = hz * hz;
    let above = 12194f32.powi(2) * f2 * f2;
    let below = (f2 + 20.6f32.powi(2))
        * ((f2 + 107.7f32.powi(2)) * (f2 + 737.9f32.powi(2))).sqrt()
        * (f2 + 12194f32.powi(2));
    (1.2589 * above / below).powi(2)
}

/// The loudness and the brightness in dB of a sound with the given pitch. Each channel counts on
/// its own, because partials may reach the two microphones in opposite phases.
fn analyse(stereo: &[f32], sample_rate: u32, pitch: f32) -> Result<(f32, f32)> {
    let frames = stereo.len() / 2;
    let size = frames.min(WINDOW);
    if size < SHORTEST_WINDOW {
        return Err(anyhow!("The sample is too short to be measured"));
    }
    let transform = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let mut spectrum = transform.make_output_vec();
    let (mut heard, mut low, mut high) = (0.0, 0.0, 0.0);
    for channel in 0..2 {
        let frames = stereo.chunks_exact(2).skip(frames - size);
        let to_windowed = |(i, frame): (usize, &[f32])| {
            let phase = std::f32::consts::TAU * i as f32 / size as f32;
            frame[channel] * (0.5 - 0.5 * phase.cos())
        };
        let mut window: Vec<f32> = frames.enumerate().map(to_windowed).collect();
        transform.process(&mut window, &mut spectrum)?;
        for (i, value) in spectrum.iter().enumerate().skip(1) {
            let hz = i as f32 * sample_rate as f32 / size as f32;
            let energy = value.norm_sqr() / (size as f32).powi(2) / 2.0;
            heard += energy * ear_weight(hz);
            match hz / pitch {
                partial if partial > HIGH_PARTIALS => high += energy,
                // Below the pitch there is only noise, such as from the blower
                partial if partial > 0.4 => low += energy,
                _ => {}
            }
        }
    }
    if heard <= 0.0 || low <= 0.0 {
        return Err(anyhow!("The sample is silent"));
    }
    Ok((10.0 * heard.log10(), 10.0 * (high / low).log10()))
}

fn measure_probe(probe: &SoundProbe, length: f32) -> Result<(f32, f32)> {
    let start = (START * probe.sample_rate as f32) as usize;
    let sample = load_sample_head(&probe.path, probe.sample_rate, start + WINDOW)?;
    let pitch = 440.0 * 2f32.powf((f32::from(probe.note) - 69.0) / 12.0) * 8.0 / length;
    let (loudness, brightness) = analyse(&sample, probe.sample_rate, pitch)?;
    Ok((loudness + probe.gain_db, brightness))
}

/// `length` is that of the pipes.
fn measure_rank(rank: &Rank, offset: i16, length: f32) -> Option<(f32, f32)> {
    let notes = NOTES.iter().filter_map(|&note| {
        let probes = rank.probes.iter().map(|probe| probe.note);
        nearest(probes, i16::from(note) + offset)
    });
    let notes: BTreeSet<u8> = notes.collect();
    let probes = rank
        .probes
        .iter()
        .filter(|probe| notes.contains(&probe.note));
    let measure = |probe| match measure_probe(probe, length) {
        Ok(result) => Some(result),
        Err(e) => {
            log::warn!("Can't measure {:?}: {}", probe.path, e);
            None
        }
    };
    let results: Vec<_> = probes.filter_map(measure).collect();
    let count = results.len() as f32;
    let (loudness, brightness) = results.iter().fold((0.0, 0.0), |sum, result| {
        (sum.0 + result.0, sum.1 + result.1)
    });
    (count > 0.0).then(|| (loudness / count, brightness / count))
}

/// Whether the organ has recordings of a stop. Demos may lack some.
pub fn has_pipes(organ: &Organ, stop: &Stop) -> bool {
    let mut ranks = stop.rank_ids.iter().filter_map(|id| organ.ranks.get(id));
    ranks.any(|rank| !rank.is_percussive && !rank.probes.is_empty())
}

/// Reads the samples of a stop, so it takes a moment. None if they can't be measured.
pub fn measure(organ: &Organ, stop: &Stop) -> Option<StopSound> {
    let links = stop.effective_links();
    let ranks = links
        .iter()
        .filter_map(|link| Some((organ.ranks.get(&link.rank_id)?, link.note_offset)));
    let ranks: Vec<(&Rank, i16)> = ranks.filter(|(rank, _)| !rank.probes.is_empty()).collect();
    // The other perspectives are recordings of the same pipes
    let perspective = ranks.iter().filter_map(|(rank, _)| rank.perspective).min();
    let length = length_of(organ, stop);
    let sounds: Vec<(f32, f32)> = ranks
        .into_iter()
        .filter(|(rank, _)| rank.perspective.is_none() || rank.perspective == perspective)
        .filter_map(|(rank, offset)| {
            let length = rank.length.unwrap_or(length * to_ratio(offset));
            measure_rank(rank, offset, length)
        })
        .collect();
    let loudest = sounds.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    let energy: f32 = sounds.iter().map(|(db, _)| 10f32.powf(db / 10.0)).sum();
    Some(StopSound {
        loudness_db: 10.0 * energy.log10(),
        is_reed: loudest.1 > REED_BRIGHTNESS_DB,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::StopRankLink;

    fn tone(pitch: f32, volume: f32, partials: &[f32]) -> Vec<f32> {
        let value = |i: usize| -> f32 {
            let phase = std::f32::consts::TAU * pitch * i as f32 / 48000.0;
            let partials = partials.iter().enumerate();
            partials
                .map(|(n, level)| level * (phase * (n + 1) as f32).sin())
                .sum()
        };
        (0..WINDOW).flat_map(|i| [volume * value(i); 2]).collect()
    }

    #[test]
    fn tells_loud_from_soft_and_reeds_from_flutes() {
        let flute = analyse(&tone(261.6, 0.1, &[1.0, 0.1, 0.05]), 48000, 261.6).unwrap();
        let louder = analyse(&tone(261.6, 0.2, &[1.0, 0.1, 0.05]), 48000, 261.6).unwrap();
        let reed = analyse(&tone(261.6, 0.1, &[1.0; 12]), 48000, 261.6).unwrap();
        assert!(
            (louder.0 - flute.0 - 6.02).abs() < 0.1,
            "{:?} {:?}",
            flute,
            louder
        );
        assert!(
            flute.1 < -20.0 && reed.1 > REED_BRIGHTNESS_DB,
            "{:?} {:?}",
            flute,
            reed
        );
    }

    #[test]
    fn hears_low_notes_as_softer() {
        let low = analyse(&tone(65.4, 0.1, &[1.0]), 48000, 65.4).unwrap();
        let middle = analyse(&tone(1046.5, 0.1, &[1.0]), 48000, 1046.5).unwrap();
        assert!(low.0 < middle.0 - 15.0, "{:?} {:?}", low, middle);
    }

    #[test]
    fn takes_the_length_from_the_organ_file() {
        let length = |name: &str, length: Option<f32>| {
            let rank = Rank {
                length,
                ..Default::default()
            };
            let organ = Organ {
                ranks: [("1".to_string(), rank)].into(),
                ..Default::default()
            };
            let stop = Stop {
                name: name.to_string(),
                rank_ids: vec!["1".to_string()],
                ..Default::default()
            };
            length_of(&organ, &stop)
        };
        assert_eq!(length("Mixtur 5 fach", Some(2.0)), 2.0);
        assert_eq!(length("Scharff 1'", Some(2.0)), 2.0);
        assert_eq!(length("Großbordun 32′", Some(16.0)), 32.0);
        assert_eq!(length("Octave 4'", None), 4.0);
        assert_eq!(length("Principal", None), 8.0);
    }

    #[test]
    fn a_stop_that_borrows_pipes_is_as_long_as_it_sounds() {
        let rank = Rank {
            length: Some(8.0),
            ..Default::default()
        };
        let organ = Organ {
            ranks: [("1".to_string(), rank)].into(),
            ..Default::default()
        };
        let length = |note_offset| {
            let link = StopRankLink {
                note_offset,
                ..StopRankLink::simple("1")
            };
            let stop = Stop {
                name: "Principal 8'".to_string(),
                links: vec![link],
                ..Default::default()
            };
            length_of(&organ, &stop)
        };
        assert_eq!([0, 12, -12].map(length), [8.0, 4.0, 16.0]);
        assert!((length(19) - 2.67).abs() < 0.01);
    }

    #[test]
    fn hears_channels_in_opposite_phases() {
        let same = tone(261.6, 0.1, &[1.0, 0.5]);
        let opposite: Vec<f32> = same.chunks(2).flat_map(|f| [f[0], -f[1]]).collect();
        let same = analyse(&same, 48000, 261.6).unwrap();
        let opposite = analyse(&opposite, 48000, 261.6).unwrap();
        assert!(
            (same.0 - opposite.0).abs() < 0.01,
            "{:?} {:?}",
            same,
            opposite
        );
    }

    #[test]
    fn refuses_silent_and_short_samples() {
        assert!(analyse(&vec![0.0; WINDOW * 2], 48000, 261.6).is_err());
        assert!(analyse(&[0.1; 200], 48000, 261.6).is_err());
    }
}
