use anyhow::Result;
use midir::{MidiInput, MidiInputPort, MidiOutput, MidiOutputConnection};
use midly::{MetaMessage, MidiMessage as MidlyMidiMessage, Smf, TrackEventKind};
use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::app::TuiMessage;
use crate::config::{MidiDeviceConfig, MidiMappingMode};
use crate::midi_file::get_ticks_per_beat;
use crate::midi_keyboards::{
    KeyboardInput, MidiSource, PedalInput, SharedAssignedInputs, is_pedal_controller,
};
use crate::midi_recorder::{MidiRecorder, RecordingTarget, RecordingTrack, source_of_track};

/// Returns a list of all available MIDI input device names.
pub fn get_midi_device_names() -> Result<Vec<String>> {
    let midi_in = MidiInput::new("rusty-pipes-lister")?;
    let mut names = Vec::new();
    for port in midi_in.ports() {
        names.push(midi_in.port_name(&port)?);
    }
    Ok(names)
}

/// Converts a MIDI note number to its name (e.g., 60 -> "C4").
pub fn midi_note_to_name(note: u8) -> String {
    const NOTES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = (note / 12).saturating_sub(1); // MIDI note 0 is C-1
    let note_name = NOTES[(note % 12) as usize];
    format!("{}{}", note_name, octave)
}

/// A key held on a MIDI device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldNote {
    /// The channel after the mapping of the device.
    pub channel: u8,
    pub recording: RecordingTarget,
}

/// The keys currently held on one MIDI device by (channel it sends, note).
pub type HeldNotes = Arc<Mutex<HashMap<(u8, u8), HeldNote>>>;

/// Connects to a specific MIDI port with a specific configuration.
/// `held_notes` always contains the keys that are down on this device.
pub fn connect_to_midi(
    midi_input: MidiInput,
    port: &MidiInputPort,
    device_name: &str,
    tui_tx: &Sender<TuiMessage>,
    config: MidiDeviceConfig,
    shared_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    held_notes: HeldNotes,
    assigned_inputs: SharedAssignedInputs,
) -> Result<midir::MidiInputConnection<()>> {
    let tx_clone = tui_tx.clone();
    let name_clone = device_name.to_string();

    midi_input
        .connect(
            port,
            device_name,
            move |_, message, _| {
                process_live_midi_message(
                    message,
                    &tx_clone,
                    &config,
                    &name_clone,
                    &shared_recorder,
                    &held_notes,
                    &assigned_inputs,
                );
            },
            (),
        )
        .map_err(|e| anyhow::anyhow!("Failed to connect to MIDI device {}: {}", device_name, e))
}

