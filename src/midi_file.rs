//! MIDI files to play: what is in them, and which manual plays each of their channels.

use anyhow::{Result, ensure};
use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use crate::midi::get_midi_duration_seconds;
use crate::organ::Organ;

/// The manual (index) that plays each channel of a file, or `None` for silence. Channels
/// that aren't listed play the manuals that listen to them.
pub type FileManuals = BTreeMap<u8, Option<usize>>;

/// A channel of a MIDI file that has notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChannel {
    pub channel: u8,
    /// The name of its track, which can be empty.
    pub name: String,
    pub note_count: usize,
    pub lowest_note: u8,
    pub highest_note: u8,
}

/// Marks the files of our own recorder. Their channels are already those of the manuals.
pub const RECORDING_MARK: &[u8] = b"Recorded with Rusty Pipes";

const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug)]
pub struct MidiFileInfo {
    pub channels: Vec<FileChannel>,
    /// Whether it was recorded with this app.
    pub is_recording: bool,
    pub duration_secs: u32,
}

pub fn read_midi_file(path: &Path) -> Result<MidiFileInfo> {
    // Devices and pipes could be read forever
    let metadata = fs::metadata(path)?;
    ensure!(metadata.is_file(), "Not a file");
    ensure!(metadata.len() <= MAX_FILE_BYTES, "The file is too large");
    let data = fs::read(path)?;
    let smf = Smf::parse(&data)?;
    get_ticks_per_beat(&smf)?;
    // Older recordings can only be told by their name
    let has_recording_name = path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with("_virtual.mid"));
    Ok(MidiFileInfo {
        channels: list_file_channels(&smf),
        is_recording: has_recording_name || has_recording_mark(&smf),
        duration_secs: get_midi_duration_seconds(&smf) as u32,
    })
}

pub fn get_ticks_per_beat(smf: &Smf) -> Result<f64> {
    match smf.header.timing {
        Timing::Metrical(ticks) => {
            ensure!(ticks.as_int() > 0, "The file has no time division");
            Ok(ticks.as_int() as f64)
        }
        _ => Ok(480.0),
    }
}

fn has_recording_mark(smf: &Smf) -> bool {
    let mark = TrackEventKind::Meta(MetaMessage::Text(RECORDING_MARK));
    smf.tracks.iter().flatten().any(|event| event.kind == mark)
}

fn list_file_channels(smf: &Smf) -> Vec<FileChannel> {
    let mut channels = BTreeMap::<u8, FileChannel>::new();
    for track in &smf.tracks {
        let name = track.iter().find_map(|event| match event.kind {
            TrackEventKind::Meta(MetaMessage::TrackName(name)) => {
                Some(String::from_utf8_lossy(name).trim().to_string())
            }
            _ => None,
        });
        let used_channels: BTreeSet<u8> = track
            .iter()
            .filter_map(|event| match event.kind {
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOn { .. },
                } => Some(channel.as_int()),
                _ => None,
            })
            .collect();
        // With several channels in one track, its name is the title of the piece
        let name = name
            .filter(|_| used_channels.len() == 1)
            .unwrap_or_default();
        for event in track {
            let TrackEventKind::Midi { channel, message } = event.kind else {
                continue;
            };
            let MidiMessage::NoteOn { key, vel } = message else {
                continue;
            };
            if vel == 0 {
                continue;
            }
            let (channel, note) = (channel.as_int(), key.as_int());
            let entry = channels.entry(channel).or_insert_with(|| FileChannel {
                channel,
                name: name.clone(),
                note_count: 0,
                lowest_note: note,
                highest_note: note,
            });
            entry.note_count += 1;
            entry.lowest_note = entry.lowest_note.min(note);
            entry.highest_note = entry.highest_note.max(note);
        }
    }
    channels.into_values().collect()
}

/// The highest key of a large pedalboard (G4).
const HIGHEST_PEDAL_NOTE: u8 = 67;

