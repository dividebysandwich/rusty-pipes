use std::collections::BTreeSet;

use anyhow::Result;
use rayon::prelude::*;

use crate::organ::{Organ, Stop};
use crate::stop_names::{is_mixture, is_special};
use crate::stop_sound::{StopSound, has_pipes, length_of, measure};

/// In the order in which a crescendo adds them
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Foundation,
    /// A fifth or third above the key
    Overtone,
    Mixture,
    Reed,
}

/// A stop of a crescendo from soft to loud.
#[derive(Debug, Clone, PartialEq)]
pub struct RankedStop {
    pub index: usize,
    group: Group,
    length: f32,
    /// How late it comes within its group
    lateness: f32,
    manual: String,
    is_pedal: bool,
}

/// How much later a stop comes for its length, in dB. So a soft 4' can still come before a loud
/// 8'. In the pedal, 16' is as usual as 8'.
fn lateness_of(length: f32, is_pedal: bool) -> f32 {
    match length {
        l if l >= 24.0 => 15.0,
        l if l >= 12.0 && is_pedal => 0.0,
        l if l >= 12.0 => 6.0,
        l if l >= 6.0 => 0.0,
        l if l >= 3.0 => 3.0,
        l if l >= 1.5 => 9.0,
        _ => 12.0,
    }
}

fn is_octave(length: f32) -> bool {
    length > 0.0 && length.log2().fract() == 0.0
}

fn rank_stop(organ: &Organ, index: usize, stop: &Stop, sound: StopSound) -> RankedStop {
    let length = length_of(organ, stop);
    let manual = organ.manuals.iter().find(|manual| {
        let mut divisions = manual.division_indices.iter();
        divisions.any(|&d| {
            organ
                .divisions
                .get(d)
                .is_some_and(|d| d.stop_indices.contains(&index))
        })
    });
    let is_pedal = manual.is_some_and(|manual| manual.is_pedal);
    let group = match () {
        _ if is_mixture(&stop.name) => Group::Mixture,
        _ if !is_octave(length) => Group::Overtone,
        _ if sound.is_reed => Group::Reed,
        _ => Group::Foundation,
    };
    log::debug!(
        "Crescendo: {} is a {:?} of {:.2}' with {:.1} dB",
        stop.name,
        group,
        length,
        sound.loudness_db
    );
    RankedStop {
        index,
        group,
        length,
        lateness: sound.loudness_db + lateness_of(length, is_pedal),
        manual: manual.map(|manual| manual.id.clone()).unwrap_or_default(),
        is_pedal,
    }
}

fn sort(ranked: &mut [RankedStop]) {
    ranked.sort_by(|a, b| (a.group.cmp(&b.group)).then(a.lateness.total_cmp(&b.lateness)));
}

/// Stops that can't be measured are taken for ones of middle loudness, so that none is missing.
fn fill_gaps(sounds: Vec<(usize, Option<StopSound>)>) -> Vec<(usize, StopSound)> {
    let measured = sounds.iter().filter_map(|(_, sound)| *sound);
    let mut levels: Vec<f32> = measured.map(|sound| sound.loudness_db).collect();
    levels.sort_by(f32::total_cmp);
    let Some(&loudness_db) = levels.get(levels.len() / 2) else {
        return Vec::new();
    };
    let middle = StopSound {
        loudness_db,
        is_reed: false,
    };
    let fill = |(index, sound): (usize, Option<StopSound>)| (index, sound.unwrap_or(middle));
    sounds.into_iter().map(fill).collect()
}

/// Sorts the stops of an organ from soft to loud by their samples. Leaves out those that a
/// crescendo shouldn't add, such as a celeste. Reads files, so it takes a moment.
pub fn rank_stops(organ: &Organ) -> Result<Vec<RankedStop>> {
    // Someone may be playing, so most of the processor stays free for the sound
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build()?;
    let stops = organ.stops.par_iter().enumerate();
    let sounds = pool.install(|| {
        stops
            .filter(|(_, stop)| stop.copy_of.is_none())
            .filter(|(_, stop)| !stop.is_key_noise && !is_special(&stop.name))
            .filter(|(_, stop)| has_pipes(organ, stop))
            .map(|(index, stop)| (index, measure(organ, stop)))
            .collect()
    });
    let sounds = fill_gaps(sounds).into_iter();
    let mut ranked: Vec<RankedStop> = sounds
        .map(|(index, sound)| rank_stop(organ, index, &organ.stops[index], sound))
        .collect();
    sort(&mut ranked);
    Ok(ranked)
}

/// The stops that play from the first step on: a soft one for each manual, and for the pedal
/// a 16' together with an 8'.
fn find_first_stops(ranked: &[RankedStop]) -> BTreeSet<usize> {
    let manuals: BTreeSet<&str> = ranked.iter().map(|stop| stop.manual.as_str()).collect();
    let mut first = BTreeSet::new();
    for manual in manuals {
        let own: Vec<&RankedStop> = ranked.iter().filter(|s| s.manual == manual).collect();
        let lengths: &[f32] = match own.iter().any(|stop| stop.is_pedal) {
            true => &[16.0, 8.0],
            false => &[8.0],
        };
        let find = |length: &f32| {
            let mut foundations = own.iter().filter(|s| s.group == Group::Foundation);
            foundations.find(|stop| stop.length == *length)
        };
        let found: Vec<_> = lengths.iter().filter_map(find).collect();
        match found.is_empty() {
            true => first.extend(own.first().map(|stop| stop.index)),
            false => first.extend(found.iter().map(|stop| stop.index)),
        }
    }
    first
}