/// Processes raw MIDI bytes, applies channel mapping, and sends events to the App.
fn process_live_midi_message(
    message: &[u8],
    tui_tx: &Sender<TuiMessage>,
    config: &MidiDeviceConfig,
    device_name: &str,
    shared_recorder: &Arc<Mutex<Option<MidiRecorder>>>,
    held_notes: &HeldNotes,
    assigned_inputs: &SharedAssignedInputs,
) {
    let Some(&status) = message.first() else {
        return;
    };
    let is_program = status & 0xF0 == 0xC0;
    if message.len() < if is_program { 2 } else { 3 } {
        return;
    }
    // Ignore system real-time messages (0xF8-0xFF)
    if status >= 0xF8 {
        return;
    }

    if status == 0xF0 {
        let _ = tui_tx.send(TuiMessage::MidiSysEx(message.to_vec()));
        return;
    }

    let raw_channel = status & 0x0F;
    let msg_type = status & 0xF0;

    // --- APPLY MAPPING ---
    let channel = match config.mapping_mode {
        MidiMappingMode::Simple => config.simple_target_channel,
        MidiMappingMode::Complex => {
            // Safety check for array bounds (0-15)
            config
                .complex_mapping
                .get(raw_channel as usize)
                .cloned()
                .unwrap_or(raw_channel)
        }
    };

    let keyboard = KeyboardInput::new(device_name, raw_channel);
    if is_program {
        let source = MidiSource {
            keyboard: Some(keyboard),
            ..channel.into()
        };
        let _ = tui_tx.send(TuiMessage::MidiProgram(message[1], source));
        return;
    }
    let assigned = assigned_inputs.lock().ok().and_then(|inputs| {
        if msg_type == 0xB0 && is_pedal_controller(message[1]) {
            let is_pedal = |p: &PedalInput| p.keyboard == keyboard && p.controller == message[1];
            if let Some((_, id)) = inputs.pedals.iter().find(|(p, _)| is_pedal(p)) {
                return Some((channel, RecordingTrack::Enclosure(Arc::clone(id))));
            }
        }
        let manual = inputs.keyboards.iter().find(|(k, _)| *k == keyboard)?;
        Some((manual.1, RecordingTrack::Keyboards))
    });
    let learns_pedal = assigned_inputs.lock().is_ok_and(|inputs| {
        let until = inputs.learns_pedal_until;
        msg_type == 0xB0
            && is_pedal_controller(message[1])
            && until.is_some_and(|until| Instant::now() < until)
    });
    let (recording_channel, track) = assigned.unwrap_or((channel, RecordingTrack::Main));
    let target = HeldNote {
        channel,
        recording: RecordingTarget {
            channel: recording_channel,
            track,
        },
    };
    let (released, targets) = track_held_notes(held_notes, msg_type, raw_channel, target, message);

    if let Some(mut recorder_guard) = shared_recorder.lock().ok().filter(|_| !learns_pedal) {
        if let Some(recorder) = recorder_guard.as_mut() {
            if let Some(target) = released {
                recorder.record(target.clone(), 0x80 | raw_channel, message[1], 0);
            }
            for target in &targets {
                recorder.record(target.clone(), status, message[1], message[2]);
            }
        }
    }

    let source = MidiSource {
        channel,
        keyboard: Some(keyboard),
        has_controls: true,
        enclosure: None,
    };
    parse_and_send(message, tui_tx, source, targets[0].channel);
}

/// Updates the held keys and returns where the message is recorded. Keys
/// are released where they were pressed on, even if their keyboard was assigned
/// to another manual since. The first value is the target of a key that is pressed again
/// without having been released.
fn track_held_notes(
    held_notes: &HeldNotes,
    msg_type: u8,
    raw_channel: u8,
    target: HeldNote,
    message: &[u8],
) -> (Option<RecordingTarget>, Vec<RecordingTarget>) {
    let mut targets = vec![target.recording.clone()];
    let mut released = None;
    let Ok(mut held) = held_notes.lock() else {
        return (None, targets);
    };
    match (msg_type, message[1], message[2]) {
        (0x90, note, velocity) if velocity > 0 => {
            let old = held.insert((raw_channel, note), target);
            let old = old.map(|pressed| pressed.recording);
            released = old.filter(|old| *old != targets[0]);
        }
        (0x80 | 0x90, note, _) => {
            if let Some(pressed) = held.remove(&(raw_channel, note)) {
                targets = vec![pressed.recording];
            }
        }
        // All Notes Off
        (0xB0, 123, _) => held.retain(|&(channel, _), pressed| {
            if channel == raw_channel && !targets.contains(&pressed.recording) {
                targets.push(pressed.recording.clone());
            }
            channel != raw_channel
        }),
        _ => {}
    }
    (released, targets)
}

