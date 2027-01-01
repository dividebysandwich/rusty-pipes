use anyhow::Result;
use chrono::Local;
use midly::{
    Format, Header, MetaMessage, MidiMessage as MidlyMidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    num::*,
};
use std::fs;
use std::time::Instant;

/// Names the track with the notes of keyboards that are assigned to a manual. They are
/// on the channel of the manual, where the learned controls of other devices may be.
const KEYBOARD_TRACK: &[u8] = b"Assigned keyboards";

/// Whether a track has the notes of keyboards that were assigned to a manual.
pub fn is_keyboard_track(track: &[TrackEvent]) -> bool {
    let name = TrackEventKind::Meta(MetaMessage::TrackName(KEYBOARD_TRACK));
    track.first().is_some_and(|event| event.kind == name)
}

/// Where an event is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingTarget {
    pub channel: u8,
    /// Its keyboard is assigned to the manual that has this channel.
    pub is_assigned: bool,
}

#[derive(Default)]
struct Track {
    events: Vec<TrackEvent<'static>>,
    last_tick: u64,
}

pub struct MidiRecorder {
    main_track: Track,
    keyboard_track: Track,
    started: Instant,
    organ_name: String,
}

impl MidiRecorder {
    pub fn new(organ_name: String) -> Self {
        Self {
            main_track: Track::default(),
            keyboard_track: Track::default(),
            started: Instant::now(),
            organ_name,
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
            let track = if target.is_assigned {
                &mut self.keyboard_track
            } else {
                &mut self.main_track
            };
            let delta = tick - track.last_tick;
            track.last_tick = tick;
            track.events.push(TrackEvent {
                delta: u28::from(delta as u32), // Wrap delta time in u28
                kind,
            });
        }
    }

    fn to_smf(&self) -> Smf<'static> {
        let has_keyboards = !self.keyboard_track.events.is_empty();
        let format = if has_keyboards {
            Format::Parallel
        } else {
            Format::SingleTrack
        };
        // Wrap timing (480) in u15
        let mut smf = Smf::new(Header::new(format, Timing::Metrical(u15::from(480))));
        smf.tracks.push(self.main_track.events.clone());
        if has_keyboards {
            let name = TrackEvent {
                delta: u28::from(0),
                kind: TrackEventKind::Meta(MetaMessage::TrackName(KEYBOARD_TRACK)),
            };
            let events = self.keyboard_track.events.iter().cloned();
            smf.tracks
                .push(std::iter::once(name).chain(events).collect());
        }
        // Some programs don't read a track without its end
        for track in &mut smf.tracks {
            track.push(TrackEvent {
                delta: u28::from(0),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            });
        }
        smf
    }

    pub fn save(&self) -> Result<String> {
        let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")?;
        let parent = config_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("No config parent dir"))?;
        let recording_dir = parent.join("recordings");
        if !recording_dir.exists() {
            fs::create_dir_all(&recording_dir)?;
        }

        let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S");
        let filename = format!("{}_{}_virtual.mid", self.organ_name, timestamp);
        let path = recording_dir.join(&filename);

        self.to_smf().save(&path)?;

        log::info!("Saved MIDI file to {:?}", path);
        Ok(path.to_string_lossy().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigned_keyboards_have_a_track_of_their_own() {
        let mut recorder = MidiRecorder::new("Organ".to_string());
        let target = |channel, is_assigned| RecordingTarget {
            channel,
            is_assigned,
        };
        recorder.record(target(1, false), 0x90, 36, 100);
        assert_eq!(recorder.to_smf().header.format, Format::SingleTrack);
        recorder.record(target(1, true), 0x90, 60, 100);
        recorder.record(target(1, true), 0x80, 60, 0);

        let smf = recorder.to_smf();
        assert_eq!(smf.header.format, Format::Parallel);
        assert_eq!(smf.tracks.iter().map(Vec::len).collect::<Vec<_>>(), [2, 4]);
        let mut file = Vec::new();
        smf.write_std(&mut file).unwrap();
        let tracks = Smf::parse(&file).unwrap().tracks;
        let are_keyboards = tracks.iter().map(|track| is_keyboard_track(track));
        assert_eq!(are_keyboards.collect::<Vec<_>>(), [false, true]);
    }
}
