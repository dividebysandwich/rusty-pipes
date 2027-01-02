use serde::Serialize;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use crate::control_learning::LearningState;
use crate::midi_control::{ConsoleTargetKind, Control};
use crate::midi_keyboards::MidiSource;
use crate::recordings::{RecordingFormat, RecordingKind};

/// Change hints broadcast to connected web clients. The server sends a hint
/// and the client refetches the relevant REST endpoint — this avoids having
/// to serialize full state over the wire and keeps the REST API authoritative.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum WsMessage {
    CombinationsChanged,
    /// The pieces, the concerts or the place in the running one.
    ConcertsChanged,
    TremulantsChanged,
    AudioChanged,
    /// Files were added to the reverb folder or removed.
    ReverbsChanged,
    /// The chosen reverb file can't be used, so there is no reverb.
    ReverbFailed {
        reason: String,
    },
    /// A recording couldn't be started, or its file isn't complete.
    RecordingFailed {
        reason: String,
    },
    /// A recording was stopped and is complete. Without a name, nothing was played.
    RecordingDone {
        kind: RecordingKind,
        name: Option<String>,
    },
    /// A recording got another title or was deleted.
    RecordingsChanged,
    /// Another MIDI file was opened, or other manuals play its channels.
    MidiFileChanged,
    /// Whether the MIDI file is played, and where, in seconds.
    MidiFileProgress {
        is_playing: bool,
        position: u32,
        duration: u32,
    },
    /// The keys (MIDI notes) that are held on each manual.
    KeysChanged {
        held: Vec<BTreeSet<u8>>,
    },
    /// Console state changed (stops, couplers, enclosures…).
    ConsoleChanged,
    /// Waiting for a keyboard, a pedal or an event for something on the console has ended
    /// (`Learned` or `Cancelled`). Nothing is sent when it takes too long.
    ConsoleLearning {
        target: ConsoleTargetKind,
        index: usize,
        state: LearningState,
        /// What was learned
        input: Option<String>,
    },
    /// Instructs the web client to reload all state. Pushed by the server
    /// to every newly-connected WebSocket and on every mode change.
    Refetch,
    /// What the MIDI events and keys press
    ControlsChanged,
    /// How far learning an input for a control is
    ControlLearning {
        control: Control,
        state: LearningState,
        input: Option<String>,
        /// What the input is used for already, or why it can't be used
        detail: Option<String>,
    },
    /// Periodic update from the organ-loading thread, mirroring the local
    /// progress bar. Web clients connected to the (single, long-lived)
    /// API server see this and open a loading modal.
    LoadingProgress {
        /// Progress in the 0.0..=1.0 range.
        percent: f32,
        /// Human-readable, already-localized status line (e.g. "Loading
        /// samples into RAM"). The web UI displays this verbatim.
        message: String,
    },
    /// Sent once at the end of an organ load. The web UI uses this as the
    /// authoritative signal to close the loading modal — relying on a
    /// final `LoadingProgress { percent: 1.0 }` is racy because the loader
    /// doesn't guarantee a 100% event before exiting.
    LoadingComplete,
}

/// Snapshot of the most recent organ-loading progress. Lives for the entire
/// program lifetime; the API server's WebSocket handler reads it on every
/// new connection so a freshly-connected client immediately learns whether
/// a load is in flight (and at what percentage).
#[derive(Debug, Clone, Default)]
pub struct LoadingState {
    pub active: bool,
    pub percent: f32,
    pub message: String,
}

/// Messages sent from the TUI and MIDI threads to the Audio thread.
#[derive(Debug)]
pub enum AppMessage {
    /// MIDI Note On event. (key, velocity, index of the stop). Names of stops aren't unique.
    NoteOn(u8, u8, usize),
    /// MIDI Note Off event. (key, index of the stop)
    NoteOff(u8, usize),
    /// A command to stop all currently playing notes.
    AllNotesOff,
    /// Set the reverb impulse response file path, or no reverb.
    SetReverbIr(Option<PathBuf>),
    /// Set the reverb wet/dry mix.
    SetReverbWetDry(f32),
    SetGain(f32),
    SetPolyphony(usize),
    /// Activate or Deactivate a specific Tremulant (ID, Active)
    SetTremulantActive(String, bool),
    /// The pair of outputs for a perspective (index into `Organ::perspectives`, index of the pair).
    SetPerspectivePair(usize, usize),
    /// Plays a short sound on a pair of outputs.
    TestOutputPair(usize),
    /// Gain of an enclosure (index into `Organ::enclosures`), 1.0 = fully open.
    SetEnclosureLevel(usize, f32),
    /// How far an enclosure is open (0.0 to 1.0), for the tone of its pipes.
    SetEnclosurePosition(usize, f32),
    /// How far a slider has moved a control that retunes pipes (index into
    /// `Voicing::pitches`), in steps of the control.
    SetPipePitch(usize, f32),
    /// The same for a control that changes the tone of pipes (index into
    /// `Voicing::tones`): the decibels that their overtones get stronger by.
    SetPipeTone(usize, f32),
    /// Whether pipes wait before they speak, if their organ says how long.
    SetPipeDelays(bool),
    /// How far a valve of the wind is open (index into `WindModel::links`,
    /// 0.0 to 1.0), e.g. that of the blower.
    SetWindValve(usize, f32),
    /// With a number that is reported back with its result
    StartAudioRecording(RecordingFormat, u32),
    StopAudioRecording,
    StartMidiRecording,
    StopMidiRecording,
    /// TUI quit event.
    Quit,
}

