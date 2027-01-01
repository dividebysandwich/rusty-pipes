use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::organ::Organ;

/// How an organ was left, saved per organ and restored when it is loaded again.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct OrganState {
    /// Number of stops of the organ, to notice that its definition has changed.
    pub stop_count: usize,
    pub stops: Vec<SavedStop>,
    pub tremulants: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedStop {
    pub index: usize,
    /// Finds the stop again if the organ definition has changed.
    pub name: String,
    pub channels: BTreeSet<u8>,
}

impl SavedStop {
    /// Returns the current index of the stop. If the organ has changed, only a
    /// unique name is accepted, because several stops can have the same one.
    pub fn find_in(&self, organ: &Organ, saved_stop_count: usize) -> Option<usize> {
        let is_match = |index: &usize| organ.stops[*index].name == self.name;
        if saved_stop_count == organ.stops.len() && self.index < saved_stop_count {
            if is_match(&self.index) {
                return Some(self.index);
            }
        }
        let mut matches = (0..organ.stops.len()).filter(is_match);
        match (matches.next(), matches.next()) {
            (Some(index), None) => Some(index),
            _ => None,
        }
    }
}

impl OrganState {
    pub fn get_file_path(organ_id: &str) -> PathBuf {
        let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")
            .expect("Could not get configuration file path");
        let parent = config_path.parent().expect("Could not get config parent");
        parent.join(format!("{}.state.json", organ_id))
    }

    /// Returns the default state if nothing was saved yet or the file is damaged.
    pub fn load(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }
        fs::read_to_string(path)
            .map_err(anyhow::Error::from)
            .and_then(|json| Ok(serde_json::from_str(&json)?))
            .unwrap_or_else(|e| {
                log::warn!("Could not read the organ state from {:?}: {}", path, e);
                Self::default()
            })
    }

    /// Replaces the file in one step, so that it is never half written.
    fn save(&self, path: &Path) -> Result<()> {
        let temp_path = path.with_extension("json.tmp");
        fs::write(&temp_path, serde_json::to_string_pretty(self)?)?;
        fs::rename(&temp_path, path)?;
        Ok(())
    }
}

/// Starts a thread that saves every state it receives. This keeps disk access
/// away from the threads that handle notes. It ends when the sender is dropped.
pub fn start_organ_state_writer(path: PathBuf) -> Sender<OrganState> {
    let (tx, rx) = mpsc::channel::<OrganState>();
    thread::spawn(move || {
        while let Ok(mut state) = rx.recv() {
            // Only the newest state matters
            while let Ok(newer) = rx.try_recv() {
                state = newer;
            }
            if let Err(e) = state.save(&path) {
                log::error!("Failed to save the organ state to {:?}: {}", path, e);
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::Stop;

    fn organ(stops: &[&str]) -> Organ {
        Organ {
            stops: stops
                .iter()
                .map(|name| Stop {
                    name: name.to_string(),
                    id_str: String::new(),
                    rank_ids: Vec::new(),
                    division_id: String::new(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn saved(index: usize, name: &str) -> SavedStop {
        SavedStop {
            index,
            name: name.to_string(),
            channels: BTreeSet::from([0, 3]),
        }
    }

    #[test]
    fn finds_stops_after_the_organ_has_changed() {
        let organ = organ(&["Principal 8'", "Flute 4'", "Flute 4'"]);
        assert_eq!(saved(0, "Principal 8'").find_in(&organ, 3), Some(0));
        // Two stops with the same name: the index decides, if nothing has changed
        assert_eq!(saved(2, "Flute 4'").find_in(&organ, 3), Some(2));
        assert_eq!(saved(2, "Flute 4'").find_in(&organ, 4), None);
        // Moved, and removed
        assert_eq!(saved(5, "Principal 8'").find_in(&organ, 6), Some(0));
        assert_eq!(saved(0, "Trumpet 8'").find_in(&organ, 3), None);
    }

    #[test]
    fn saves_and_loads_the_state() {
        let dir = std::env::temp_dir().join(format!("rusty-pipes-state-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.state.json");
        assert_eq!(OrganState::load(&path), OrganState::default());

        let state = OrganState {
            stop_count: 3,
            stops: vec![saved(1, "Flute 4'")],
            tremulants: BTreeSet::from(["001".to_string()]),
        };
        state.save(&path).unwrap();
        assert_eq!(OrganState::load(&path), state);

        // Fields that a different version doesn't write are allowed to be missing
        fs::write(&path, r#"{"tremulants": ["002"], "something_new": 1}"#).unwrap();
        assert_eq!(OrganState::load(&path).tremulants.len(), 1);
        fs::write(&path, "{ damaged").unwrap();
        assert_eq!(OrganState::load(&path), OrganState::default());
        fs::remove_dir_all(&dir).unwrap();
    }
}