fn list_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Suggests a manual for each channel: the one its track is named after, the pedal for the
/// lowest part, and the first manual for everything else.
pub fn suggest_file_manuals(organ: &Organ, channels: &[FileChannel]) -> FileManuals {
    let manuals = &organ.manuals;
    let pedal = manuals.iter().position(|manual| manual.is_pedal);
    let first_manual = manuals.iter().position(|manual| !manual.is_pedal);
    let first_manual = first_manual.or(pedal);
    let find_by_name = |channel: &FileChannel| {
        let words = list_words(&channel.name);
        let is_pedal_word = |word: &String| word.starts_with("ped") || word.starts_with("péd");
        if pedal.is_some() && words.iter().any(is_pedal_word) {
            return pedal;
        }
        let named = manuals.iter().enumerate().filter_map(|(index, manual)| {
            let mut name = list_words(&manual.name);
            // Some organs number their manuals, which a track rarely does
            if name.len() > 1 && name[0].chars().all(char::is_numeric) {
                name.remove(0);
            }
            let is_named = !name.is_empty() && words.windows(name.len()).any(|w| w == name);
            is_named.then_some((name.len(), index))
        });
        named.max().map(|(_, index)| index)
    };

    let mut chosen: FileManuals = channels
        .iter()
        .map(|c| (c.channel, find_by_name(c)))
        .collect();
    let has_pedal = pedal.is_some() && chosen.values().any(|manual| *manual == pedal);
    let lowest = channels
        .iter()
        .min_by_key(|c| (c.lowest_note, c.highest_note));
    // The lower one of two parts is more likely the left hand
    let may_be_pedal =
        |c: &&FileChannel| channels.len() > 2 && !has_pedal && c.highest_note <= HIGHEST_PEDAL_NOTE;
    if let Some(lowest) = lowest.filter(may_be_pedal) {
        // The pedal is often written once more in another octave
        let is_pedal_part = |c: &&FileChannel| {
            c.note_count == lowest.note_count && c.highest_note <= HIGHEST_PEDAL_NOTE
        };
        for part in channels.iter().filter(is_pedal_part) {
            chosen
                .entry(part.channel)
                .and_modify(|manual| *manual = manual.or(pedal));
        }
    }
    for manual in chosen.values_mut() {
        *manual = manual.or(first_manual);
    }
    chosen
}

/// The keys that the file holds, with the manuals they were pressed on. A key has to be
/// released there, even if another manual was chosen in the meantime.
#[derive(Default)]
pub struct HeldFileKeys(HashMap<(u8, u8), Vec<usize>>);

impl HeldFileKeys {
    /// Returns the manuals on which the key has to be released, because it is still held
    /// there and isn't any more.
    pub fn press(&mut self, channel: u8, note: u8, manuals: Vec<usize>) -> Vec<usize> {
        let old = self.0.insert((channel, note), manuals);
        self.list_free(note, old.unwrap_or_default())
    }

    /// Returns the manuals on which the key has to be released, or `None` if the file
    /// doesn't hold it.
    pub fn release(&mut self, channel: u8, note: u8) -> Option<Vec<usize>> {
        let manuals = self.0.remove(&(channel, note))?;
        Some(self.list_free(note, manuals))
    }

    /// The manuals on which no other channel of the file holds the same key.
    fn list_free(&self, note: u8, mut manuals: Vec<usize>) -> Vec<usize> {
        let held = self.0.iter().filter(|((_, other), _)| *other == note);
        let held: BTreeSet<usize> = held.flat_map(|(_, manuals)| manuals).copied().collect();
        manuals.retain(|manual| !held.contains(manual));
        manuals
    }

