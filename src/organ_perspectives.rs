//! Finds which ranks were recorded from the same place, e.g. close to the pipes or in the back
//! of the church. Hauptwerk has no list of them, but the console of such an organ has a slider
//! for the volume of each place, and the definition says which ranks follow it.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::organ::{Perspective, PerspectiveSelection, is_tremmed};
use crate::organ_hauptwerk::{Fields, field, numeric};

/// How the ranks of an organ belong together.
#[derive(Debug, Default)]
pub struct PerspectivePlan {
    pub perspectives: Vec<Perspective>,
    /// Index of the perspective by the ID of the rank. Ranks that don't belong to any are missing.
    rank_perspective: HashMap<String, usize>,
    /// IDs of the ranks that were recorded while the tremulant was running.
    pub tremmed_ranks: HashSet<String>,
}

impl PerspectivePlan {
    /// Whether the samples of a rank are wanted.
    pub fn is_loaded(&self, rank_id: &str) -> bool {
        self.perspective_of(rank_id)
            .is_none_or(|index| self.perspectives[index].loaded)
    }

    pub fn perspective_of(&self, rank_id: &str) -> Option<usize> {
        self.rank_perspective.get(rank_id).copied()
    }

    /// `ranks` are IDs and names. Each of `ranks_of_stops` has the ranks that sound together.
    pub fn new<'a>(
        ranks: impl Iterator<Item = (&'a str, &'a str)>,
        sliders: &VolumeSliders,
        ranks_of_stops: &[Vec<&str>],
        selection: &PerspectiveSelection,
    ) -> Self {
        let tremmed_ranks = ranks
            .filter(|(_, name)| is_tremmed(name))
            .map(|(id, _)| id.to_string())
            .collect();
        let slider_of = sliders.find_places(ranks_of_stops);
        // Only those that sound together can be mixed
        let mut used: BTreeSet<usize> = BTreeSet::new();
        for ranks in ranks_of_stops {
            let of_stop = ranks.iter().filter_map(|id| slider_of.get(id).copied());
            let of_stop: BTreeSet<usize> = of_stop.collect();
            if of_stop.len() > 1 {
                used.extend(of_stop);
            }
        }
        let used: Vec<&Slider> = used.iter().map(|&index| &sliders.sliders[index]).collect();
        let place_of = |slider: usize| used.iter().position(|s| s.index == slider);
        let rank_perspective = slider_of
            .iter()
            .filter_map(|(rank, slider)| Some((rank.to_string(), place_of(*slider)?)))
            .collect();
        let ids: Vec<&str> = used.iter().map(|slider| slider.id).collect();
        let names = strip_common_words(used.iter().map(|s| strip_number(s.name)).collect());
        let perspectives = names
            .into_iter()
            .zip(&ids)
            .zip(selection.resolve(&ids))
            .map(|((name, id), loaded)| Perspective {
                id: id.to_string(),
                name,
                loaded,
                enclosure: None,
            })
            .collect();
        Self {
            perspectives,
            rank_perspective,
            tremmed_ranks,
        }
    }
}

struct Slider<'a> {
    index: usize,
    id: &'a str,
    name: &'a str,
}

/// The controls that the player can move, with the ranks whose volume they set.
#[derive(Default)]
pub struct VolumeSliders<'a> {
    sliders: Vec<Slider<'a>>,
    /// Indices of the sliders by the ID of the rank
    of_rank: HashMap<&'a str, BTreeSet<usize>>,
}