/// Parses the message and sends TUI/Audio events. `roll_channel` is where the piano roll
/// shows a note.
fn parse_and_send(
    message: &[u8],
    tui_tx: &Sender<TuiMessage>,
    source: MidiSource,
    roll_channel: u8,
) {
    let channel = source.channel;
    let now = Instant::now();
    let status = message[0];

    match status & 0xF0 {
        0x90 => {
            // Note On
            let note = message[1];
            let velocity = message[2];
            if velocity > 0 {
                let note_name = midi_note_to_name(note);
                let log_msg = format!(
                    "Note On: {} (Ch {}, Vel {})",
                    note_name,
                    channel + 1,
                    velocity
                );
                let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
                let _ = tui_tx.send(TuiMessage::MidiNoteOn(note, velocity, source));
                let _ = tui_tx.send(TuiMessage::TuiNoteOn(note, roll_channel, now));
            } else {
                // Velocity 0 = Note Off
                let note_name = midi_note_to_name(note);
                let log_msg = format!("Note Off: {} (Ch {})", note_name, channel + 1);
                let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
                let _ = tui_tx.send(TuiMessage::MidiNoteOff(note, source));
                let _ = tui_tx.send(TuiMessage::TuiNoteOff(note, roll_channel, now));
            }
        }
        0x80 => {
            // Note Off
            let note = message[1];
            let note_name = midi_note_to_name(note);
            let log_msg = format!("Note Off: {} (Ch {})", note_name, channel + 1);
            let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
            let _ = tui_tx.send(TuiMessage::MidiNoteOff(note, source));
            let _ = tui_tx.send(TuiMessage::TuiNoteOff(note, roll_channel, now));
        }
        0xB0 => {
            // Control Change
            let controller = message[1];
            if controller == 123 {
                // All Notes Off
                let log_msg = format!("All Off (Ch {})", channel + 1);
                let _ = tui_tx.send(TuiMessage::MidiLog(log_msg));
                let _ = tui_tx.send(TuiMessage::MidiChannelNotesOff(source));
                let _ = tui_tx.send(TuiMessage::TuiAllNotesOff);
            } else if message.len() > 2 {
                let _ = tui_tx.send(TuiMessage::MidiControlChange(
                    controller, message[2], source,
                ));
            }
        }
        _ => {}
    }
}

// Helper to scan file for total duration in seconds
pub fn get_midi_duration_seconds(smf: &Smf) -> f64 {
    let mut duration = 0.0;
    let mut micros_per_quarter = 500_000.0;

    let tpqn = match smf.header.timing {
        midly::Timing::Metrical(t) => t.as_int() as f64,
        _ => return 0.0,
    };

    // Estimate duration by dry-running all MIDI events
    let mut tracks: Vec<_> = smf.tracks.iter().map(|t| t.iter().peekable()).collect();
    let mut track_next_tick: Vec<u32> = vec![0; tracks.len()];
    let mut global_ticks = 0;

    loop {
        let mut next_event_tick = u32::MAX;
        let mut next_track_idx = None;

        for (i, track) in tracks.iter_mut().enumerate() {
            if let Some(event) = track.peek() {
                let t = track_next_tick[i] + event.delta.as_int();
                if t < next_event_tick {
                    next_event_tick = t;
                    next_track_idx = Some(i);
                }
            }
        }

        let idx = match next_track_idx {
            Some(i) => i,
            None => break,
        };

        let event = tracks[idx].next().unwrap();
        track_next_tick[idx] = next_event_tick;

        let delta_ticks = next_event_tick - global_ticks;
        global_ticks = next_event_tick;

        if delta_ticks > 0 {
            let micros_per_tick = micros_per_quarter / tpqn;
            duration += (delta_ticks as f64 * micros_per_tick) / 1_000_000.0;
        }

        if let TrackEventKind::Meta(MetaMessage::Tempo(micros)) = event.kind {
            micros_per_quarter = micros.as_int() as f64;
        }
    }
    duration
}

/// Sends the player of a MIDI file to another position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Jump {
    /// What comes after it has this number.
    pub playback: u32,
    pub seconds: u32,
}

