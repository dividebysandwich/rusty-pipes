use anyhow::Result;
use midly::{
    Format, Header, MetaMessage, MidiMessage as MidlyMidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    num::*,
};
use std::collections::BTreeMap;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use crate::midi_file::RECORDING_MARK;
use crate::midi_keyboards::MidiSource;
use crate::organ::Organ;
use crate::recordings::create_recording_file;

/// Names the track with the notes of keyboards that are assigned to a manual. They are
/// on the channel of the manual, where the learned controls of other devices may be.
const KEYBOARD_TRACK: &str = "Assigned keyboards";
/// Starts the name of a track that moves a swell box. The ID of the box follows.
const ENCLOSURE_TRACK: &str = "Swell box ";

/// The part of a recording that an event belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecordingTrack {
    Main,
    /// From a keyboard that is assigned to the manual that has the channel
    Keyboards,
    /// From the pedal that is assigned to this swell box
    Enclosure(usize),
}

/// Where an event is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingTarget {
    pub channel: u8,
    pub track: RecordingTrack,
}

/// Finds out where the events of a track come from, if it's one of a recording.
/// The channel is that of each event.
pub fn source_of_track(track: &[TrackEvent]) -> MidiSource {
    let mut source = MidiSource::from(0);
    let Some(TrackEventKind::Meta(MetaMessage::TrackName(name))) = track.first().map(|e| e.kind)
    else {
        return source;
    };
    let name = String::from_utf8_lossy(name);
    source.has_controls = name != KEYBOARD_TRACK;
    source.enclosure = name.strip_prefix(ENCLOSURE_TRACK).map(Arc::from);
    source
}

#[derive(Default)]
struct Track {
    events: Vec<TrackEvent<'static>>,
    last_tick: u64,
}

pub struct MidiRecorder {
    tracks: BTreeMap<RecordingTrack, Track>,
    started: Instant,
    organ_name: String,
    enclosure_ids: Vec<String>,
}

impl MidiRecorder {
    pub fn new(organ: &Organ) -> Self {
        Self {
            tracks: BTreeMap::new(),
            started: Instant::now(),
            organ_name: organ.name.clone(),
            enclosure_ids: organ.enclosures.iter().map(|e| e.id.clone()).collect(),
        }
    }

    pub fn record(&mut self, target: RecordingTarget, status_byte: u8, param1: u8, param2: u8) {
        // 120 BPM = 500,000 micros/beat. 480 ticks/beat. Counted from the start, so that
        // the tracks stay together.
        let tick = self.started.elapsed().as_micros() as u64 * 480 / 500_000;
        let channel = target.channel;

        // midly types require specific wrappers
        let u4_channel = u4::from(channel & 0x0F);
        let u7_p1 = u7::from(param1 & 0x7F);
        let u7_p2 = u7::from(param2 & 0x7F);

        let kind = match status_byte & 0xF0 {
            0x90 => Some(TrackEventKind::Midi {
                channel: u4_channel,
                message: MidlyMidiMessage::NoteOn {
                    key: u7_p1,
                    vel: u7_p2,
                },
            }),
            0x80 => Some(TrackEventKind::Midi {
                channel: u4_channel,
                message: MidlyMidiMessage::NoteOff {
                    key: u7_p1,
                    vel: u7_p2,
                },
            }),
            0xB0 => Some(TrackEventKind::Midi {
                channel: u4_channel,
                message: MidlyMidiMessage::Controller {
                    controller: u7_p1,
                    value: u7_p2,
                },
            }),
            _ => None,
        };

        if let Some(kind) = kind {
            let track = self.tracks.entry(target.track).or_default();
            let delta = tick - track.last_tick;
            track.last_tick = tick;
            track.events.push(TrackEvent {
                delta: u28::from(delta as u32), // Wrap delta time in u28
                kind,
            });
        }
    }

    #[cfg(test)]
    pub fn count_events(&self) -> Vec<(RecordingTrack, usize)> {
        let tracks = self.tracks.iter();
        tracks.map(|(track, t)| (*track, t.events.len())).collect()
    }

    /// The names have to live as long as the file.
    fn list_track_names(&self) -> Vec<String> {
        let name = |track: &RecordingTrack| match track {
            RecordingTrack::Main => String::new(),
            RecordingTrack::Keyboards => KEYBOARD_TRACK.to_string(),
            RecordingTrack::Enclosure(index) => {
                let id = self.enclosure_ids.get(*index).map_or("", |id| id);
                format!("{ENCLOSURE_TRACK}{id}")
            }
        };
        self.tracks.keys().map(name).collect()
    }

