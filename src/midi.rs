use anyhow::Result;
use midir::{MidiInput, MidiInputPort, MidiOutput, MidiOutputConnection};
use midly::{MetaMessage, MidiMessage as MidlyMidiMessage, Smf, TrackEventKind};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::app::TuiMessage;
use crate::config::{MidiDeviceConfig, MidiMappingMode};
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    if message.len() < 3 {
        return;
    }

    let status = message[0];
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
    let assigned = assigned_inputs.lock().ok().and_then(|inputs| {
        if msg_type == 0xB0 && is_pedal_controller(message[1]) {
            let is_pedal = |p: &PedalInput| p.keyboard == keyboard && p.controller == message[1];
            if let Some((_, index)) = inputs.pedals.iter().find(|(p, _)| is_pedal(p)) {
                return Some((channel, RecordingTrack::Enclosure(*index)));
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
                recorder.record(target, 0x80 | raw_channel, message[1], 0);
            }
            for &target in &targets {
                recorder.record(target, status, message[1], message[2]);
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
    let mut targets = vec![target.recording];
    let mut released = None;
    let Ok(mut held) = held_notes.lock() else {
        return (None, targets);
    };
    match (msg_type, message[1], message[2]) {
        (0x90, note, velocity) if velocity > 0 => {
            let old = held.insert((raw_channel, note), target);
            let old = old.map(|pressed| pressed.recording);
            released = old.filter(|old| *old != target.recording);
        }
        (0x80 | 0x90, note, _) => {
            if let Some(pressed) = held.remove(&(raw_channel, note)) {
                targets = vec![pressed.recording];
            }
        }
        // All Notes Off
        (0xB0, 123, _) => held.retain(|&(channel, _), pressed| {
            if channel == raw_channel && !targets.contains(&pressed.recording) {
                targets.push(pressed.recording);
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

/// Spawns a new thread to play a MIDI file.
pub fn play_midi_file(
    path: PathBuf,
    tui_tx: Sender<TuiMessage>,
    stop_signal: Arc<AtomicBool>,
) -> Result<JoinHandle<()>> {
    // Create a channel for seek commands
    let (seek_tx, seek_rx) = mpsc::channel::<i32>();

    // Send the seek channel back to the main thread so the GUI can use it
    let _ = tui_tx.send(TuiMessage::MidiSeekChannel(seek_tx));

    let handle = thread::spawn(move || {
        // Load and parse the MIDI file
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                let _ = tui_tx.send(TuiMessage::Error(format!("Read fail: {}", e)));
                return;
            }
        };
        let smf = match Smf::parse(&data) {
            Ok(s) => s,
            Err(e) => {
                let _ = tui_tx.send(TuiMessage::Error(format!("Parse fail: {}", e)));
                return;
            }
        };

        let tpqn = match smf.header.timing {
            midly::Timing::Metrical(t) => t.as_int() as f64,
            _ => 480.0,
        };

        // Calculate Total Duration
        let _ = tui_tx.send(TuiMessage::MidiLog("Calculating duration...".into()));
        let total_seconds = get_midi_duration_seconds(&smf);
        let _ = tui_tx.send(TuiMessage::MidiLog(format!(
            "Duration: {:.0}s",
            total_seconds
        )));

        // For restarting playback (rewind/seek)
        let mut start_at_seconds = 0.0;

        loop {
            // Yield
            thread::yield_now();

            // Check stop before starting a loop
            if stop_signal.load(Ordering::Relaxed) {
                break;
            }

            let mut micros_per_quarter = 500_000.0;
            let mut tracks: Vec<_> = smf.tracks.iter().map(|t| t.iter().peekable()).collect();
            let sources: Vec<_> = smf.tracks.iter().map(|t| source_of_track(t)).collect();
            let mut track_next_tick: Vec<u32> = vec![0; tracks.len()];
            let mut global_ticks = 0;
            let mut current_time_seconds = 0.0;

            // Should we play audio?
            // If fast-forwarding to a seek point, we mute NoteOns.
            let mut is_fast_forwarding = start_at_seconds > 0.0;

            // Delay start only if we are at the very beginning
            if start_at_seconds == 0.0 {
                let _ = tui_tx.send(TuiMessage::MidiProgress(0.0, 0, total_seconds as u32));
                thread::sleep(Duration::from_millis(500));
            } else {
                let _ = tui_tx.send(TuiMessage::MidiLog(format!(
                    "Seeking to {:.0}s...",
                    start_at_seconds
                )));
            }

            let mut last_progress_update = Instant::now();

            // Event processing loop
            loop {
                // Yield
                thread::yield_now();

                // Check stop signal
                if stop_signal.load(Ordering::Relaxed) {
                    return;
                }

                // Check Seek Command
                match seek_rx.try_recv() {
                    Ok(skip_sec) => {
                        let new_time = (current_time_seconds + skip_sec as f64).max(0.0);

                        // Prevent endless restart loop if rewinding past 0 while already at 0
                        if new_time == 0.0 && current_time_seconds < 0.5 {
                            // Do nothing, just continue playing
                        } else {
                            start_at_seconds = new_time;
                            // Send "All Notes Off" to clear hanging notes
                            let _ = tui_tx.send(TuiMessage::TuiAllNotesOff);
                            // 0xB0 123 is All Notes Off standard CC, do for channel 0 (visual aid mostly)
                            let _ = tui_tx.send(TuiMessage::MidiChannelNotesOff(0.into()));

                            break; // BREAK inner loop -> Restarts Outer Loop with new `start_at_seconds`
                        }
                    }
                    Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => {}
                }

                // Find next event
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

                // Get the index of the track with the next event
                let idx = match next_track_idx {
                    Some(i) => i,
                    None => {
                        // End of song
                        let _ = tui_tx.send(TuiMessage::MidiLog("Playback finished.".into()));
                        let _ = tui_tx.send(TuiMessage::MidiPlaybackFinished);
                        return; // Exit thread
                    }
                };

                let event = tracks[idx].next().unwrap();
                track_next_tick[idx] = next_event_tick;
                let source = |channel| MidiSource {
                    channel,
                    ..sources[idx].clone()
                };

                let ticks_to_wait = next_event_tick - global_ticks;
                global_ticks = next_event_tick;

                // Time math
                let micros_per_tick = micros_per_quarter / tpqn;
                let delta_seconds = (ticks_to_wait as f64 * micros_per_tick) / 1_000_000.0;

                // If we were fast forwarding, check if we reached the target
                if is_fast_forwarding && (current_time_seconds + delta_seconds) >= start_at_seconds
                {
                    is_fast_forwarding = false;
                    // Adjust current time exactly
                    current_time_seconds = start_at_seconds;
                } else {
                    current_time_seconds += delta_seconds;
                }

                // Sleep logic
                if !is_fast_forwarding && ticks_to_wait > 0 {
                    let wait_micros = (ticks_to_wait as f64 * micros_per_tick) as u64;
                    thread::sleep(Duration::from_micros(wait_micros));
                }

                // Check stop signal again after sleep
                if stop_signal.load(Ordering::Relaxed) {
                    return;
                }

                // Send progress (throttled)
                if last_progress_update.elapsed().as_millis() > 250 {
                    let progress = if total_seconds > 0.0 {
                        current_time_seconds / total_seconds
                    } else {
                        0.0
                    };
                    let _ = tui_tx.send(TuiMessage::MidiProgress(
                        progress as f32,
                        current_time_seconds as u32,
                        total_seconds as u32,
                    ));
                    last_progress_update = Instant::now();
                }

                // Process the MIDI event
                match event.kind {
                    TrackEventKind::Midi { channel, message } => {
                        // If fast-forwarding, we SKIP NoteOn messages to avoid noise bursts,
                        // but we process other events (controllers) if needed.
                        if !is_fast_forwarding {
                            let channel_num = channel.as_int();
                            match message {
                                MidlyMidiMessage::NoteOn { key, vel } => {
                                    let key = key.as_int();
                                    let vel = vel.as_int();
                                    if vel > 0 {
                                        let _ = tui_tx.send(TuiMessage::MidiNoteOn(
                                            key,
                                            vel,
                                            source(channel_num),
                                        ));
                                        let _ = tui_tx.send(TuiMessage::TuiNoteOn(
                                            key,
                                            channel_num,
                                            Instant::now(),
                                        ));
                                    } else {
                                        let _ =
                                            tui_tx.send(TuiMessage::MidiNoteOff(key, source(channel_num)));
                                        let _ = tui_tx.send(TuiMessage::TuiNoteOff(
                                            key,
                                            channel_num,
                                            Instant::now(),
                                        ));
                                    }
                                }
                                MidlyMidiMessage::NoteOff { key, .. } => {
                                    let key = key.as_int();
                                    let _ = tui_tx
                                        .send(TuiMessage::MidiNoteOff(key, source(channel_num)));
                                    let _ = tui_tx.send(TuiMessage::TuiNoteOff(
                                        key,
                                        channel_num,
                                        Instant::now(),
                                    ));
                                }
                                MidlyMidiMessage::Controller { controller, value } => {
                                    if controller.as_int() != 123 {
                                        let _ = tui_tx.send(TuiMessage::MidiControlChange(
                                            controller.as_int(),
                                            value.as_int(),
                                            source(channel_num),
                                        ));
                                    }
                                    // CC #123 is "All Notes Off"
                                    if controller.as_int() == 123 {
                                        let _ = tui_tx
                                            .send(TuiMessage::MidiChannelNotesOff(source(channel_num)));
                                        let _ = tui_tx.send(TuiMessage::TuiAllNotesOff);
                                    }
                                    // TODO: Handle Sustain command (CC #64)
                                }
                                _ => {} // Ignore other MIDI messages
                            }
                        }
                    }
                    TrackEventKind::Meta(MetaMessage::Tempo(micros)) => {
                        micros_per_quarter = micros.as_int() as f64;
                    }
                    _ => {} // Ignore Sysex or other meta events
                }
            } // End Inner Loop
        } // End Outer Loop
    });
    Ok(handle)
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
            let recorded = held.lock().unwrap()[&(0, 60)].recording;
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
        inputs.lock().unwrap().pedals.push((pedal, 1));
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
            (RecordingTrack::Enclosure(1), 1),
        ];
        assert_eq!(counts, expected);
    }
}