/// Spawns a new thread to play a MIDI file. Its messages carry the number of the playback.
/// Dropping the returned sender ends the playback.
pub fn play_midi_file(path: PathBuf, tui_tx: Sender<TuiMessage>, playback: u32) -> Sender<Jump> {
    let (seek_tx, seek_rx) = mpsc::channel::<Jump>();
    thread::spawn(move || {
        let playback = Cell::new(playback);
        let send = |message| {
            let message = Box::new(message);
            let _ = tui_tx.send(TuiMessage::FromMidiFile(playback.get(), message));
        };
        if let Err(e) = run_midi_file(&path, &seek_rx, &playback, &send) {
            send(TuiMessage::Error(format!("MIDI file: {:#}", e)));
        }
        send(TuiMessage::MidiPlaybackFinished);
        // A jump at the last moment has changed the number
        while let Ok(jump) = seek_rx.recv() {
            playback.set(jump.playback);
            send(TuiMessage::MidiPlaybackFinished);
        }
    });
    seek_tx
}

/// Plays until the end of the file, or until the sender of `seek_rx` is gone.
fn run_midi_file(
    path: &Path,
    seek_rx: &Receiver<Jump>,
    playback: &Cell<u32>,
    send: &dyn Fn(TuiMessage),
) -> Result<()> {
    const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

    let data = fs::read(path)?;
    let smf = Smf::parse(&data)?;
    let tpqn = get_ticks_per_beat(&smf)?;
    let sources: Vec<_> = smf.tracks.iter().map(|t| source_of_track(t)).collect();
    let mut start_at = 0.0;

    // Starts again from the beginning of the file for each jump
    'playback: loop {
        let mut micros_per_quarter = 500_000.0;
        let mut tracks: Vec<_> = smf.tracks.iter().map(|t| t.iter().peekable()).collect();
        let mut track_next_tick: Vec<u32> = vec![0; tracks.len()];
        let mut global_ticks = 0;
        let mut event_time = 0.0;
        // When `start_at` is heard. All events count from there, so that no delay adds up.
        let pause = Duration::from_millis(if start_at == 0.0 { 500 } else { 0 });
        let started = Instant::now() + pause;
        let position = || start_at + started.elapsed().as_secs_f64();
        send(TuiMessage::MidiProgress(start_at as u32));
        let mut last_progress = Instant::now();

        loop {
            let next_events = tracks.iter_mut().enumerate().filter_map(|(i, track)| {
                Some((track_next_tick[i] + track.peek()?.delta.as_int(), i))
            });
            let Some((next_tick, idx)) = next_events.min() else {
                send(TuiMessage::MidiLog("Playback finished.".into()));
                return Ok(());
            };
            let Some(event) = tracks[idx].next() else {
                return Ok(());
            };
            track_next_tick[idx] = next_tick;
            let micros_per_tick = micros_per_quarter / tpqn;
            event_time += (next_tick - global_ticks) as f64 * micros_per_tick / 1_000_000.0;
            global_ticks = next_tick;

            // What is before the position of a jump is only counted
            let is_skipped = event_time < start_at;
            if !is_skipped {
                let due = started + Duration::from_secs_f64(event_time - start_at);
                loop {
                    let remaining = due.saturating_duration_since(Instant::now());
                    match seek_rx.recv_timeout(remaining.min(PROGRESS_INTERVAL)) {
                        Ok(jump) => {
                            // Only the last of several quick jumps counts
                            let jump = seek_rx.try_iter().last().unwrap_or(jump);
                            playback.set(jump.playback);
                            start_at = jump.seconds as f64;
                            continue 'playback;
                        }
                        Err(RecvTimeoutError::Disconnected) => return Ok(()),
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    if last_progress.elapsed() >= PROGRESS_INTERVAL {
                        send(TuiMessage::MidiProgress(position() as u32));
                        last_progress = Instant::now();
                    }
                    if Instant::now() >= due {
                        break;
                    }
                }
            }

            match event.kind {
                TrackEventKind::Midi { channel, message } if !is_skipped => {
                    let source = MidiSource {
                        channel: channel.as_int(),
                        ..sources[idx].clone()
                    };
                    send_file_event(message, source, send);
                }
                TrackEventKind::Meta(MetaMessage::Tempo(micros)) => {
                    micros_per_quarter = micros.as_int() as f64;
                }
                _ => {} // Ignore Sysex or other meta events
            }
        }
    }
}

