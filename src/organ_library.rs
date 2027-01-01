use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::Mutex;

use anyhow::Result;

use crate::config::{
    MidiEventSpec, OrganLibrary, OrganProfile, load_organ_library, save_organ_library,
};
use crate::organ_cache::get_old_name;

/// Held while the library file is read, changed and written.
static LIBRARY_LOCK: Mutex<()> = Mutex::new(());

impl OrganLibrary {
    /// Finds an organ by its definition file. Names are not unique.
    pub fn find(&self, path: &Path) -> Option<&OrganProfile> {
        self.organs.iter().find(|o| is_same_file(&o.path, path))
    }

    /// Returns the ID of the organ with this definition file. Organs that aren't
    /// in the library yet are added. Those that were removed get their old ID back.
    pub fn register(&mut self, path: &Path) -> String {
        self.add_missing_ids();

        // The library has to work from every directory
        let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let size = fs::metadata(path).map_or(0, |m| m.len());

        if let Some(organ) = find_known(&mut self.organs, path, size) {
            organ.definition_size = size;
            return organ.id.clone();
        }

        let removed = find_known(&mut self.removed, path, size).cloned();
        let organ = if let Some(organ) = removed {
            self.removed.retain(|o| o.id != organ.id);
            OrganProfile {
                definition_size: size,
                ..organ
            }
        } else {
            let name = self.unused_name(path);
            OrganProfile {
                id: self.unused_id(&name),
                name,
                path: path.clone(),
                definition_size: size,
                activation_trigger: None,
            }
        };
        let id = organ.id.clone();
        self.organs.push(organ);
        id
    }

    /// The ID stays reserved, because the saved settings of the organ are kept.
    pub fn remove(&mut self, id: &str) {
        if let Some(index) = self.organs.iter().position(|o| o.id == id) {
            let mut organ = self.organs.remove(index);
            organ.activation_trigger = None;
            self.removed.push(organ);
        }
    }

    pub fn set_trigger(&mut self, id: &str, trigger: Option<MidiEventSpec>) {
        if let Some(organ) = self.organs.iter_mut().find(|o| o.id == id) {
            organ.activation_trigger = trigger;
        }
    }

    fn has_namesake(&self, id: &str, path: &Path) -> bool {
        // Windows and macOS don't distinguish upper and lower case in file names
        let name = get_old_name(path).to_lowercase();
        let mut organs = self.organs.iter().chain(&self.removed);
        organs.any(|o| {
            let is_same = o.id == id || is_same_file(&o.path, path);
            !is_same && get_old_name(&o.path).to_lowercase() == name
        })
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
            |id| self.organs.iter().chain(&self.removed).any(|o| o.id == id),
        )
    }

    fn unused_name(&self, path: &Path) -> String {
        let name = get_file_name(path);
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

fn is_same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Finds the organ with this definition file, also if the file was moved. A
/// missing file alone doesn't prove that, its drive could be unplugged.
fn find_known<'a>(
    organs: &'a mut [OrganProfile],
    path: &Path,
    size: u64,
) -> Option<&'a mut OrganProfile> {
    if let Some(index) = organs.iter().position(|o| is_same_file(&o.path, path)) {
        return Some(&mut organs[index]);
    }
    let mut moved = organs.iter_mut().filter(|o| {
        size > 0
            && o.definition_size == size
            && o.path.file_name() == path.file_name()
            && !o.path.exists()
    });
    // If there are several we can't know which one it was
    let (Some(organ), None) = (moved.next(), moved.next()) else {
        return None;
    };
    log::info!("Organ '{}' was moved to {:?}", organ.name, path);
    organ.path = path.to_path_buf();
    Some(organ)
}

fn get_file_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Unknown Organ".to_string())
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

/// Changes the saved library. It is read again first, so that the desktop,
/// terminal and web UI don't overwrite each other's changes.
pub fn update_organ_library<R>(change: impl FnOnce(&mut OrganLibrary) -> R) -> Result<R> {
    let _lock = LIBRARY_LOCK.lock().unwrap();
    let mut library = load_organ_library()?;
    let before = library.clone();
    library.add_missing_ids();
    let result = change(&mut library);
    if library != before {
        save_organ_library(&library)?;
    }
    Ok(result)
}

/// Makes sure that an organ is in the saved library and returns its ID.
pub fn register_organ(path: &Path) -> String {
    let registered = update_organ_library(|library| library.register(path)).or_else(|e| {
        log::error!("Failed to update the organ library: {}", e);
        // The ID that was saved earlier, if there is one
        let saved = load_organ_library()?.find(path).map(|o| o.id.clone());
        saved.filter(|id| !id.is_empty()).ok_or(e)
    });
    registered.unwrap_or_else(|_| {
        // A normal ID that isn't saved could also be given to another organ
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        format!("{}-{:016x}", make_id(&get_file_name(path)), hasher.finish())
    })
}

/// Whether the library has, or had, another organ whose definition file has the same name.
/// Nothing is returned if the library can't be read.
pub fn has_namesake(organ_id: &str, path: &Path) -> Option<bool> {
    let library = load_organ_library().ok()?;
    Some(library.has_namesake(organ_id, path))
}

#[cfg(test)]
mod tests {
    use super::*;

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
            fs::write(&path, "[Organ]").unwrap();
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

        // Another organ with the same file name, while the first one can't be found
        let other = file("other");
        fs::write(&other, "[Organ] something else").unwrap();
        let mut library = OrganLibrary::default();
        library.register(&file("usb"));
        fs::remove_dir_all(dir.join("usb")).unwrap();
        assert_eq!(library.register(&other), "test-grandorgue");
        assert_eq!(library.organs[0].path, dir.join("usb").join("Test.organ"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_organs_with_the_same_file_name() {
        let mut library = OrganLibrary::default();
        let first = Path::new("/a/Friesach.organ");
        let second = Path::new("/b/friesach.Organ_Hauptwerk_xml");
        let id = library.register(first);
        library.register(Path::new("/a/Friesach (Demo).organ"));
        assert!(!library.has_namesake(&id, first));
        let second_id = library.register(second);
        assert!(library.has_namesake(&id, first) && library.has_namesake(&second_id, second));
        library.remove(&second_id);
        assert!(library.has_namesake(&id, first));

        // Both used the folder "X"
        let mut library = OrganLibrary::default();
        let id = library.register(Path::new("/a/X.Organ_Hauptwerk_xml"));
        library.register(Path::new("/b/X.Organ_Hauptwerk_xml.xml"));
        assert!(library.has_namesake(&id, Path::new("/a/X.Organ_Hauptwerk_xml")));

        // Saved by an older version, without an ID
        let mut library = OrganLibrary::default();
        library.register(first);
        library.organs[0].id.clear();
        assert!(!library.has_namesake(&id, first));
    }

    #[test]
    fn removed_organs_keep_their_id() {
        let mut library = OrganLibrary::default();
        let first = Path::new("/a/Friesach.organ");
        library.register(first);
        library.remove("friesach");
        assert!(library.organs.is_empty());
        // Another organ with the same name must not get the saved settings
        assert_eq!(
            library.register(Path::new("/b/Friesach.organ")),
            "friesach-2"
        );
        assert_eq!(library.register(first), "friesach");
        assert!(library.removed.is_empty());
        assert_eq!(library.organs.len(), 2);
    }
}
