use std::collections::{BTreeMap, HashMap, HashSet};

/// Turns a switch on while the source and the condition are on.
pub struct Link<'a> {
    /// None if it has to be off, and is off until the player turns it on
    pub source: Option<&'a str>,
    /// None if there is none, or if it has to be off
    pub condition: Option<&'a str>,
}

/// A stop by its ID and the ID of its division, which has its keys.
pub type StopOfDivision<'a> = (&'a str, &'a str);

/// The ID of the division and the MIDI note.
pub type Key<'a> = (&'a str, u8);

/// What has to be on for a switch to be on. Nothing if it always is.
#[derive(Default, Clone, Copy, PartialEq, Eq, Hash)]
struct Need<'a> {
    stop: Option<StopOfDivision<'a>>,
    key: Option<Key<'a>>,
}

/// The switches between the keys and the pipes of a Hauptwerk organ. Some organs have no
/// list of the ranks of their stops, but open each pipe with a switch of its own.
#[derive(Default)]
pub struct Pallets<'a> {
    /// By the switch that they turn on
    pub links: HashMap<&'a str, Vec<Link<'a>>>,
    pub stops: HashMap<&'a str, Vec<StopOfDivision<'a>>>,
    pub keys: HashMap<&'a str, Vec<Key<'a>>>,
    /// Switches that are on unless the player turns them off
    pub always_on: HashSet<&'a str>,
}

impl<'a> Pallets<'a> {
    pub fn search<'p>(&'p self) -> PlayerSearch<'p, 'a> {
        PlayerSearch {
            pallets: self,
            finished: HashMap::new(),
        }
    }
}

type Needs<'a> = HashSet<Need<'a>>;

/// Finds who opens a pipe. Many pipes share switches, so it remembers what it has found.
pub struct PlayerSearch<'p, 'a> {
    pallets: &'p Pallets<'a>,
    finished: HashMap<&'a str, Needs<'a>>,
}

impl<'a> PlayerSearch<'_, 'a> {
    /// The stops with their keys that open the pipe of a switch.
    pub fn find_players(&mut self, switch_id: &'a str) -> Vec<(&'a str, u8)> {
        self.find_needs(switch_id);
        let to_player = |need: &Need<'a>| match (need.stop, need.key) {
            // A stop has the keys of its division, others come from couplers
            (Some((stop_id, stop_division)), Some((division, note)))
                if stop_division == division =>
            {
                Some((stop_id, note))
            }
            _ => None,
        };
        let needs = &self.finished[switch_id];
        let mut players: Vec<_> = needs.iter().filter_map(to_player).collect();
        players.sort_unstable();
        players.dedup();
        players
    }

    /// Each need alone is enough to turn the switch on. Links can form circles, so the needs are
    /// passed on from switch to switch until nothing new turns up.
    fn find_needs(&mut self, switch_id: &'a str) {
        let mut found: HashMap<&'a str, Needs<'a>> = HashMap::new();
        let mut followers: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        let mut order = Vec::new();
        let mut unvisited = vec![switch_id];
        while let Some(id) = unvisited.pop() {
            if self.finished.contains_key(id) || found.contains_key(id) {
                continue;
            }
            found.insert(id, self.find_own_needs(id));
            order.push(id);
            for link in self.links_to(id) {
                for source in link.source.into_iter().chain(link.condition) {
                    followers.entry(source).or_default().push(id);
                    unvisited.push(source);
                }
            }
        }

        // The sources are behind the switches that they turn on
        let mut waiting = order;
        let mut is_waiting: HashSet<&str> = waiting.iter().copied().collect();
        while let Some(id) = waiting.pop() {
            is_waiting.remove(id);
            let needs_of = |id: &str| found.get(id).or_else(|| self.finished.get(id));
            let always = Needs::from([Need::default()]);
            let mut new = Needs::new();
            for link in self.links_to(id) {
                let of_source = link.source.map_or(Some(&always), needs_of);
                let of_condition = link.condition.map_or(Some(&always), needs_of);
                for source in of_source.into_iter().flatten() {
                    let conditions = of_condition.into_iter().flatten();
                    new.extend(conditions.filter_map(|need| join(*source, *need)));
                }
            }
            let needs = found.entry(id).or_default();
            let count = needs.len();
            needs.extend(new);
            if needs.len() > count {
                for follower in followers.get(id).into_iter().flatten() {
                    if is_waiting.insert(follower) {
                        waiting.push(follower);
                    }
                }
            }
        }
        self.finished.extend(found);
    }

    fn find_own_needs(&self, switch_id: &str) -> Needs<'a> {
        let stops = self.pallets.stops.get(switch_id).into_iter().flatten();
        let keys = self.pallets.keys.get(switch_id).into_iter().flatten();
        let of_stop = |stop: &StopOfDivision<'a>| Need {
            stop: Some(*stop),
            key: None,
        };
        let of_key = |key: &Key<'a>| Need {
            stop: None,
            key: Some(*key),
        };
        let mut needs: Needs = stops.map(of_stop).chain(keys.map(of_key)).collect();
        if needs.is_empty() && self.pallets.always_on.contains(switch_id) {
            needs.insert(Need::default());
        }
        needs
    }

    /// None for the switches of stops and keys, as only the player turns them on.
    fn links_to(&self, switch_id: &str) -> &[Link<'a>] {
        let pallets = self.pallets;
        if pallets.stops.contains_key(switch_id) || pallets.keys.contains_key(switch_id) {
            return &[];
        }
        pallets.links.get(switch_id).map_or(&[], Vec::as_slice)
    }
}

/// None if they need two different stops or keys.
fn join<'a>(a: Need<'a>, b: Need<'a>) -> Option<Need<'a>> {
    fn fits<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool {
        a.is_none() || b.is_none() || a == b
    }
    (fits(a.stop, b.stop) && fits(a.key, b.key)).then(|| Need {
        stop: a.stop.or(b.stop),
        key: a.key.or(b.key),
    })
}