fn send_file_event(message: MidlyMidiMessage, source: MidiSource, send: &dyn Fn(TuiMessage)) {
    let channel = source.channel;
    let now = Instant::now();
    match message {
        MidlyMidiMessage::NoteOn { key, vel } if vel > 0 => {
            send(TuiMessage::MidiNoteOn(key.as_int(), vel.as_int(), source));
            send(TuiMessage::TuiNoteOn(key.as_int(), channel, now));
        }
        MidlyMidiMessage::NoteOn { key, .. } | MidlyMidiMessage::NoteOff { key, .. } => {
            send(TuiMessage::MidiNoteOff(key.as_int(), source));
            send(TuiMessage::TuiNoteOff(key.as_int(), channel, now));
        }
        // All Notes Off
        MidlyMidiMessage::Controller { controller, .. } if controller.as_int() == 123 => {
            send(TuiMessage::MidiChannelNotesOff(source));
            send(TuiMessage::TuiAllNotesOff);
        }
        // TODO: Handle Sustain command (CC #64)
        MidlyMidiMessage::Controller { controller, value } => {
            let (controller, value) = (controller.as_int(), value.as_int());
            send(TuiMessage::MidiControlChange(controller, value, source));
        }
        _ => {} // Ignore other MIDI messages
    }
}

/// Connects to a specific MIDI output port by name.
pub fn connect_midi_out(device_name: &str) -> Result<MidiOutputConnection> {
    let midi_out = MidiOutput::new("rusty-pipes-out")?;
    let mut selected_port = None;
    for port in midi_out.ports() {
        if midi_out.port_name(&port)? == device_name {
            selected_port = Some(port);
            break;
        }
    }

    if let Some(port) = selected_port {
        midi_out
            .connect(&port, "rusty-pipes-out-conn")
            .map_err(|e| {
                anyhow::anyhow!(
                    "Failed to connect to MIDI out device {}: {}",
                    device_name,
                    e
                )
            })
    } else {
        Err(anyhow::anyhow!(
            "MIDI output device not found: {}",
            device_name
        ))
    }
}

