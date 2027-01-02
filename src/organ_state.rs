use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How an organ was left, saved per organ and restored when it is loaded again.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct OrganState {
    pub tremulants: BTreeSet<String>,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json_file;

    #[test]
    fn saves_and_loads_the_state() {
        let dir = std::env::temp_dir().join(format!("rusty-pipes-state-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.state.json");
        assert_eq!(OrganState::load(&path), OrganState::default());

        let state = OrganState {
            tremulants: BTreeSet::from(["001".to_string()]),
        };
        json_file::write(&path, &state).unwrap();
        assert_eq!(OrganState::load(&path), state);

        // Fields that a different version doesn't write are allowed to be missing
        fs::write(&path, r#"{"tremulants": ["002"], "something_new": 1}"#).unwrap();
        assert_eq!(OrganState::load(&path).tremulants.len(), 1);
        fs::write(&path, "{ damaged").unwrap();
        assert_eq!(OrganState::load(&path), OrganState::default());
        fs::remove_dir_all(&dir).unwrap();
    }
}