    /// The held keys (channel, note) of one channel, or all.
    pub fn list(&self, channel: Option<u8>) -> Vec<(u8, u8)> {
        let keys = self.0.keys().copied();
        keys.filter(|(c, _)| channel.is_none_or(|channel| channel == *c))
            .collect()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::Manual;
    use midly::num::{u4, u7, u28};
    use midly::{Format, Header, TrackEvent};

    fn organ() -> Organ {
        let manual = |id: &str, name: &str, is_pedal| Manual {
            id: id.to_string(),
            name: name.to_string(),
            is_pedal,
            ..Default::default()
        };
        Organ {
            manuals: vec![
                manual("0", "1. Pedal", true),
                manual("1", "2. Hauptwerk", false),
                manual("2", "3. Schwellwerk", false),
            ],
            ..Default::default()
        }
    }

    fn part(channel: u8, name: &str, note_count: usize, lowest: u8, highest: u8) -> FileChannel {
        FileChannel {
            channel,
            name: name.to_string(),
            note_count,
            lowest_note: lowest,
            highest_note: highest,
        }
    }

    fn suggest(channels: &[FileChannel]) -> Vec<Option<usize>> {
        let chosen = suggest_file_manuals(&organ(), channels);
        chosen.into_values().collect()
    }

    #[test]
    fn suggests_the_pedal_for_the_lowest_part() {
        let toccata = [
            part(0, "RH:1", 1905, 49, 84),
            part(1, "LH:", 1417, 37, 77),
            part(2, "", 329, 36, 59),
        ];
        assert_eq!(suggest(&toccata), [Some(1), Some(1), Some(0)]);
        let doubled = [
            part(0, "", 629, 54, 83),
            part(2, "", 214, 40, 61),
            part(3, "", 214, 28, 61),
        ];
        assert_eq!(suggest(&doubled), [Some(1), Some(0), Some(0)]);
        assert_eq!(suggest(&[part(4, "", 10, 30, 90)]), [Some(1)]);
    }

    #[test]
    fn suggests_manuals_by_the_name_of_the_track() {
        let named = [
            part(0, "Schwellwerk", 10, 60, 80),
            part(1, "Pedal", 10, 40, 60),
            part(2, "Left", 10, 36, 80),
        ];
        assert_eq!(suggest(&named), [Some(2), Some(0), Some(1)]);
        let numbered = [part(0, "3. Schwellwerk", 10, 60, 80)];
        assert_eq!(suggest(&numbered), [Some(2)]);
    }

    #[test]
    fn suggests_the_pedal_only_for_parts_that_fit_it() {
        let hands = [part(0, "Right", 10, 60, 84), part(1, "Left", 10, 40, 64)];
        assert_eq!(suggest(&hands), [Some(1), Some(1)]);
        let high = [
            part(0, "", 10, 60, 84),
            part(1, "", 10, 50, 80),
            part(2, "", 12, 40, 72),
        ];
        assert_eq!(suggest(&high), [Some(1), Some(1), Some(1)]);
    }

    #[test]
    fn compares_whole_words_of_names() {
        let mut organ = organ();
        organ.manuals[1].name = "Manual I".to_string();
        organ.manuals[2].name = "Manual II".to_string();
        let channels = [
            part(0, "Manual II", 10, 60, 80),
            part(1, "Stopped Flute", 10, 60, 80),
            part(2, "Ped.", 10, 36, 60),
        ];
        let chosen = suggest_file_manuals(&organ, &channels);
        let chosen: Vec<_> = chosen.into_values().collect();
        assert_eq!(chosen, [Some(2), Some(1), Some(0)]);
    }

    #[test]
    fn lists_the_channels_that_have_notes() {
        let note = |channel: u8, key: u8, vel: u8| TrackEvent {
            delta: u28::from(0),
            kind: TrackEventKind::Midi {
                channel: u4::from(channel),
                message: MidiMessage::NoteOn {
                    key: u7::from(key),
                    vel: u7::from(vel),
                },
            },
        };
        let name = |name: &'static str| TrackEvent {
            delta: u28::from(0),
            kind: TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())),
        };
        let mut smf = Smf::new(Header::new(Format::Parallel, Timing::Metrical(480.into())));
        smf.tracks = vec![
            vec![
                name(" Solo "),
                note(3, 60, 90),
                note(3, 60, 0),
                note(3, 72, 90),
            ],
            vec![name("Fugue"), note(0, 50, 90), note(1, 40, 90)],
        ];
        let channels = list_file_channels(&smf);
        assert_eq!(
            channels,
            [
                part(0, "", 1, 50, 50),
                part(1, "", 1, 40, 40),
                part(3, "Solo", 2, 60, 72)
            ]
        );
        assert!(!has_recording_mark(&smf));
        assert_eq!(get_ticks_per_beat(&smf).unwrap(), 480.0);
        smf.header.timing = Timing::Metrical(0.into());
        assert!(get_ticks_per_beat(&smf).is_err());
    }

    #[test]
    fn a_key_stays_down_while_another_channel_holds_it() {
        let mut keys = HeldFileKeys::default();
        assert!(keys.press(0, 60, vec![1]).is_empty());
        assert!(keys.press(1, 60, vec![1, 2]).is_empty());
        assert_eq!(keys.release(1, 60), Some(vec![2]));
        assert_eq!(keys.release(0, 60), Some(vec![1]));
        assert_eq!(keys.release(0, 60), None);

        // Pressed again without having been released, on another manual
        keys.press(0, 62, vec![1]);
        assert_eq!(keys.press(0, 62, vec![2]), [1]);
        assert_eq!(keys.list(Some(0)), [(0, 62)]);
        assert!(keys.list(Some(1)).is_empty());
    }
}