    fn to_smf<'a>(&self, names: &'a [String]) -> Smf<'a> {
        let is_plain = self
            .tracks
            .keys()
            .all(|track| *track == RecordingTrack::Main);
        let format = if is_plain {
            Format::SingleTrack
        } else {
            Format::Parallel
        };
        // Wrap timing (480) in u15
        let mut smf = Smf::new(Header::new(format, Timing::Metrical(u15::from(480))));
        for (track, name) in self.tracks.values().zip(names) {
            let name = (!name.is_empty()).then(|| TrackEvent {
                delta: u28::from(0),
                kind: TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())),
            });
            let events = track.events.iter().cloned();
            smf.tracks.push(name.into_iter().chain(events).collect());
        }
        if smf.tracks.is_empty() {
            smf.tracks.push(Vec::new());
        }
        // After the name of the track, which has to come first
        let mark = TrackEvent {
            delta: u28::from(0),
            kind: TrackEventKind::Meta(MetaMessage::Text(RECORDING_MARK)),
        };
        let has_name = names.first().is_some_and(|name| !name.is_empty());
        smf.tracks[0].insert(has_name as usize, mark);
        // Some programs don't read a track without its end
        for track in &mut smf.tracks {
            track.push(TrackEvent {
                delta: u28::from(0),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            });
        }
        smf
    }

    fn is_empty(&self) -> bool {
        let mut events = self.tracks.values().flat_map(|track| &track.events);
        !events.any(|event| match event.kind {
            TrackEventKind::Midi { message, .. } => {
                matches!(message, MidlyMidiMessage::NoteOn { vel, .. } if vel > 0)
            }
            _ => false,
        })
    }

    /// Returns the file, or nothing if no key was pressed.
    pub fn save(&self) -> Result<Option<PathBuf>> {
        if self.is_empty() {
            return Ok(None);
        }
        let (file, recording) = create_recording_file(&self.organ_name, "_virtual.mid")?;
        let mut file = BufWriter::new(file);
        self.to_smf(&self.list_track_names()).write_std(&mut file)?;
        file.flush()?;

        log::info!("Saved MIDI file to {:?}", recording.path());
        Ok(Some(recording.path().to_path_buf()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::Enclosure;

    #[test]
    fn a_recording_without_a_pressed_key_is_empty() {
        let mut recorder = MidiRecorder::new(&Organ::default());
        let target = RecordingTarget {
            channel: 1,
            track: RecordingTrack::Main,
        };
        recorder.record(target, 0xB0, 11, 64);
        recorder.record(target, 0x80, 60, 0);
        recorder.record(target, 0x90, 60, 0);
        assert!(recorder.is_empty());
        assert_eq!(recorder.save().unwrap(), None);
        recorder.record(target, 0x90, 60, 100);
        assert!(!recorder.is_empty());
    }

    #[test]
    fn assigned_keyboards_and_pedals_have_tracks_of_their_own() {
        let mut organ = Organ::default();
        organ.enclosures = ["a", "swell 1"]
            .map(|id| Enclosure {
                id: id.to_string(),
                name: "Swell".to_string(),
                min_level: 0.0,
                ..Default::default()
            })
            .to_vec();
        let mut recorder = MidiRecorder::new(&organ);
        let target = |channel, track| RecordingTarget { channel, track };
        recorder.record(target(1, RecordingTrack::Main), 0x90, 36, 100);
        let names = recorder.list_track_names();
        assert_eq!(recorder.to_smf(&names).header.format, Format::SingleTrack);
        recorder.record(target(1, RecordingTrack::Enclosure(1)), 0xB0, 4, 100);
        recorder.record(target(1, RecordingTrack::Keyboards), 0x90, 60, 100);
        recorder.record(target(1, RecordingTrack::Keyboards), 0x80, 60, 0);

        let names = recorder.list_track_names();
        let smf = recorder.to_smf(&names);
        assert_eq!(smf.header.format, Format::Parallel);
        assert_eq!(
            smf.tracks.iter().map(Vec::len).collect::<Vec<_>>(),
            [3, 4, 3]
        );
        let mut file = Vec::new();
        smf.write_std(&mut file).unwrap();
        let tracks = Smf::parse(&file).unwrap().tracks;
        let sources = tracks.iter().map(|track| source_of_track(track));
        let sources: Vec<_> = sources.map(|s| (s.has_controls, s.enclosure)).collect();
        let swell = Some(Arc::from("swell 1"));
        assert_eq!(sources, [(true, None), (false, None), (true, swell)]);
    }
}