impl<'a> VolumeSliders<'a> {
    /// `levels` are the IDs of ranks with the control that scales some of their pipes.
    pub fn new(
        extras: &'a HashMap<String, Vec<Fields>>,
        levels: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let list = |name: &str| extras.get(name).map(Vec::as_slice).unwrap_or_default();
        let mut sliders: Vec<Slider> = list("ContinuousControl")
            .iter()
            .filter(|control| {
                field(control, "Clickable") != Some("N")
                    && field(control, "ImageSetInstanceID").is_some()
            })
            .filter_map(|control| {
                Some(Slider {
                    index: 0,
                    id: field(control, "ControlID")?,
                    name: field(control, "Name").unwrap_or_default(),
                })
            })
            .collect();
        sliders.sort_by_key(|slider| numeric(slider.id));
        for (index, slider) in sliders.iter_mut().enumerate() {
            slider.index = index;
        }
        let index_of: HashMap<&str, usize> = sliders.iter().map(|s| (s.id, s.index)).collect();

        // The controls that another one follows
        let mut sources: HashMap<&str, Vec<&str>> = HashMap::new();
        let single = list("ContinuousControlLinkage")
            .iter()
            .map(|link| (link, "SourceControlID", "DestControlID"));
        let double = list("ContinuousControlDoubleLinkage")
            .iter()
            .flat_map(|link| ["FirstSourceControl_ID", "SecondSourceControl_ID"].map(|s| (link, s)))
            .map(|(link, source)| (link, source, "DestControl_ID"));
        for (link, source, dest) in single.chain(double) {
            if let (Some(source), Some(dest)) = (field(link, source), field(link, dest)) {
                sources.entry(dest).or_default().push(source);
            }
        }

        let mut controls_of: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (rank, control) in levels {
            controls_of.entry(rank).or_default().insert(control);
        }
        // Up to the first ones that the player can move
        let find_sliders = |controls: HashSet<&'a str>| -> BTreeSet<usize> {
            let mut waiting: Vec<&str> = controls.into_iter().collect();
            let mut seen = HashSet::new();
            let mut found = BTreeSet::new();
            while let Some(id) = waiting.pop() {
                if !seen.insert(id) {
                    continue;
                }
                match index_of.get(id) {
                    Some(index) => {
                        found.insert(*index);
                    }
                    None => waiting.extend(sources.get(id).into_iter().flatten()),
                }
            }
            found
        };
        let of_rank = controls_of
            .into_iter()
            .map(|(rank, controls)| (rank, find_sliders(controls)))
            .collect();
        Self { sliders, of_rank }
    }

    /// The slider for the place of each rank: the one that the most ranks follow. Most stops have
    /// ranks from other places as well, but the slider of a keyboard or of the whole organ sets
    /// all ranks of a stop.
    fn find_places(&self, ranks_of_stops: &[Vec<&str>]) -> HashMap<&'a str, usize> {
        let mut rank_counts: HashMap<usize, usize> = HashMap::new();
        for &index in self.of_rank.values().flatten() {
            *rank_counts.entry(index).or_default() += 1;
        }
        // Stops that have other ranks as well, and those that don't
        let mut stop_counts: HashMap<usize, (usize, usize)> = HashMap::new();
        for ranks in ranks_of_stops {
            let of_ranks: Vec<_> = ranks.iter().map(|id| self.of_rank.get(id)).collect();
            let is_shared = |index: &usize| {
                let mut of_ranks = of_ranks.iter();
                of_ranks.all(|found| found.is_some_and(|found| found.contains(index)))
            };
            let all: BTreeSet<usize> = of_ranks
                .iter()
                .copied()
                .flatten()
                .flatten()
                .copied()
                .collect();
            for index in all {
                let (split, whole) = stop_counts.entry(index).or_default();
                *(if is_shared(&index) { whole } else { split }) += 1;
            }
        }
        let is_place = |index: &usize| {
            let counts = stop_counts.get(index);
            counts.is_some_and(|(split, whole)| split > whole)
        };
        let to_place = |(rank, found): (&&'a str, &BTreeSet<usize>)| {
            let order = |index: &&usize| (rank_counts[*index], Reverse(**index));
            let of_place = found.iter().filter(|index| is_place(index));
            Some((*rank, *of_place.max_by_key(order)?))
        };
        self.of_rank.iter().filter_map(to_place).collect()
    }
}

/// "05. AudioGroup Close" is "AudioGroup Close".
fn strip_number(name: &str) -> &str {
    match name.split_once('.') {
        Some((number, rest))
            if !rest.trim().is_empty() && number.trim().chars().all(|c| c.is_ascii_digit()) =>
        {
            rest.trim()
        }
        _ => name.trim(),
    }
}