#[allow(dead_code)]
#[derive(Debug, PartialEq, Clone)]
pub enum MainLoopAction {
    Continue,
    Exit,
    ReloadOrgan { file: PathBuf },
}

/// Messages sent from other threads (like MIDI) to the TUI thread.
#[derive(Debug, Clone)]
pub enum TuiMessage {
    /// The chosen reverb file can't be used. (path, reason)
    ReverbFailed(PathBuf, String),
    /// An audio recording has ended by itself or was stopped: its number, and the file,
    /// nothing if there was no sound, or why the file isn't complete.
    AudioRecordingDone(u32, Result<Option<PathBuf>, String>),
    /// A MIDI recording was stopped: the file, nothing if no key was pressed, or why it
    /// couldn't be saved.
    MidiRecordingDone(Result<Option<PathBuf>, String>),
    /// A formatted string for the MIDI log.
    MidiLog(String),
    /// An error message to display.
    Error(String),
    /// Triggered whenever a buffer underrun occurs.
    AudioUnderrun,
    ActiveVoicesUpdate(usize),
    CpuLoadUpdate(f32),
    /// Messages for Piano Roll
    TuiNoteOn(u8, u8, Instant),
    TuiNoteOff(u8, u8, Instant),
    TuiAllNotesOff,
    /// --- Midi events to TUI---
    /// (note, velocity, source)
    MidiNoteOn(u8, u8, MidiSource),
    /// (note, source)
    MidiNoteOff(u8, MidiSource),
    /// (source)
    MidiChannelNotesOff(MidiSource),
    /// MIDI devices were connected. (names of all ports, names of the new ones in use)
    MidiPortsChanged(Vec<String>, Vec<String>),
    /// A message of the thread that plays a MIDI file, with the number of the playback.
    /// Those that are still on their way when it is stopped don't count any more.
    FromMidiFile(u32, Box<TuiMessage>),
    MidiPlaybackFinished,
    /// The position in the MIDI file, in seconds.
    MidiProgress(u32),
    MidiSysEx(Vec<u8>),
    /// A continuous controller moved. (controller, value, source)
    MidiControlChange(u8, u8, MidiSource),
    MidiProgram(u8, MidiSource), // Program and source
    ForceClose,
}

/// Holds information about a currently playing note.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ActiveNote {
    /// The MIDI note number of the key.
    pub note: u8,
    /// The pipe (note within the rank) that is sounding for this key.
    pub pipe_note: u8,
    /// When the note-on was received.
    pub start_time: Instant,
    /// Engine frame counter at note-on (used as the clock for offline renders).
    pub start_frame: u64,
    /// The stop this note is playing on.
    pub stop_index: usize,
    /// The rank this note is playing on.
    pub rank_id: String,
    /// The rank is played as the recorded tremulant of another one.
    pub is_alt: bool,
    pub voice_id: u64,
}

pub const PIPES: &str = r"
                   ███                   
        ▐          ███          ▌        
      ▐ ▐          ███          ▌ ▌      
      ▐ ▐      ▐█▋ ███ ▐█▋      ▌ ▌      
    ▐ ▐ ▐      ▐█▋ ███ ▐█▋      ▌ ▌ ▌    
    ▐ ▐ ▐  ▐█▋ ▐█▋ ███ ▐█▋ ▐█▋  ▌ ▌ ▌    
  ▐ ▐ ▐ ▐  ▐█▋ ▐█▋ ███ ▐█▋ ▐█▋  ▌ ▌ ▌ ▌  
  ▐ ▐ ▐ ▐  ▐█▋ ▐█▋ ███ ▐█▋ ▐█▋  ▌ ▌ ▌ ▌  
▐ ▐ ▐ ▐ ▐  ▐▅▋ ▐▄▋ ▐▄▋ ▐▄▋ ▐▄▋  ▌ ▌ ▌ ▌ ▌
▐ ▐ ▐ ▐ ▐   ▀   ▀   █   ▀   ▀   ▌ ▌ ▌ ▌ ▌
▐███████████████████████████████████████▌
                  ▀▀▀▀▀                  ";

pub const LOGO: &str = r"██████╗ ██╗   ██╗███████╗████████╗██╗   ██╗    ██████╗ ██╗██████╗ ███████╗███████╗
██╔══██╗██║   ██║██╔════╝╚══██╔══╝╚██╗ ██╔╝    ██╔══██╗██║██╔══██╗██╔════╝██╔════╝
██████╔╝██║   ██║███████╗   ██║    ╚████╔╝     ██████╔╝██║██████╔╝█████╗  ███████╗
██╔══██╗██║   ██║╚════██║   ██║     ╚██╔╝      ██╔═══╝ ██║██╔═══╝ ██╔══╝  ╚════██║
██║  ██║╚██████╔╝███████║   ██║      ██║       ██║     ██║██║     ███████╗███████║
╚═╝  ╚═╝ ╚═════╝ ╚══════╝   ╚═╝      ╚═╝       ╚═╝     ╚═╝╚═╝     ╚══════╝╚══════╝
";
