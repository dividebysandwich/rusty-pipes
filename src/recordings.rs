//! The folder with the MIDI and audio recordings.

use anyhow::{Result, anyhow, ensure};
use chrono::{Local, NaiveDateTime, TimeDelta};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::UNIX_EPOCH;
use utoipa::ToSchema;

use crate::midi::get_midi_duration_seconds;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecordingKind {
    Midi,
    Audio,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Recording {
    /// File name
    pub name: String,
    /// Given by the user
    pub title: Option<String>,
    pub kind: RecordingKind,
    /// In bytes
    pub size: u64,
    /// Seconds since 1970
    pub modified: u64,
    /// In seconds, if the file can be read
    pub duration: Option<u32>,
}

/// The titles of the recordings by file name. The files keep their names, which tell
/// the organ and the time.
#[derive(Debug, Default, Serialize, Deserialize)]
struct RecordingTitles {
    #[serde(default)]
    titles: BTreeMap<String, String>,
}

const MAX_TITLE_CHARS: usize = 100;

/// Prevents that two changes at the same time overwrite each other
static TITLES_LOCK: Mutex<()> = Mutex::new(());

pub fn get_recordings_dir() -> Result<PathBuf> {
    let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")?;
    let parent = config_path
        .parent()
        .ok_or_else(|| anyhow!("No config parent dir"))?;
    Ok(parent.join("recordings"))
}

/// The files that are being written. They aren't listed and can't be changed.
static UNFINISHED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn lock_unfinished() -> MutexGuard<'static, Vec<PathBuf>> {
    UNFINISHED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The path of a recording that is being written, until this is dropped.
pub struct UnfinishedRecording(PathBuf);

impl UnfinishedRecording {
    #[cfg(test)]
    pub fn new(path: &Path) -> Self {
        Self(path.to_path_buf())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for UnfinishedRecording {
    fn drop(&mut self) {
        lock_unfinished().retain(|path| *path != self.0);
    }
}

/// An empty file for a new recording. `ending` follows the time in the name.
pub fn create_recording_file(
    organ_name: &str,
    ending: &str,
) -> Result<(File, UnfinishedRecording)> {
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
) -> io::Result<(File, UnfinishedRecording)> {
    // Locked until the file is known, or it could be listed before
    let mut unfinished = lock_unfinished();
    let mut time = now;
    loop {
        let timestamp = time.format("%Y-%m-%d_%H-%M-%S");
        let path = dir.join(format!("{}_{}{}", organ_name, timestamp, ending));
        // Checking first wouldn't be safe, another recording may start at the same time
        match File::create_new(&path) {
            Ok(file) => {
                unfinished.push(path.clone());
                return Ok((file, UnfinishedRecording(path)));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => time += TimeDelta::seconds(1),
            Err(e) => return Err(e),
        }
    }
}

/// All finished recordings in the folder, the latest first.
pub fn list_recordings(dir: &Path) -> Result<Vec<Recording>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)?.flatten().map(|e| e.path()).collect();
    // Not before, or a file that was created in the meantime would be listed
    let unfinished = lock_unfinished().clone();
    paths.retain(|path| !unfinished.contains(path));
    let mut recordings: Vec<Recording> = paths
        .iter()
        .filter_map(|path| read_recording(path))
        .collect();
    let mut titles = load_titles(dir).unwrap_or_else(|e| {
        log::error!("Could not read the titles of the recordings: {:#}", e);
        RecordingTitles::default()
    });
    for recording in &mut recordings {
        recording.title = titles.titles.remove(&recording.name);
    }
    recordings.sort_by(|a, b| (b.modified, &b.name).cmp(&(a.modified, &a.name)));
    Ok(recordings)
}

/// Finds a recording by its file name, which must not lead out of the folder.
pub fn find_recording(dir: &Path, name: &str) -> Result<PathBuf> {
    let is_plain = Path::new(name).file_name().is_some_and(|n| n == name);
    ensure!(is_plain && !name.contains('\\'), "Not a file name");
    let path = dir.join(name);
    ensure!(
        get_kind(&path).is_some() && path.is_file(),
        "No such recording"
    );
    ensure!(
        !lock_unfinished().contains(&path),
        "The recording is still being written"
    );
    Ok(path)
}

/// Gives a recording a title, or none if it is empty.
pub fn set_recording_title(dir: &Path, name: &str, title: &str) -> Result<()> {
    find_recording(dir, name)?;
    let title: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    change_titles(dir, |titles| {
        if title.is_empty() {
            titles.remove(name);
        } else {
            titles.insert(name.to_string(), title);
        }
    })
}

pub fn delete_recording(dir: &Path, name: &str) -> Result<()> {
    fs::remove_file(find_recording(dir, name)?)?;
    let cleaned = change_titles(dir, |titles| {
        titles.remove(name);
    });
    // The recording is gone, whatever happens to its title
    if let Err(e) = cleaned {
        log::error!("Could not remove the title of {}: {:#}", name, e);
    }
    Ok(())
}

fn change_titles(dir: &Path, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<()> {
    let _guard = TITLES_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut titles = load_titles(dir)?;
    let before = titles.titles.clone();
    change(&mut titles.titles);
    if titles.titles != before {
        // Replaced in one step, or a full disk could cost all titles
        let path = get_titles_path(dir);
        let temp_path = path.with_extension("toml.tmp");
        confy::store_path(&temp_path, &titles)?;
        fs::rename(&temp_path, path)?;
    }
    Ok(())
}

fn load_titles(dir: &Path) -> Result<RecordingTitles> {
    let path = get_titles_path(dir);
    // Reading must not create the file
    if !path.exists() {
        return Ok(RecordingTitles::default());
    }
    Ok(confy::load_path(path)?)
}

fn get_titles_path(dir: &Path) -> PathBuf {
    dir.join("titles.toml")
}

fn get_kind(path: &Path) -> Option<RecordingKind> {
    let extension = path.extension()?.to_ascii_lowercase();
    if extension == "mid" {
        Some(RecordingKind::Midi)
    } else if extension == "wav" || extension == "flac" || extension == "ogg" {
        Some(RecordingKind::Audio)
    } else {
        None
    }
}

/// Length in seconds of a Vorbis file. The last page knows it, also if the recording was cut off.
fn read_ogg_duration(path: &Path) -> Option<u32> {
    /// Longer than the longest page
    const END_LENGTH: u64 = 128 * 1024;
    let mut file = fs::File::open(path).ok()?;
    let mut start = [0; 44];
    file.read_exact(&mut start).ok()?;
    if !start.starts_with(b"OggS") || start[28..35] != *b"\x01vorbis" {
        return None;
    }
    let sample_rate = u32::from_le_bytes(start[40..44].try_into().ok()?);

    let length = file.metadata().ok()?.len();
    let end_start = length.saturating_sub(END_LENGTH);
    file.seek(SeekFrom::Start(end_start)).ok()?;
    let mut end = Vec::new();
    file.read_to_end(&mut end).ok()?;
    let frames = end.windows(14).rev().find_map(|header| {
        let position = i64::from_le_bytes(header[6..14].try_into().ok()?);
        // Negative if no packet ends on the page
        (header.starts_with(b"OggS\0")).then_some(u64::try_from(position).ok()?)
    })?;
    u32::try_from(frames / u64::from(sample_rate.max(1))).ok()
}

/// Length in seconds
fn read_audio_duration(path: &Path) -> Option<u32> {
    let extension = path.extension()?;
    if extension.eq_ignore_ascii_case("ogg") {
        read_ogg_duration(path)
    } else if extension.eq_ignore_ascii_case("flac") {
        let info = flac_codec::metadata::info(path).ok()?;
        // Unknown if the recording was never finished
        let frames = info.total_samples?.get();
        u32::try_from(frames / u64::from(info.sample_rate.max(1))).ok()
    } else {
        let wav = hound::WavReader::open(path).ok()?;
        Some(wav.duration() / wav.spec().sample_rate.max(1))
    }
}

/// Length in seconds
fn read_midi_duration(path: &Path) -> Option<u32> {
    const MAX_BYTES: u64 = 32 * 1024 * 1024;
    let is_small = fs::metadata(path).ok()?.len() <= MAX_BYTES;
    let data = is_small.then(|| fs::read(path).ok())??;
    Some(get_midi_duration_seconds(&midly::Smf::parse(&data).ok()?) as u32)
}

fn read_recording(path: &Path) -> Option<Recording> {
    let kind = get_kind(path)?;
    let metadata = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(Recording {
        name: path.file_name()?.to_string_lossy().into_owned(),
        title: None,
        kind,
        size: metadata.len(),
        modified: modified.as_secs(),
        duration: match kind {
            RecordingKind::Midi => read_midi_duration(path),
            RecordingKind::Audio => read_audio_duration(path),
        },
    })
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
        assert!(first.path().ends_with("St. Anna_2026-12-31_23-59-59.flac"));
        let (_, second) = create_unused_file(&dir, "St. Anna", now, ".flac").unwrap();
        assert!(second.path().ends_with("St. Anna_2027-01-01_00-00-00.flac"));
        assert!(first.path().exists() && second.path().exists());

        // They are only recordings when they are finished
        assert!(list_recordings(&dir).unwrap().is_empty());
        let name = "St. Anna_2027-01-01_00-00-00.flac";
        assert!(delete_recording(&dir, name).is_err());
        drop(second);
        assert_eq!(list_recordings(&dir).unwrap().len(), 1);
        assert!(delete_recording(&dir, name).is_ok());
        fs::remove_dir_all(&dir).unwrap();
        assert!(create_unused_file(&dir, "St. Anna", now, ".flac").is_err());
    }

    #[test]
    fn lists_only_recordings_and_finds_only_those_in_the_folder() {
        let base = std::env::temp_dir().join(format!("rp-recordings-{}", std::process::id()));
        let dir = base.join("recordings");
        assert!(list_recordings(&dir).unwrap().is_empty());
        fs::create_dir_all(&dir).unwrap();
        fs::write(base.join("secret.mid"), "x").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        fs::write(dir.join("broken.mid"), "x").unwrap();
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 100,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut wav = hound::WavWriter::create(dir.join("sound.wav"), spec).unwrap();
        (0..600).for_each(|_| wav.write_sample(0.0f32).unwrap());
        wav.finalize().unwrap();
        let options = flac_codec::encode::Options::default();
        let mut flac = flac_codec::encode::FlacSampleWriter::create(
            dir.join("b.flac"),
            options,
            100,
            24,
            2,
            None,
        )
        .unwrap();
        flac.write(&[0; 800]).unwrap();
        flac.finalize().unwrap();
        fs::write(dir.join("cut.flac"), "fLaC").unwrap();
        let (rate, channels) = (8000.try_into().unwrap(), 2.try_into().unwrap());
        let mut ogg = vorbis_rs::VorbisEncoderBuilder::new(rate, channels, Vec::new()).unwrap();
        let mut ogg = ogg.build().unwrap();
        (0..50).for_each(|_| ogg.encode_audio_block([[0.1f32; 800]; 2]).unwrap());
        fs::write(dir.join("c.ogg"), ogg.finish().unwrap()).unwrap();
        fs::write(dir.join("cut.ogg"), "OggS").unwrap();

        let mut found: Vec<_> = list_recordings(&dir)
            .unwrap()
            .into_iter()
            .map(|r| (r.name, r.kind, r.duration))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            found,
            [
                ("b.flac".to_string(), RecordingKind::Audio, Some(4)),
                ("broken.mid".to_string(), RecordingKind::Midi, None),
                ("c.ogg".to_string(), RecordingKind::Audio, Some(5)),
                ("cut.flac".to_string(), RecordingKind::Audio, None),
                ("cut.ogg".to_string(), RecordingKind::Audio, None),
                ("sound.wav".to_string(), RecordingKind::Audio, Some(3)),
            ]
        );
        assert!(find_recording(&dir, "sound.wav").is_ok());

        let title_of = |name: &str| {
            let mut recordings = list_recordings(&dir).unwrap().into_iter();
            recordings.find(|r| r.name == name).unwrap().title
        };
        assert_eq!(title_of("sound.wav"), None);
        set_recording_title(&dir, "sound.wav", " Präludium \"in Es\" ").unwrap();
        set_recording_title(&dir, "broken.mid", "Other").unwrap();
        assert_eq!(title_of("sound.wav").unwrap(), "Präludium \"in Es\"");
        set_recording_title(&dir, "sound.wav", "  ").unwrap();
        assert_eq!(title_of("sound.wav"), None);
        assert!(set_recording_title(&dir, "gone.wav", "x").is_err());
        // A later file with the same name must not get the old title
        delete_recording(&dir, "broken.mid").unwrap();
        fs::write(dir.join("broken.mid"), "x").unwrap();
        assert_eq!(title_of("broken.mid"), None);
        fs::write(dir.join("titles.toml"), "[[damaged").unwrap();
        fs::write(dir.join("other.wav"), "x").unwrap();
        assert!(delete_recording(&dir, "other.wav").is_ok());
        assert!(!dir.join("other.wav").exists());
        fs::remove_file(dir.join("titles.toml")).unwrap();

        let absolute = base.join("secret.mid").to_string_lossy().into_owned();
        for name in [
            "../secret.mid",
            "notes.txt",
            "gone.wav",
            "",
            "..",
            &absolute,
        ] {
            assert!(find_recording(&dir, name).is_err(), "{name}");
        }
        fs::remove_dir_all(&base).unwrap();
    }
}
