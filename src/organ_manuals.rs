//! Manuals for organs whose definition doesn't describe any, so that every organ is played in
//! the same way.

use std::collections::BTreeSet;

use rust_i18n::t;

use crate::organ::{Division, Manual, Organ, Stop};
use crate::organ_grandorgue::windchest;

/// What the abbreviations in front of stop names stand for.
const DIVISION_NAMES: &[(&str, &str)] = &[
    ("HW", "Hauptwerk"),
    ("SW", "Swell"),
    ("Pos", "Positiv"),
    ("BW", "Brustwerk"),
    ("OW", "Oberwerk"),
    ("So", "Solo"),
    ("SL", "Solo"),
    ("P", "Pedal"),
    ("Ped", "Pedal"),
    ("GO", "Grand'Organo"),
    ("PT", "Positivo Tergale"),
    ("Gt", "Great"),
    ("Ch", "Choir"),
];

/// In front of the ids of the manuals that are added here.
const ID_PREFIX: &str = "division:";

/// Gives an organ without manuals one for each division that its stops name, in the order of the
/// stops. The stops that name none share a manual. Does nothing if the organ has manuals.
pub fn add_missing_manuals(organ: &mut Organ) {
    if !organ.manuals.is_empty() {
        return;
    }
    let mut ids: Vec<&str> = Vec::new();
    for stop in &organ.stops {
        if !ids.contains(&stop.division_id.as_str()) {
            ids.push(&stop.division_id);
        }
    }
    let mut divisions = Vec::new();
    for (index, id) in ids.into_iter().enumerate() {
        let stops = organ.stops.iter().enumerate();
        let stops = stops.filter(|(_, stop)| stop.division_id == id);
        let (stop_indices, stops): (Vec<usize>, Vec<&Stop>) = stops.unzip();
        let name = match DIVISION_NAMES.iter().find(|(short, _)| *short == id) {
            Some((_, name)) => name.to_string(),
            None if id.is_empty() => t!("console.manual_default").to_string(),
            None => id.to_string(),
        };
        let keys = list_keys(organ, &stops);
        let first_midi_note = keys.first().copied().unwrap_or(36);
        let last_midi_note = keys.last().copied().unwrap_or(96);
        organ.manuals.push(Manual {
            // Settings are saved by it
            id: format!("{ID_PREFIX}{id}"),
            short_name: if id.is_empty() {
                name.clone()
            } else {
                id.to_string()
            },
            is_pedal: name == "Pedal",
            name,
            first_midi_note,
            key_count: last_midi_note - first_midi_note + 1,
            division_indices: vec![index],
            midi_channel_hint: None,
        });
        divisions.push(Division {
            id: format!("{ID_PREFIX}{id}"),
            name: organ.manuals[index].name.clone(),
            stop_indices,
            tremulant_ids: list_tremulants(organ, &stops),
        });
    }
    // Those that act on no stop we know of still need a place
    let mut others: Vec<String> = organ.tremulants.keys().cloned().collect();
    others.retain(|id| !divisions.iter().any(|d| d.tremulant_ids.contains(id)));
    others.sort();
    if let Some(division) = divisions.first_mut() {
        division.tremulant_ids.extend(others);
    }
    organ.divisions = divisions;
}

/// Whether the manuals were added here and aren't those of the definition.
pub fn were_missing(organ: &Organ) -> bool {
    let mut manuals = organ.manuals.iter();
    manuals.any(|manual| manual.id.starts_with(ID_PREFIX))
}

/// The keys (MIDI notes) that play a pipe of one of the stops.
fn list_keys(organ: &Organ, stops: &[&Stop]) -> BTreeSet<u8> {
    let mut keys = BTreeSet::new();
    for stop in stops {
        for link in stop.effective_links() {
            let Some(rank) = organ.ranks.get(&link.rank_id) else {
                continue;
            };
            keys.extend((0..=127).filter(|&key| {
                let pipe = link.pipe_for_key(key);
                pipe.is_some_and(|pipe| rank.pipes.contains_key(&pipe))
            }));
        }
    }
    keys
}

/// The tremulants in the windchests of the stops.
fn list_tremulants(organ: &Organ, stops: &[&Stop]) -> Vec<String> {
    let ranks = stops.iter().flat_map(|stop| &stop.rank_ids);
    let ranks = ranks.filter_map(|id| organ.ranks.get(id));
    let chests = ranks.filter_map(|rank| rank.windchest_group_id.as_ref());
    let chests = chests.filter_map(|id| windchest(organ, id));
    let ids: BTreeSet<&String> = chests.flat_map(|chest| &chest.tremulant_ids).collect();
    let ids = ids
        .into_iter()
        .filter(|id| organ.tremulants.contains_key(*id));
    ids.cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FIXTURE_NOTES, FixtureMode, TempDir, build_fixture_organ};

    #[test]
    fn stops_share_a_manual_if_they_name_no_division() {
        let dir = TempDir::new("manuals");
        let mut organ = build_fixture_organ(dir.path(), FixtureMode::Streaming);
        assert!(!organ.has_console() && !were_missing(&organ));
        add_missing_manuals(&mut organ);
        assert!(were_missing(&organ));

        assert!(organ.has_console());
        assert_eq!(organ.manuals.len(), 1);
        assert_eq!(organ.divisions[0].stop_indices, [0, 1]);
        assert_eq!(organ.divisions[0].tremulant_ids, ["001"]);
        let manual = &organ.manuals[0];
        let (lowest, highest) = (FIXTURE_NOTES.iter().min(), FIXTURE_NOTES.iter().max());
        assert_eq!(Some(&manual.first_midi_note), lowest);
        assert_eq!(
            Some(&(manual.first_midi_note + manual.key_count - 1)),
            highest
        );
    }

    #[test]
    fn each_division_gets_a_manual() {
        let dir = TempDir::new("manuals");
        let mut organ = build_fixture_organ(dir.path(), FixtureMode::Streaming);
        for (stop, division) in organ.stops.iter_mut().zip(["P", "Echo"]) {
            stop.division_id = division.to_string();
        }
        // The tremulant belongs to the second one, whose windchest is named without zeros
        organ.ranks.get_mut("001").unwrap().windchest_group_id = None;
        organ.ranks.get_mut("002").unwrap().windchest_group_id = Some("1".to_string());
        add_missing_manuals(&mut organ);

        let manuals = organ.manuals.iter();
        let manuals: Vec<_> = manuals.map(|m| (m.name.as_str(), m.is_pedal)).collect();
        assert_eq!(manuals, [("Pedal", true), ("Echo", false)]);
        assert_eq!(organ.divisions[0].stop_indices, [0]);
        assert!(organ.divisions[0].tremulant_ids.is_empty());
        assert_eq!(organ.divisions[1].stop_indices, [1]);
        assert_eq!(organ.divisions[1].tremulant_ids, ["001"]);
    }

    #[test]
    fn manuals_of_the_definition_stay_as_they_are() {
        let dir = TempDir::new("manuals");
        let mut organ = build_fixture_organ(dir.path(), FixtureMode::Streaming);
        organ.manuals.push(Manual::default());
        add_missing_manuals(&mut organ);
        assert_eq!(organ.manuals, [Manual::default()]);
        assert!(organ.divisions.is_empty());
    }
}
