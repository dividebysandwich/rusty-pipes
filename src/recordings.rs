//! The folder with the MIDI and audio recordings.

use anyhow::{Result, anyhow};
use chrono::{Local, NaiveDateTime, TimeDelta};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

/// The kind of file that the sound is recorded to
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecordingFormat {
    /// 32-bit float
    #[default]
    Wav,
    /// 24 bit, compressed without loss
    Flac,
    /// Vorbis, much smaller but not exactly the same sound
    Ogg,
}

impl RecordingFormat {
    pub const ALL: [Self; 3] = [Self::Wav, Self::Flac, Self::Ogg];

    pub fn name(self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
            Self::Ogg => "OGG",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Ogg => "ogg",
        }
    }
}

pub fn get_recordings_dir() -> Result<PathBuf> {
    let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")?;
    let parent = config_path
        .parent()
        .ok_or_else(|| anyhow!("No config parent dir"))?;
    Ok(parent.join("recordings"))
}

/// An empty file for a new recording. `ending` follows the time in the name.
pub fn create_recording_file(organ_name: &str, ending: &str) -> Result<(File, PathBuf)> {
    let dir = get_recordings_dir()?;
    fs::create_dir_all(&dir)?;
    let organ_name = organ_name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    let now = Local::now().naive_local();
    Ok(create_unused_file(&dir, &organ_name, now, ending)?)
}

/// Moves the time on if there is a recording of the same second, which may still be written.
fn create_unused_file(
    dir: &Path,
    organ_name: &str,
    now: NaiveDateTime,
    ending: &str,
) -> io::Result<(File, PathBuf)> {
    let mut time = now;
    loop {
        let timestamp = time.format("%Y-%m-%d_%H-%M-%S");
        let path = dir.join(format!("{}_{}{}", organ_name, timestamp, ending));
        // Checking first wouldn't be safe, another recording may start at the same time
        match File::create_new(&path) {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => time += TimeDelta::seconds(1),
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_of_the_same_second_get_their_own_files() {
        let dir = std::env::temp_dir().join(format!("rp-names-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let now = "2026-12-31T23:59:59".parse().unwrap();
        let (_, first) = create_unused_file(&dir, "St. Anna", now, ".flac").unwrap();
        assert!(first.ends_with("St. Anna_2026-12-31_23-59-59.flac"));
        let (_, second) = create_unused_file(&dir, "St. Anna", now, ".flac").unwrap();
        assert!(second.ends_with("St. Anna_2027-01-01_00-00-00.flac"));
        assert!(first.exists() && second.exists());
        fs::remove_dir_all(&dir).unwrap();
        assert!(create_unused_file(&dir, "St. Anna", now, ".flac").is_err());
    }
}
