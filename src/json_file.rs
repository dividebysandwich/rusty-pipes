use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;

use anyhow::Result;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Replaces the file in one step, so that it is never half written.
pub fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, serde_json::to_string_pretty(value)?)?;
    fs::rename(&temp_path, path)?;
    Ok(())
}

/// A file that can't be read is put aside, because the next one that is saved replaces it.
pub fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let saved = match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => Err(anyhow::Error::from(e)),
        Ok(json) => serde_json::from_slice(&json).map_err(anyhow::Error::from),
    };
    match saved {
        Ok(saved) => Some(saved),
        Err(e) => {
            let aside = path.with_extension("json.unreadable");
            log::error!(
                "Could not read {:?}, renaming it to {:?}: {}",
                path,
                aside,
                e
            );
            if let Err(e) = fs::rename(path, &aside) {
                log::error!("Could not rename {:?}: {}", path, e);
            }
            None
        }
    }
}

/// Starts a thread that saves every value it receives. This keeps disk access
/// away from the threads that handle notes. It ends when the sender is dropped.
pub fn start_writer<T: Serialize + Send + 'static>(path: PathBuf) -> Sender<T> {
    let (tx, rx) = mpsc::channel::<T>();
    thread::spawn(move || {
        while let Ok(mut value) = rx.recv() {
            // Only the newest value matters
            while let Ok(newer) = rx.try_recv() {
                value = newer;
            }
            if let Err(e) = write(&path, &value) {
                log::error!("Failed to save {:?}: {}", path, e);
            }
        }
    });
    tx
}
