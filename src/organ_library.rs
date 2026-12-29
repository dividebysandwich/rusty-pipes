use std::path::{Path, PathBuf};

use crate::config::{OrganLibrary, OrganProfile, load_organ_library, save_organ_library};

impl OrganLibrary {
    /// Adds an organ with a new, unique ID.
    pub fn add(&mut self, name: String, path: PathBuf) -> &OrganProfile {
        let id = self.unused_id(&name);
        self.organs.push(OrganProfile {
            id,
            name,
            path,
            activation_trigger: None,
        });
        &self.organs[self.organs.len() - 1]
    }

    /// Returns the ID of the organ with this definition file. Organs that aren't
    /// in the library yet are added. An organ is recognised by its path, because
    /// different organs can have the same name.
    pub fn register(&mut self, path: &Path) -> String {
        self.add_missing_ids();

        // The library has to work from every directory
        let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());

        let same_file = |a: &Path, b: &Path| {
            a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
        };
        if let Some(organ) = self.organs.iter().find(|o| same_file(&o.path, path)) {
            return organ.id.clone();
        }

        // The file was moved if it is gone from its old place. If there are
        // several candidates we can't know which one it was.
        let mut moved = self
            .organs
            .iter_mut()
            .filter(|o| o.path.file_name() == path.file_name() && !o.path.exists());
        if let (Some(organ), None) = (moved.next(), moved.next()) {
            log::info!("Organ '{}' was moved to {:?}", organ.name, path);
            organ.path = path.clone();
            return organ.id.clone();
        }

        let name = self.unused_name(path);
        self.add(name, path.clone()).id.clone()
    }

    /// Libraries saved by older versions have no IDs.
    fn add_missing_ids(&mut self) {
        for index in 0..self.organs.len() {
            if self.organs[index].id.is_empty() {
                self.organs[index].id = self.unused_id(&self.organs[index].name);
            }
        }
    }

    fn unused_id(&self, name: &str) -> String {
        let id = make_id(name);
        first_unused(
            &id,
            |i| format!("{}-{}", id, i),
            |id| self.organs.iter().any(|o| o.id == id),
        )
    }

    fn unused_name(&self, path: &Path) -> String {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Unknown Organ".to_string());
        let is_used = |name: &str| self.organs.iter().any(|o| o.name == name);
        if !is_used(&name) {
            return name;
        }
        // Often the same organ in the other format
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        let format = match extension.to_lowercase().as_str() {
            "organ" | "orgue" => "GrandOrgue",
            _ => "Hauptwerk",
        };
        let name = format!("{} ({})", name, format);
        first_unused(&name, |i| format!("{} {}", name, i), is_used)
    }
}

/// Returns the candidate itself, or the first numbered variant that isn't used.
fn first_unused(
    candidate: &str,
    numbered: impl Fn(usize) -> String,
    is_used: impl Fn(&str) -> bool,
) -> String {
    std::iter::once(candidate.to_string())
        .chain((2..).map(numbered))
        .find(|candidate| !is_used(candidate))
        .expect("there is always an unused number")
}

/// Turns a name into an ID that can be used in file names,
/// e.g. "Friesach (GrandOrgue)" into "friesach-grandorgue".
fn make_id(name: &str) -> String {
    let id = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if id.is_empty() {
        "organ".to_string()
    } else {
        id
    }
}

/// Makes sure that an organ is in the saved library and returns its ID.
pub fn register_organ(path: &Path) -> String {
    let mut library = match load_organ_library() {
        Ok(library) => library,
        Err(e) => {
            // Don't replace a library that we can't read
            log::error!("Failed to load organ library: {}", e);
            return OrganLibrary::default().register(path);
        }
    };
    let before = library.clone();
    let id = library.register(path);
    if library != before {
        if let Err(e) = save_organ_library(&library) {
            log::error!("Failed to save organ library: {}", e);
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn names_and_ids(library: &OrganLibrary) -> Vec<(&str, &str)> {
        library
            .organs
            .iter()
            .map(|o| (o.name.as_str(), o.id.as_str()))
            .collect()
    }

    #[test]
    fn makes_ids_for_file_names() {
        assert_eq!(make_id("Friesach (GrandOrgue)"), "friesach-grandorgue");
        assert_eq!(make_id("  Weiß/Orgel: 8' "), "weiß-orgel-8");
        assert_eq!(make_id("..."), "organ");
    }

    #[test]
    fn organs_with_the_same_name_get_different_ids() {
        let mut library = OrganLibrary::default();
        let grandorgue = Path::new("/a/Friesach.organ");
        let hauptwerk = Path::new("/b/Friesach.Organ_Hauptwerk_xml");
        assert_eq!(library.register(grandorgue), "friesach");
        assert_eq!(library.register(hauptwerk), "friesach-hauptwerk");
        assert_eq!(library.register(grandorgue), "friesach");
        assert_eq!(library.register(hauptwerk), "friesach-hauptwerk");
        assert_eq!(
            names_and_ids(&library),
            [
                ("Friesach", "friesach"),
                ("Friesach (Hauptwerk)", "friesach-hauptwerk")
            ]
        );
    }

    #[test]
    fn relative_paths_are_saved_as_absolute_ones() {
        let mut library = OrganLibrary::default();
        assert_eq!(library.register(Path::new("Test.organ")), "test");
        assert!(library.organs[0].path.is_absolute());
        assert_eq!(library.register(Path::new("Test.organ")), "test");
        assert_eq!(library.organs.len(), 1);
    }

    #[test]
    fn older_libraries_get_ids() {
        let mut library: OrganLibrary = serde_json::from_str(
            r#"{"organs": [{"name": "My Organ", "path": "/a/x.organ"},
                           {"name": "My Organ", "path": "/b/y.organ"}]}"#,
        )
        .unwrap();
        assert_eq!(library.register(Path::new("/b/y.organ")), "my-organ-2");
        assert_eq!(library.organs.len(), 2);
    }

    #[test]
    fn moved_organs_are_recognised_if_it_is_clear() {
        let dir = std::env::temp_dir().join(format!("rusty-pipes-library-{}", std::process::id()));
        let file = |folder: &str| {
            fs::create_dir_all(dir.join(folder)).unwrap();
            let path = dir.join(folder).join("Test.organ");
            fs::write(&path, "").unwrap();
            path
        };
        let mut library = OrganLibrary::default();
        let (a, b) = (file("a"), file("b"));
        assert_eq!(library.register(&a), "test");
        // The first file still exists, so this is another organ
        assert_eq!(library.register(&b), "test-grandorgue");

        fs::remove_file(&a).unwrap();
        let c = file("c");
        assert_eq!(library.register(&c), "test");
        assert_eq!(library.organs[0].path, c);

        // Both are gone: could be either of them
        fs::remove_file(&b).unwrap();
        fs::remove_file(&c).unwrap();
        assert_eq!(library.register(&file("d")), "test-grandorgue-2");
        fs::remove_dir_all(&dir).unwrap();
    }
}