/// The step from which each stop plays. Those after the first step are spread evenly.
pub fn spread(ranked: &[RankedStop], step_count: u8) -> Vec<(usize, u8)> {
    let first = find_first_stops(ranked);
    let (first, later): (Vec<_>, Vec<_>) = ranked
        .iter()
        .map(|s| s.index)
        .partition(|index| first.contains(index));
    let steps = usize::from(step_count.max(1)) - 1;
    let count = later.len();
    let to_step = |(i, index): (usize, usize)| (index, 1 + ((i + 1) * steps).div_ceil(count) as u8);
    let first = first.into_iter().map(|index| (index, 1));
    first
        .chain(later.into_iter().enumerate().map(to_step))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::{Division, Manual};

    /// Manual, name, loudness and whether it sounds like a reed
    fn rank_all(stops: &[(&str, &str, f32, bool)]) -> Vec<RankedStop> {
        let list_stops = |manual: &str| {
            let stops = stops.iter().enumerate();
            let stops = stops.filter(|(_, stop)| stop.0 == manual);
            stops.map(|(index, _)| index).collect()
        };
        let manual = |id: &str, division, is_pedal| Manual {
            id: id.to_string(),
            division_indices: vec![division],
            is_pedal,
            ..Default::default()
        };
        let division = |id: &str| Division {
            stop_indices: list_stops(id),
            ..Default::default()
        };
        let organ = Organ {
            manuals: vec![manual("P", 0, true), manual("I", 1, false)],
            divisions: vec![division("P"), division("I")],
            ..Default::default()
        };
        let rank =
            |(index, &(_, name, loudness_db, is_reed)): (usize, &(&str, &str, f32, bool))| {
                let stop = Stop {
                    name: name.to_string(),
                    ..Default::default()
                };
                let sound = StopSound {
                    loudness_db,
                    is_reed,
                };
                rank_stop(&organ, index, &stop, sound)
            };
        let mut ranked: Vec<_> = stops.iter().enumerate().map(rank).collect();
        sort(&mut ranked);
        ranked
    }

    const STOPS: [(&str, &str, f32, bool); 10] = [
        ("I", "Trompete 8'", 21.0, true),
        ("I", "Cornet 4f. 8'", 24.0, true),
        ("I", "Quinte 2 2/3'", 2.0, false),
        ("I", "Principal 8'", 14.0, false),
        ("I", "Spitzflöte 4'", 9.0, false),
        ("I", "Gedackt 8'", 6.0, false),
        ("I", "Bourdon 16'", 3.0, false),
        ("P", "Untersatz 32'", 1.0, false),
        ("P", "Gedackt 8'", 6.0, false),
        ("P", "Subbaß 16'", 0.0, false),
    ];

    #[test]
    fn goes_from_soft_to_loud_and_ends_with_the_reeds() {
        let order: Vec<&str> = rank_all(&STOPS).iter().map(|s| STOPS[s.index].1).collect();
        assert_eq!(
            order,
            [
                "Subbaß 16'",
                "Gedackt 8'",
                "Gedackt 8'",
                "Bourdon 16'",
                "Spitzflöte 4'",
                "Principal 8'",
                "Untersatz 32'",
                "Quinte 2 2/3'",
                "Cornet 4f. 8'",
                "Trompete 8'",
            ]
        );
    }

    #[test]
    fn starts_with_every_manual_and_reaches_the_last_step() {
        let ranked = rank_all(&STOPS);
        let steps = spread(&ranked, 8);
        let first: BTreeSet<usize> = steps.iter().filter(|s| s.1 == 1).map(|s| s.0).collect();
        assert_eq!(first, BTreeSet::from([5, 8, 9]));
        let later: Vec<u8> = steps.iter().filter(|s| s.1 > 1).map(|s| s.1).collect();
        assert_eq!(later, [2, 3, 4, 5, 6, 7, 8]);
        assert!(spread(&ranked, 1).iter().all(|s| s.1 == 1));
        assert_eq!(spread(&ranked, 60).iter().map(|s| s.1).max(), Some(60));
        assert!(spread(&[], 10).is_empty());
    }

    #[test]
    fn starts_a_manual_without_8_foot_with_what_it_has() {
        let ranked = rank_all(&[
            ("I", "Octave 4'", 5.0, false),
            ("P", "Posaune 16'", 9.0, true),
        ]);
        assert!(spread(&ranked, 10).iter().all(|s| s.1 == 1));
    }

    #[test]
    fn keeps_stops_that_cannot_be_measured() {
        let sound = |loudness_db| {
            Some(StopSound {
                loudness_db,
                is_reed: true,
            })
        };
        let filled = fill_gaps(vec![
            (0, sound(1.0)),
            (1, None),
            (2, sound(5.0)),
            (3, sound(9.0)),
        ]);
        assert_eq!(filled.len(), 4);
        assert_eq!((filled[1].1.loudness_db, filled[1].1.is_reed), (5.0, false));
        assert!(fill_gaps(vec![(0, None)]).is_empty());
    }
}