/// Which pipe of a rank sounds for each key, as the notes of both. A key can play several pipes,
/// so there is one list for the first pipe of all keys, one for the second and so on.
pub fn split_by_key(notes: &[(u8, u8)]) -> Vec<BTreeMap<u8, u8>> {
    let mut lists: Vec<BTreeMap<u8, u8>> = Vec::new();
    let mut notes = notes.to_vec();
    notes.sort_unstable();
    notes.dedup();
    for (key, note) in notes {
        match lists.iter_mut().find(|list| !list.contains_key(&key)) {
            Some(list) => {
                list.insert(key, note);
            }
            None => lists.push(BTreeMap::from([(key, note)])),
        }
    }
    lists
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link<'a>(source: &'a str, condition: &'a str) -> Link<'a> {
        let condition = Some(condition).filter(|id| !id.is_empty());
        Link {
            source: Some(source),
            condition,
        }
    }

    fn pallets() -> Pallets<'static> {
        Pallets {
            stops: HashMap::from([
                ("8'", vec![("1", "great")]),
                ("16'", vec![("2", "pedal")]),
                ("both", vec![("3", "great"), ("4", "pedal")]),
            ]),
            keys: HashMap::from([
                ("key c1", vec![("great", 48)]),
                ("key c2", vec![("great", 60)]),
                ("pedal c0", vec![("pedal", 36)]),
            ]),
            ..Default::default()
        }
    }

    #[test]
    fn finds_the_stop_and_the_key_of_a_pipe() {
        let mut pallets = pallets();
        pallets.links = HashMap::from([
            // A stop with its own key, and a pedal stop that borrows the pipe
            (
                "pipe",
                vec![link("division c1", "8'"), link("16'", "pedal c0")],
            ),
            // The links form a circle
            ("division c1", vec![link("key c1", ""), link("pipe", "")]),
        ]);
        assert_eq!(
            pallets.search().find_players("pipe"),
            [("1", 48), ("2", 36)]
        );
        assert_eq!(pallets.search().find_players("noise"), []);
    }

    #[test]
    fn follows_relays_but_not_what_is_normally_off() {
        let mut pallets = pallets();
        pallets.always_on.insert("blower");
        pallets.links = HashMap::from([
            ("relay", vec![link("8'", "blower")]),
            ("pipe", vec![link("coupled", "relay")]),
            // The octave coupler of the same keyboard
            (
                "coupled",
                vec![link("key c2", ""), link("key c1", "octave coupler")],
            ),
            ("trem pipe", vec![link("pipe", "tremulant")]),
        ]);
        assert_eq!(pallets.search().find_players("pipe"), [("1", 60)]);
        assert_eq!(pallets.search().find_players("trem pipe"), []);
    }

    #[test]
    fn finds_all_players_behind_a_circle() {
        let mut pallets = pallets();
        pallets.links = HashMap::from([
            ("a", vec![link("b", ""), link("key c1", "8'")]),
            ("b", vec![link("a", ""), link("key c2", "8'")]),
        ]);
        // What the first search has remembered must not hide anything from the second one
        let mut search = pallets.search();
        assert_eq!(search.find_players("a"), [("1", 48), ("1", 60)]);
        assert_eq!(search.find_players("b"), [("1", 48), ("1", 60)]);
    }

    #[test]
    fn copes_with_switches_that_all_turn_each_other_on() {
        let names: Vec<String> = (0..40).map(|number| number.to_string()).collect();
        let names: &'static [String] = names.leak();
        let mut pallets = pallets();
        for name in names {
            let others = names.iter().filter(|other| *other != name);
            let links = others.map(|other| link(other, "")).collect();
            pallets.links.insert(name, links);
        }
        pallets
            .links
            .get_mut("7")
            .unwrap()
            .push(link("key c1", "8'"));
        assert_eq!(pallets.search().find_players("0"), [("1", 48)]);
    }

    #[test]
    fn follows_what_is_on_while_another_switch_is_off() {
        let mut pallets = pallets();
        let is_off = Link {
            source: None,
            condition: None,
        };
        pallets.links = HashMap::from([
            ("without tremulant", vec![is_off]),
            ("route", vec![link("key c1", "8'")]),
            ("pipe", vec![link("route", "without tremulant")]),
        ]);
        assert_eq!(pallets.search().find_players("pipe"), [("1", 48)]);
    }

    #[test]
    fn copes_with_many_routes() {
        let names: Vec<String> = (0..60).map(|layer| layer.to_string()).collect();
        let mut pallets = pallets();
        let both = |to: &'static str| vec![link(to, ""), link(to, "8'")];
        pallets.links.insert("0", both("key c1"));
        let names: &'static [String] = names.leak();
        for pair in names.windows(2) {
            pallets.links.insert(&pair[1], both(&pair[0]));
        }
        assert_eq!(pallets.search().find_players("59"), [("1", 48)]);
    }

    #[test]
    fn knows_both_stops_of_a_switch() {
        let mut pallets = pallets();
        let links = vec![link("key c1", "both"), link("pedal c0", "both")];
        pallets.links = HashMap::from([("pipe", links)]);
        assert_eq!(
            pallets.search().find_players("pipe"),
            [("3", 48), ("4", 36)]
        );
    }

    #[test]
    fn splits_keys_that_play_two_pipes() {
        let lists = split_by_key(&[(37, 25), (36, 36), (36, 43), (36, 36)]);
        assert_eq!(
            lists,
            [
                BTreeMap::from([(36, 36), (37, 25)]),
                BTreeMap::from([(36, 43)])
            ]
        );
    }
}