/// Sends a Sysex message to update an LCD display.
pub fn send_lcd_sysex(
    conn: &mut MidiOutputConnection,
    display_id: u8,
    color_code: u8,
    line1: &str,
    line2: &str,
) {
    log::info!("LCD {:?}: {} | {}", display_id, line1, line2);

    // defined: F0 7D 01 <ID LSB> <ID MSB> <Color> <32 bytes text> F7

    // Construct 32 bytes of text (pad with spaces)
    let full_text = format!("{:16.16}{:16.16}", line1, line2);
    let text_bytes = full_text.as_bytes();
    // Hauptwerk IDs are 0-based, so subtract 1
    let hauptwerk_display_id = display_id - 1;

    let mut msg = Vec::with_capacity(39);
    msg.push(0xF0);
    msg.push(0x7D);
    msg.push(0x01);
    msg.push(hauptwerk_display_id & 0x7F); // LSB of ID (assuming ID fits in 7 bits, ignoring MSB/Extension logic for simplicity unless user asked for >127)
    msg.push(0x00); // MSB of ID (0 for valid IDs 1-127)
    msg.push(color_code & 0x7F);

    // Ensure we push exactly 32 bytes
    for i in 0..32 {
        if i < text_bytes.len() {
            // ASCII 7-bit only
            msg.push(text_bytes[i] & 0x7F);
        } else {
            msg.push(0x20); // space
        }
    }

    msg.push(0xF7);

    log::debug!("Sending Sysex message: {:?}", msg);

    let _ = conn.send(&msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(channel: u8) -> HeldNote {
        HeldNote {
            channel,
            recording: to(channel),
        }
    }

    fn to(channel: u8) -> RecordingTarget {
        RecordingTarget {
            channel,
            track: if channel > 0 {
                RecordingTrack::Keyboards
            } else {
                RecordingTrack::Main
            },
        }
    }

    /// A note at each of these times (in ms), in a file that is played.
    fn play_notes(
        name: &str,
        times: &[u32],
    ) -> (PathBuf, mpsc::Receiver<TuiMessage>, Sender<Jump>) {
        use midly::num::{u4, u7, u15, u28};
        let path = std::env::temp_dir().join(format!("rp-{}-{name}.mid", std::process::id()));
        let mut last = 0;
        let events = times.iter().enumerate().map(|(i, time)| midly::TrackEvent {
            // 500 ticks per beat of 500 ms
            delta: u28::from(time - std::mem::replace(&mut last, *time)),
            kind: TrackEventKind::Midi {
                channel: u4::from(0),
                message: MidlyMidiMessage::NoteOn {
                    key: u7::from(60 + i as u8),
                    vel: u7::from(100),
                },
            },
        });
        let timing = midly::Timing::Metrical(u15::from(500));
        let mut smf = Smf::new(midly::Header::new(midly::Format::SingleTrack, timing));
        smf.tracks.push(events.collect());
        smf.save(&path).unwrap();
        let (tx, rx) = mpsc::channel();
        let seek_tx = play_midi_file(path.clone(), tx, 7);
        (path, rx, seek_tx)
    }

    /// The next note, or `None` at the end.
    fn next_note(rx: &mpsc::Receiver<TuiMessage>, playback: u32) -> Option<u8> {
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                TuiMessage::FromMidiFile(number, _) if number != playback => {}
                TuiMessage::FromMidiFile(_, message) => match *message {
                    TuiMessage::MidiNoteOn(note, ..) => return Some(note),
                    TuiMessage::MidiPlaybackFinished => return None,
                    _ => {}
                },
                other => panic!("without its number: {:?}", other),
            }
        }
    }

    #[test]
    fn plays_a_midi_file_in_time_and_jumps() {
        let (path, rx, seek_tx) = play_notes("jump", &[0, 200, 60_000, 90_000, 90_100]);
        assert_eq!(next_note(&rx, 7), Some(60));
        let first = Instant::now();
        assert_eq!(next_note(&rx, 7), Some(61));
        let gap = first.elapsed().as_millis();
        assert!((150..1000).contains(&gap), "{gap} ms");

        // Out of a long rest, and only to the last of several positions
        for (playback, seconds) in [(8, 60), (9, 90)] {
            seek_tx.send(Jump { playback, seconds }).unwrap();
        }
        let start = Instant::now();
        let notes: Vec<_> = std::iter::from_fn(|| next_note(&rx, 9)).collect();
        assert_eq!(notes, [63, 64]);
        assert!(start.elapsed() < Duration::from_secs(5));
        // One that came too late for the player doesn't leave it running
        let jump = Jump {
            playback: 10,
            seconds: 0,
        };
        seek_tx.send(jump).unwrap();
        assert_eq!(next_note(&rx, 10), None);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_midi_file_ends_when_nobody_controls_it() {
        let (path, rx, seek_tx) = play_notes("stop", &[0, 60_000]);
        assert_eq!(next_note(&rx, 7), Some(60));
        drop(seek_tx);
        assert_eq!(next_note(&rx, 7), None);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn tracks_the_keys_held_on_a_device() {
        let held = HeldNotes::default();
        let notes = || {
            let mut notes: Vec<_> = held.lock().unwrap().keys().copied().collect();
            notes.sort();
            notes
        };
        let track = |msg_type, channel, data1, data2| {
            let message = [msg_type | channel, data1, data2];
            track_held_notes(&held, msg_type, channel, on(channel), &message);
        };
        track(0x90, 0, 60, 100);
        track(0x90, 1, 60, 100);
        track(0x90, 1, 64, 100);
        track(0x90, 2, 67, 100);
        track(0x80, 0, 60, 0);
        // Velocity 0 is a note off, too
        track(0x90, 2, 67, 0);
        assert_eq!(notes(), [(1, 60), (1, 64)]);
        // Other controllers don't matter, All Notes Off does
        track(0xB0, 1, 11, 0);
        assert_eq!(notes().len(), 2);
        track(0xB0, 1, 123, 0);
        assert!(notes().is_empty());
    }

    #[test]
    fn releases_keys_on_the_channel_they_were_pressed_on() {
        let held = HeldNotes::default();
        let track = |msg_type, target, data1, data2| {
            track_held_notes(&held, msg_type, 0, on(target), &[msg_type, data1, data2])
        };
        assert_eq!(track(0x90, 0, 60, 100), (None, vec![to(0)]));
        assert_eq!(track(0x90, 0, 64, 100), (None, vec![to(0)]));
        assert_eq!(track(0x90, 0, 67, 100), (None, vec![to(0)]));
        // Now the keyboard is assigned to another manual
        assert_eq!(track(0x80, 2, 60, 0), (None, vec![to(0)]));
        assert_eq!(track(0x90, 2, 60, 100), (None, vec![to(2)]));
        assert_eq!(track(0x90, 2, 64, 100), (Some(to(0)), vec![to(2)]));
        assert_eq!(track(0xB0, 2, 123, 0), (None, vec![to(2), to(0)]));
        assert!(held.lock().unwrap().is_empty());
    }

    #[test]
    fn notes_tell_their_keyboard_and_are_recorded_for_its_manual() {
        let piano = KeyboardInput::new("Piano 24:0", 0);
        let inputs = SharedAssignedInputs::default();
        inputs.lock().unwrap().keyboards.push((piano.clone(), 5));
        let play = |device: &str| {
            let (tui_tx, rx) = mpsc::channel();
            let held = HeldNotes::default();
            process_live_midi_message(
                &[0x90, 60, 100],
                &tui_tx,
                &MidiDeviceConfig::default(),
                device,
                &Arc::default(),
                &held,
                &inputs,
            );
            let source = rx.try_iter().find_map(|message| match message {
                TuiMessage::MidiNoteOn(_, _, source) => Some(source),
                _ => None,
            });
            let recorded = held.lock().unwrap()[&(0, 60)].recording.clone();
            (source.unwrap(), recorded)
        };
        let (source, recorded) = play("Piano 24:0");
        assert_eq!((source.channel, recorded), (0, to(5)));
        assert_eq!(source.keyboard, Some(piano));
        assert_eq!(play("Piano 28:0").1, to(0));
    }

    #[test]
    fn assigned_pedals_are_recorded_for_their_swell_box() {
        let keyboard = KeyboardInput::new("Piano 24:0", 0);
        let inputs = SharedAssignedInputs::default();
        let pedal = PedalInput {
            keyboard: keyboard.clone(),
            controller: 4,
        };
        inputs.lock().unwrap().keyboards.push((keyboard, 5));
        inputs
            .lock()
            .unwrap()
            .pedals
            .push((pedal, "swell 1".into()));
        let recorder = Arc::new(Mutex::new(Some(MidiRecorder::new(&Default::default()))));
        let (tui_tx, _rx) = mpsc::channel();
        let play = |message: [u8; 3]| {
            process_live_midi_message(
                &message,
                &tui_tx,
                &MidiDeviceConfig::default(),
                "Piano 24:0",
                &recorder,
                &HeldNotes::default(),
                &inputs,
            );
        };
        play([0xB0, 4, 100]);
        play([0xB0, 11, 100]);
        // A movement that only assigns a pedal isn't music
        let soon = Instant::now() + Duration::from_secs(60);
        inputs.lock().unwrap().learns_pedal_until = Some(soon);
        play([0xB0, 11, 50]);
        play([0x90, 4, 100]);
        let guard = recorder.lock().unwrap();
        // Its other controllers belong to the manual, like the keys
        let counts = guard.as_ref().unwrap().count_events();
        let expected = [
            (RecordingTrack::Keyboards, 2),
            (RecordingTrack::Enclosure("swell 1".into()), 1),
        ];
        assert_eq!(counts, expected);
    }
}