/// "AudioGroup Close" and "AudioGroup Rear" are "Close" and "Rear".
fn strip_common_words(names: Vec<&str>) -> Vec<String> {
    let words: Vec<Vec<&str>> = names
        .iter()
        .map(|n| n.split_whitespace().collect())
        .collect();
    let shortest = words.iter().map(Vec::len).min().unwrap_or(0);
    let is_common = |place: &usize| words.iter().all(|name| name[*place] == words[0][*place]);
    let count = (0..shortest.saturating_sub(1))
        .take_while(is_common)
        .count();
    words.iter().map(|name| name[count..].join(" ")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(list: &[&[(&str, &str)]]) -> Vec<Fields> {
        let to_fields = |row: &&[(&str, &str)]| {
            let pairs = row.iter().map(|(k, v)| (k.to_string(), v.to_string()));
            pairs.collect()
        };
        list.iter().map(to_fields).collect()
    }

    fn control<'a>(id: &'a str, name: &'a str, clickable: &'a str) -> [(&'a str, &'a str); 4] {
        [
            ("ControlID", id),
            ("Name", name),
            ("Clickable", clickable),
            ("ImageSetInstanceID", "1"),
        ]
    }

    /// A slider for each of two places and one for everything. The hidden controls 11 and 12
    /// have the product of a place and everything.
    fn extras() -> HashMap<String, Vec<Fields>> {
        let product = |place: &'static str, dest: &'static str| {
            [
                ("FirstSourceControl_ID", place),
                ("SecondSourceControl_ID", "1"),
                ("DestControl_ID", dest),
            ]
        };
        HashMap::from([
            (
                "ContinuousControl".to_string(),
                rows(&[
                    &control("3", "03. Group Nave", "Y"),
                    &control("2", "02. Group Loft", "Y"),
                    &control("1", "01. Group Everything", "Y"),
                    &control("11", "hidden", "N"),
                    &control("12", "hidden", "N"),
                    &control("21", "hidden", "N"),
                ]),
            ),
            (
                "ContinuousControlDoubleLinkage".to_string(),
                rows(&[&product("2", "11"), &product("3", "12")]),
            ),
            (
                "ContinuousControlLinkage".to_string(),
                // In a circle
                rows(&[
                    &[("SourceControlID", "12"), ("DestControlID", "21")],
                    &[("SourceControlID", "21"), ("DestControlID", "12")],
                ]),
            ),
        ])
    }

    const RANKS: [(&str, &str); 5] = [
        ("a", "Flute A"),
        ("b", "Flute B"),
        ("c", "Reed A"),
        ("d", "Reed B"),
        ("e", "Reed B (tremmed)"),
    ];
    const LEVELS: [(&str, &str); 5] = [
        ("a", "11"),
        ("b", "12"),
        ("c", "11"),
        ("d", "21"),
        ("e", "21"),
    ];

    fn plan(selection: &PerspectiveSelection, stops: &[Vec<&str>]) -> PerspectivePlan {
        let extras = extras();
        let sliders = VolumeSliders::new(&extras, LEVELS.into_iter());
        PerspectivePlan::new(RANKS.into_iter(), &sliders, stops, selection)
    }

    #[test]
    fn places_are_the_sliders_that_their_ranks_follow() {
        let stops = [vec!["a", "b"], vec!["c", "d"]];
        let all = plan(&PerspectiveSelection::All, &stops);
        let found: Vec<_> = all
            .perspectives
            .iter()
            .map(|p| (&*p.id, &*p.name, p.loaded))
            .collect();
        assert_eq!(found, [("2", "Loft", true), ("3", "Nave", true)]);
        let of_ranks = RANKS.map(|(id, _)| all.perspective_of(id));
        assert_eq!(of_ranks, [Some(0), Some(1), Some(0), Some(1), Some(1)]);
        assert_eq!(all.tremmed_ranks, HashSet::from(["e".to_string()]));

        let some = plan(
            &PerspectiveSelection::Without(vec!["3".to_string()]),
            &stops,
        );
        let loaded = RANKS.map(|(id, _)| some.is_loaded(id));
        assert_eq!(loaded, [true, false, true, false, false]);
        assert!(some.is_loaded("unknown"));
    }

    #[test]
    fn ranks_that_never_sound_together_are_no_places() {
        let one_each = plan(&PerspectiveSelection::All, &[vec!["a"], vec!["d"]]);
        assert!(one_each.perspectives.is_empty());
        assert_eq!(one_each.perspective_of("a"), None);
        // They follow the same slider
        let same = plan(&PerspectiveSelection::All, &[vec!["a", "c"]]);
        assert!(same.perspectives.is_empty());
        assert!(same.is_loaded("a"));
        // One stop borrows a rank of another keyboard
        let borrowed = [vec!["a"], vec!["c"], vec!["d"], vec!["b"], vec!["a", "b"]];
        let borrowed = plan(&PerspectiveSelection::All, &borrowed);
        assert!(borrowed.perspectives.is_empty());
    }

    #[test]
    fn names_are_as_short_as_they_can_be() {
        assert_eq!(
            strip_common_words(vec!["Group Loft", "Group Nave"]),
            ["Loft", "Nave"]
        );
        assert_eq!(
            strip_common_words(vec!["Group", "Group Nave"]),
            ["Group", "Group Nave"]
        );
        assert_eq!(strip_common_words(vec!["Same", "Same"]), ["Same", "Same"]);
        assert!(strip_common_words(Vec::new()).is_empty());
        assert_eq!(strip_number("05. Group"), "Group");
        assert_eq!(strip_number("Mixer 1. left"), "Mixer 1. left");
    }
}
