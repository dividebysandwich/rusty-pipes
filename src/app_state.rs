use crate::{
    app::{AppMessage, TuiMessage, WsMessage},
    combinations::{
        CombinationButton, CombinationItem, Combinations, CombinationsView, DivisionalsView, FUNCTION_KEY_COUNT, MAX_BUTTONS,
        MAX_NUMBER, SavedCombination, TypedNumber,
    },
    concerts::{Concerts, Place},
    config::{LcdDisplayConfig, MidiDeviceConfig, MidiEventSpec, update_settings_later},
    control_learning::{ControlLearning, ControllerButtons, LearningState},
    input::KeyboardLayout,
    json_file,
    midi::{self, Jump},
    midi_control::{ConsoleTargetKind, Control, ControlAction, MidiControlMap},
    midi_file::{FileChannel, FileManuals, HeldFileKeys, MidiFileInfo, suggest_file_manuals},
    midi_keyboards::{
        KeyboardInput, MidiSource, PedalInput, SharedAssignedInputs, is_button_controller,
        is_pedal_controller, sync_ports,
    },
    midi_recorder::MidiRecorder,
    organ::{Organ, Tremulant},
    console_graphics::PanelState,
    console_state::{
        ConsoleAction, ConsoleSettings, ConsoleState, ConsoleView, LearnView, Registration,
        SavedRegistration,
    },
    organ::ConsoleElement,
    organ_state::OrganState,
    recordings::{RecordingFormat, RecordingKind},
    organ_switches::{set_member, turn_on},
};

use tokio::sync::{broadcast, watch};

use anyhow::{Context, Result, ensure};
use midir::{MidiInput, MidiInputConnection, MidiInputPort, MidiOutputConnection};
use rust_i18n::t;
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Mutex, mpsc::Sender},
    thread,
    time::{Duration, Instant},
};

// --- Shared Constants & Types ---

pub const MIDI_LOG_CAPACITY: usize = 10; // Max log lines

/// How the settings name a MIDI file.
fn get_file_key(path: &Path) -> String {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    path.to_string_lossy().into_owned()
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayedNote {
    pub note: u8,
    pub channel: u8,
    pub start_time: Instant,
    pub end_time: Option<Instant>, // None if still playing
}

// --- Shared MIDI Connection Logic ---

/// Creates a MIDI connection using the specified input and port.
/// This function consumes the `MidiInput` to create the connection.
pub fn connect_to_midi(
    midi_input: MidiInput, // Takes ownership
    port: &MidiInputPort,
    port_name: &str,
    tui_tx: &Sender<TuiMessage>,
    config: MidiDeviceConfig, // New Argument
    shared_midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    held_notes: midi::HeldNotes,
    assigned_inputs: SharedAssignedInputs,
) -> Result<MidiInputConnection<()>> {
    // We delegate to the logic in midi.rs, which sets up the callback
    // with the specific channel mapping rules found in `config`.
    midi::connect_to_midi(
        midi_input,
        port,
        port_name,
        tui_tx,
        config,
        shared_midi_recorder,
        held_notes,
        assigned_inputs,
    )
}

// --- Shared State Struct ---

/// The keys (MIDI notes) that are held on each manual, for the web clients.
pub type HeldKeysSender = Arc<watch::Sender<Vec<BTreeSet<u8>>>>;

/// Holds the shared state for both TUI and GUI.
pub struct AppState {
    pub organ: Arc<Organ>,
    pub midi_log: VecDeque<String>,
    pub error_msg: Option<String>,
    // Currently active notes, mapping midi note -> PlayedNote instance
    pub currently_playing_notes: HashMap<u8, PlayedNote>,
    // Stores active notes keyed by (Channel, Note) to support multi-manual play without collision.
    pub active_midi_notes: HashMap<(u8, u8), PlayedNote>,
    // Notes that have finished playing, but are still within the display window
    pub finished_notes_display: VecDeque<PlayedNote>,
    // Time parameters for the scrolling window
    pub piano_roll_display_duration: Duration,
    pub combinations: Combinations,
    combinations_tx: Sender<Combinations>,
    pub concerts: Concerts,
    concerts_tx: Sender<Concerts>,
    midi_control_map_tx: Sender<MidiControlMap>,
    /// The number that was called or saved last
    pub current_combination: Option<u16>,
    /// The registration when that happened, to notice changes
    called_registration: Option<SavedCombination>,
    /// The divisional of each manual (by its ID) that was called or saved last, and how the manual
    /// was then.
    pub current_divisionals: HashMap<String, (u8, SavedCombination)>,
    typed_number: TypedNumber,
    pub gain: f32,
    pub polyphony: usize,
    pub last_underrun: Option<Instant>, // Store when the last buffer underrun occurred
    pub active_voice_count: usize,
    pub cpu_load: f32,
    pub keyboard_layout: KeyboardLayout,
    pub octave_offset: i8, // Octave offset for computer keyboard input
    pub reverb_mix: f32,
    pub reverb_file: Option<PathBuf>,
    /// What the player chose, also if the file can't be used right now.
    pub reverb_choice: Option<PathBuf>,
    /// Set of currently active tremulant IDs
    pub active_tremulants: BTreeSet<String>,
    pub is_recording_midi: bool,
    pub is_recording_audio: bool,
    /// When the recordings that are running were started.
    midi_recording_since: Option<Instant>,
    audio_recording_since: Option<Instant>,
    /// Of the latest audio recording
    audio_recording_number: u32,
    /// Of the next audio recording, or of the one that runs
    pub recording_format: RecordingFormat,
    pub midi_control_map: MidiControlMap,
    // Stores the last raw midi event received and when, used by the Learn UI
    pub last_midi_event_received: Option<(MidiEventSpec, Instant)>,
    pub midi_file_path: Option<PathBuf>,
    pub midi_file_channels: Vec<FileChannel>,
    /// Whether the channels of the file are those of the manuals.
    pub is_midi_file_recording: bool,
    /// The manuals chosen or suggested for the channels of the MIDI file.
    pub midi_file_manuals: FileManuals,
    held_file_keys: HeldFileKeys,
    /// Changes with each start, stop and jump, to tell apart what the player has sent before.
    midi_playback: u32,
    pub midi_current_time_secs: u32,
    pub midi_total_time_secs: u32,

    // LCD Helpers
    pub last_recalled_preset_name: String,
    pub last_stop_change_name: String,

    /// Sends the player of the MIDI file to a position in seconds. It stops without this.
    midi_seek_tx: Option<Sender<Jump>>,
    pub last_sysex: Option<Vec<u8>>, // Kept for legacy compatibility if needed, but MidiEventSpec::SysEx covers this

    // LCD / MIDI Out
    /// Open outputs with the name of their device
    pub midi_out: Vec<(String, MidiOutputConnection)>,
    pub lcd_displays: Vec<LcdDisplayConfig>,

    /// Broadcast channel used to push state-change hints to connected web
    /// clients. None when no API server is running.
    pub ws_broadcaster: Option<broadcast::Sender<WsMessage>>,
    /// Tells the web clients which keys are held on each manual.
    held_keys_tx: Option<HeldKeysSender>,

    /// Shows the graphical console instead of the lists.
    pub console_graphical: bool,
    /// The graphical console has a window of its own.
    pub console_window: bool,
    pub console: ConsoleState,
    /// What the engine was last told about the pitches and tones that sliders
    /// of the console set, and about the delays of the pipes.
    sent_voicing: (Vec<f32>, Vec<f32>, bool),
    /// The same for the valves of the wind, by their index.
    sent_valves: HashMap<usize, f32>,
    /// When time last passed for the console, while something on it is on its way.
    console_moved_at: Option<Instant>,
    /// True while something on the console is on its way, like a switch that
    /// follows another after a delay. `advance_console` then has to be called
    /// every few milliseconds.
    pub console_is_moving: Arc<AtomicBool>,
    /// Where the console settings of this organ are kept (None: not saved).
    console_settings_path: Option<PathBuf>,
    /// Manual the computer keyboard plays.
    pub keyboard_manual: usize,
    /// Definition file of the loaded organ (used to reload it).
    pub organ_file: PathBuf,
    pub control_learning: Option<ControlLearning>,
    controller_buttons: ControllerButtons,
    /// MIDI learn of the console waiting for its event.
    console_learn: Option<ConsoleLearn>,
    pub assigned_inputs: SharedAssignedInputs,

    /// ID of the organ in the library
    pub organ_id: String,
    /// Saves the registration in the background
    organ_state_tx: Sender<OrganState>,
}

fn format_mm_ss(total_seconds: u32) -> String {
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{:02}:{:02}", minutes, seconds)
}

/// A MIDI learn request of the console.
struct ConsoleLearn {
    target: ConsoleTargetKind,
    index: usize,
    enable: bool,
    name: String,
    started: Instant,
    /// What a waiting swell box has received so far, with the first value of each.
    moved_controllers: Vec<(PedalInput, u8)>,
}

/// How long a learn request waits for a MIDI event.
const CONSOLE_LEARN_TIMEOUT: Duration = Duration::from_secs(20);

impl AppState {
    pub fn new(
        organ: Arc<Organ>,
        organ_id: &str,
        gain: f32,
        polyphony: usize,
        keyboard_layout: KeyboardLayout,
    ) -> Result<Self> {
        let midi_control_map = MidiControlMap::load(organ_id, &organ.name);
        let organ_state_tx = json_file::start_writer(OrganState::get_file_path(organ_id));
        let console_settings_path = ConsoleSettings::file_path(organ_id);
        let console_settings = ConsoleSettings::load(&console_settings_path);
        let combinations = Combinations::load(organ_id, &organ.name, &console_settings.captured);
        let combinations_tx = json_file::start_writer(Combinations::get_file_path(organ_id));
        let concerts_path = Concerts::get_file_path(organ_id);
        let concerts = json_file::read(&concerts_path).unwrap_or_default();
        let concerts_tx = json_file::start_writer(concerts_path);
        let midi_control_map_tx =
            json_file::start_writer(MidiControlMap::get_file_path(organ_id));
        let layout = &console_settings.layout;
        let has_additions = !layout.added_manuals.is_empty()
            || !layout.added_pedals.is_empty()
            || !layout.changed_crescendos.is_empty();
        let organ = match has_additions {
            false => organ,
            true => Arc::new(organ.with_additions(layout)),
        };
        let console = ConsoleState::new(&organ, &console_settings);
        let keyboard_manual = organ.manuals.iter().position(|m| !m.is_pedal).unwrap_or(0);
        let mut midi_log = VecDeque::with_capacity(MIDI_LOG_CAPACITY);
        // Initialize with empty lines
        for _ in 0..MIDI_LOG_CAPACITY - 1 {
            midi_log.push_back("".to_string());
        }

        let state = Self {
            organ,
            midi_log,
            error_msg: None,
            currently_playing_notes: HashMap::new(),
            active_midi_notes: HashMap::new(),
            finished_notes_display: VecDeque::new(),
            piano_roll_display_duration: Duration::from_secs(1), // Show 1 second of history
            combinations,
            combinations_tx,
            concerts,
            concerts_tx,
            midi_control_map_tx,
            current_combination: None,
            called_registration: None,
            current_divisionals: HashMap::new(),
            typed_number: TypedNumber::default(),
            gain,
            polyphony,
            last_underrun: None,
            active_voice_count: 0,
            cpu_load: 0.0,
            keyboard_layout,
            octave_offset: 0,
            reverb_mix: 0.0,
            reverb_file: None,
            reverb_choice: None,
            active_tremulants: BTreeSet::new(),
            is_recording_midi: false,
            is_recording_audio: false,
            midi_recording_since: None,
            audio_recording_since: None,
            audio_recording_number: 0,
            recording_format: RecordingFormat::default(),
            midi_control_map,
            last_midi_event_received: None,
            sent_voicing: Default::default(),
            sent_valves: HashMap::new(),
            console_moved_at: None,
            console_is_moving: Arc::new(AtomicBool::new(false)),
            midi_file_path: None,
            midi_file_channels: Vec::new(),
            is_midi_file_recording: false,
            midi_file_manuals: FileManuals::new(),
            held_file_keys: HeldFileKeys::default(),
            midi_playback: 0,
            midi_current_time_secs: 0,
            midi_total_time_secs: 0,
            last_recalled_preset_name: "None".to_string(),
            last_stop_change_name: "None".to_string(),
            midi_seek_tx: None,
            last_sysex: None,
            midi_out: Vec::new(),
            lcd_displays: Vec::new(),
            ws_broadcaster: None,
            held_keys_tx: None,
            console_graphical: console_settings.graphical,
            console_window: console_settings.separate_window,
            console,
            console_settings_path: Some(console_settings_path),
            keyboard_manual,
            organ_file: PathBuf::new(),
            control_learning: None,
            controller_buttons: ControllerButtons::default(),
            console_learn: None,
            assigned_inputs: SharedAssignedInputs::default(),
            organ_id: organ_id.to_string(),
            organ_state_tx,
        };
        state.update_assigned_inputs();
        Ok(state)
    }

    /// Switches the stops and tremulants on that were on when this organ was last used.
    pub fn restore_organ_state(&mut self, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let saved = OrganState::load(&OrganState::get_file_path(&self.organ_id));
        for id in saved.tremulants {
            let Some(tremulant) = self.organ.tremulants.get(&id) else {
                continue;
            };
            let follows = tremulant.follows.is_some();
            if follows && !self.console.has_saved_switches {
                let organ = Arc::clone(&self.organ);
                self.console.turn_on_tremulant(&organ, &id);
            }
            // Otherwise the switches of the console decide
            if !follows {
                self.switch_tremulant(id, true, audio_tx);
            }
        }
        self.follow_switches(audio_tx);
        Ok(())
    }

    /// Has to be called after every change of the tremulants.
    fn save_organ_state(&self) {
        let _ = self.organ_state_tx.send(OrganState {
            tremulants: self.active_tremulants.clone(),
        });
    }

    /// Push a hint to every connected web client. No-op if no broadcaster is
    /// installed. `send` returns Err only when there are no subscribers,
    /// which is fine — the message is simply discarded.
    pub fn ws_broadcast(&self, msg: WsMessage) {
        if let Some(tx) = &self.ws_broadcaster {
            let _ = tx.send(msg);
        }
    }

    // Helper to calculate the actual MIDI note
    pub fn get_keyboard_midi_note(&self, semitone: u8) -> u8 {
        // Base C3 = 48
        (48 + (self.octave_offset as i32 * 12)) as u8 + semitone
    }

    pub fn persist_settings(&self) {
        // Callers typically hold the AppState mutex while invoking this; doing disk I/O
        // synchronously here would block the audio thread, REST handlers, and the UI.
        let gain = self.gain;
        let polyphony = self.polyphony;
        let reverb_mix = self.reverb_mix;
        let lcd_displays = self.lcd_displays.clone();

        update_settings_later(move |settings| {
            settings.gain = gain;
            settings.polyphony = polyphony;
            settings.reverb_mix = reverb_mix;
            settings.lcd_displays = lcd_displays;
        });
    }

    /// Starts or stops recording the sound.
    pub fn set_audio_recording(&mut self, active: bool, audio_tx: &Sender<AppMessage>) {
        if active == self.is_recording_audio {
            return;
        }
        let message = if active {
            self.audio_recording_number += 1;
            AppMessage::StartAudioRecording(self.recording_format, self.audio_recording_number)
        } else {
            AppMessage::StopAudioRecording
        };
        self.is_recording_audio = self.send_recording_message(message, audio_tx) && active;
        self.recording_changed();
    }

    /// Starts or stops recording what is played.
    pub fn set_midi_recording(&mut self, active: bool, audio_tx: &Sender<AppMessage>) {
        if active == self.is_recording_midi {
            return;
        }
        let message = if active {
            AppMessage::StartMidiRecording
        } else {
            AppMessage::StopMidiRecording
        };
        self.is_recording_midi = self.send_recording_message(message, audio_tx) && active;
        self.recording_changed();
    }

    fn recording_changed(&mut self) {
        let since = |old: Option<Instant>| Some(old.unwrap_or_else(Instant::now));
        let (midi, audio) = (self.midi_recording_since, self.audio_recording_since);
        self.midi_recording_since = since(midi).filter(|_| self.is_recording_midi);
        self.audio_recording_since = since(audio).filter(|_| self.is_recording_audio);
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    /// When the first one of the recordings that are running was started.
    pub fn recording_since(&self) -> Option<Instant> {
        let started = [self.midi_recording_since, self.audio_recording_since];
        started.into_iter().flatten().min()
    }

    fn send_recording_message(&mut self, message: AppMessage, tx: &Sender<AppMessage>) -> bool {
        let is_sent = tx.send(message).is_ok();
        if !is_sent {
            log::error!("Can't record, the audio engine has stopped");
            self.report_failed_recording("The audio engine has stopped".to_string());
        }
        is_sent
    }

    /// Chooses the kind of file for the next audio recording and remembers it.
    pub fn set_recording_format(&mut self, format: RecordingFormat) -> Result<()> {
        ensure!(!self.is_recording_audio, "A recording is running");
        self.recording_format = format;
        update_settings_later(move |settings| settings.recording_format = format);
        self.ws_broadcast(WsMessage::AudioChanged);
        Ok(())
    }

    fn report_recording(&mut self, kind: RecordingKind, result: Result<Option<PathBuf>, String>) {
        let path = match result {
            Ok(path) => path,
            Err(reason) => return self.report_failed_recording(reason),
        };
        self.add_midi_log(match &path {
            Some(path) => format!("Saved: {}", path.display()),
            None => "Nothing was played, no recording saved".to_string(),
        });
        let name = path.as_deref().and_then(Path::file_name);
        let name = name.map(|name| name.to_string_lossy().into_owned());
        self.ws_broadcast(WsMessage::RecordingDone { kind, name });
    }

    /// Whether this is the open MIDI file.
    pub fn is_midi_file(&self, path: &Path) -> bool {
        let open = self.midi_file_path.as_ref().and_then(|p| p.canonicalize().ok());
        open.is_some() && open == path.canonicalize().ok()
    }

    pub fn is_midi_file_playing(&self) -> bool {
        self.midi_seek_tx.is_some()
    }

    /// Chooses the MIDI file to play and the manuals for its channels: those of the last
    /// time, or else a suggestion.
    pub fn open_midi_file(
        &mut self,
        path: PathBuf,
        info: MidiFileInfo,
        audio_tx: &Sender<AppMessage>,
    ) {
        self.stop_midi_file(audio_tx);
        // The channels of a recording are already those of the manuals
        self.midi_file_manuals = if info.is_recording {
            FileManuals::new()
        } else {
            suggest_file_manuals(&self.organ, &info.channels)
        };
        let saved = self.console.midi_files.get(&get_file_key(&path));
        for (channel, id) in saved.into_iter().flatten() {
            let manual = self
                .organ
                .manuals
                .iter()
                .position(|m| Some(&m.id) == id.as_ref());
            // The organ may have got other manuals since
            if manual.is_some() || id.is_none() {
                self.midi_file_manuals.insert(*channel, manual);
            }
        }
        self.midi_file_channels = info.channels;
        self.is_midi_file_recording = info.is_recording;
        self.midi_total_time_secs = info.duration_secs;
        self.midi_file_path = Some(path);
        self.ws_broadcast(WsMessage::MidiFileChanged);
    }

    /// Plays the open MIDI file from its beginning.
    pub fn play_midi_file(&mut self, tui_tx: &Sender<TuiMessage>) -> Result<()> {
        if self.is_midi_file_playing() {
            return Ok(());
        }
        let path = self.midi_file_path.clone();
        let path = path.context("No MIDI file is open")?;
        self.midi_playback += 1;
        let seek_tx = midi::play_midi_file(path, tui_tx.clone(), self.midi_playback);
        self.midi_seek_tx = Some(seek_tx);
        self.set_midi_file_position(0);
        Ok(())
    }

    /// Stops playing. What the player has sent but wasn't heard yet no longer counts.
    pub fn stop_midi_file(&mut self, audio_tx: &Sender<AppMessage>) {
        if self.midi_seek_tx.take().is_none() {
            return;
        }
        self.midi_playback += 1;
        self.release_file_keys(None, audio_tx);
        self.handle_tui_all_notes_off();
        self.set_midi_file_position(0);
    }

    pub fn close_midi_file(&mut self, audio_tx: &Sender<AppMessage>) {
        self.stop_midi_file(audio_tx);
        self.midi_file_path = None;
        self.midi_file_channels.clear();
        self.midi_file_manuals.clear();
        self.midi_total_time_secs = 0;
        self.ws_broadcast(WsMessage::MidiFileChanged);
    }

    /// Jumps to a position in the file that is played.
    pub fn seek_midi_file(&mut self, seconds: u32, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let seek_tx = self.midi_seek_tx.as_ref();
        let seek_tx = seek_tx.context("No MIDI file is played")?;
        let seconds = seconds.min(self.midi_total_time_secs);
        let playback = self.midi_playback + 1;
        seek_tx.send(Jump { playback, seconds })?;
        self.midi_playback = playback;
        self.release_file_keys(None, audio_tx);
        self.handle_tui_all_notes_off();
        self.set_midi_file_position(seconds);
        Ok(())
    }

    /// Jumps back or forward from the current position.
    pub fn skip_midi_file(&mut self, seconds: i32, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let position = self.midi_current_time_secs.saturating_add_signed(seconds);
        self.seek_midi_file(position, audio_tx)
    }

    fn set_midi_file_position(&mut self, seconds: u32) {
        self.midi_current_time_secs = seconds;
        self.ws_broadcast(WsMessage::MidiFileProgress {
            is_playing: self.is_midi_file_playing(),
            position: seconds,
            duration: self.midi_total_time_secs,
        });
    }

    /// The channels of the MIDI file with the manuals that play them.
    pub fn list_file_channels(&self) -> Vec<(FileChannel, Option<usize>)> {
        let channels = self.midi_file_channels.iter();
        channels
            .map(|c| {
                let manuals = self.manuals_for(&MidiSource::from(c.channel));
                (c.clone(), manuals.first().copied())
            })
            .collect()
    }

    /// Lets a manual play a channel of the MIDI file, or none, and remembers it.
    pub fn set_file_manual(
        &mut self,
        channel: u8,
        manual: Option<usize>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let path = self.midi_file_path.as_ref();
        let key = get_file_key(path.context("No MIDI file is open")?);
        let has_channel = self.midi_file_channels.iter().any(|c| c.channel == channel);
        ensure!(has_channel, "The MIDI file has no notes on this channel");
        let id = match manual {
            Some(index) => {
                let manual = self.organ.manuals.get(index);
                Some(manual.context("No such manual")?.id.clone())
            }
            None => None,
        };
        self.release_file_keys(Some(channel), audio_tx);
        self.midi_file_manuals.insert(channel, manual);
        let files = &mut self.console.midi_files;
        files.entry(key).or_default().insert(channel, id);
        self.save_console_settings();
        self.ws_broadcast(WsMessage::MidiFileChanged);
        Ok(())
    }

    /// Forgets the manuals chosen for a file that is deleted, and closes it.
    pub fn forget_midi_file(&mut self, path: &Path, audio_tx: &Sender<AppMessage>) {
        if self.is_midi_file(path) {
            self.close_midi_file(audio_tx);
        }
        if self
            .console
            .midi_files
            .remove(&get_file_key(path))
            .is_some()
        {
            self.save_console_settings();
        }
    }

    /// The manuals that a message is for.
    fn manuals_for(&self, source: &MidiSource) -> Vec<usize> {
        let of_file = self.midi_file_manuals.get(&source.channel);
        match of_file.filter(|_| source.keyboard.is_none()) {
            Some(manual) => manual.iter().copied().collect(),
            None => self.console.manuals_for(source),
        }
    }

    /// Releases the keys that the MIDI file holds, on one of its channels or all.
    pub fn release_file_keys(&mut self, channel: Option<u8>, audio_tx: &Sender<AppMessage>) {
        for (channel, note) in self.held_file_keys.list(channel) {
            self.release_key(note, &MidiSource::from(channel), audio_tx);
        }
    }

    /// Silences everything and forgets the held keys, as one of them may hang.
    pub fn panic(&mut self, audio_tx: &Sender<AppMessage>) {
        self.release_file_keys(None, audio_tx);
        self.console.release_all_keys();
        self.sync_console(audio_tx);
        let _ = audio_tx.send(AppMessage::AllNotesOff);
        self.handle_tui_all_notes_off();
    }

    fn report_failed_recording(&mut self, reason: String) {
        self.add_midi_log(format!("Recording failed: {}", reason));
        self.error_msg = Some(format!("Rec Error: {}", reason));
        self.ws_broadcast(WsMessage::RecordingFailed { reason });
    }

    /// Chooses the reverb file, or no reverb, and remembers it for the next start.
    pub fn choose_reverb(&mut self, file: Option<PathBuf>, audio_tx: &Sender<AppMessage>) {
        // Without a mix, the chosen reverb would be silent
        if file.is_some() && self.reverb_mix == 0.0 {
            self.reverb_mix = 0.3;
        }
        self.reverb_choice = file.clone();
        self.select_reverb(file.clone(), audio_tx);
        self.persist_settings();
        update_settings_later(move |settings| settings.ir_file = file);
    }

    /// Chooses the reverb file, or no reverb.
    pub fn select_reverb(&mut self, file: Option<PathBuf>, audio_tx: &Sender<AppMessage>) {
        let _ = audio_tx.send(AppMessage::SetReverbIr(file.clone()));
        let _ = audio_tx.send(AppMessage::SetReverbWetDry(self.reverb_mix));
        self.reverb_file = file;
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    pub fn modify_gain(&mut self, delta: f32, audio_tx: &Sender<AppMessage>) {
        self.gain = (self.gain + delta).clamp(0.0, 1.0);
        let _ = audio_tx.send(AppMessage::SetGain(self.gain));
        self.persist_settings();
        self.refresh_lcds();
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    pub fn refresh_lcds(&mut self) {
        // This runs on every MIDI log line and playback progress tick, so
        // bail out before doing any work when there is nothing to update.
        if self.midi_out.is_empty() || self.lcd_displays.is_empty() {
            return;
        }
        log::debug!(
            "Refreshing LCDs. Out connections: {}, Configured Displays: {}",
            self.midi_out.len(),
            self.lcd_displays.len()
        );

        // Retrieve values once
        let organ_name = self.organ.name.clone();

        // Format system status
        let cpu_str = format!("CPU:{:.0}%", self.cpu_load * 100.0);
        let status_str = format!("Ready {}", cpu_str);

        let gain_str = format!("Gain: {:.2}", self.gain);
        let reverb_str = format!("Rev: {:.2}", self.reverb_mix);

        let midi_status = if self.is_midi_file_playing() {
            let current = format_mm_ss(self.midi_current_time_secs);
            let total = format_mm_ss(self.midi_total_time_secs);
            format!("{}/{}", current, total)
        } else {
            "Stopped".to_string()
        };

        let last_log = self.midi_log.back().cloned().unwrap_or_default();

        // Loop through displays
        for display in &self.lcd_displays {
            log::debug!("Updating LCD display ID {}", display.id);
            use crate::config::LcdLineType;

            let text_line1 = match display.line1 {
                LcdLineType::Empty => "".to_string(),
                LcdLineType::OrganName => organ_name.clone(),
                LcdLineType::SystemStatus => status_str.clone(),
                LcdLineType::LastPreset => self.last_recalled_preset_name.clone(),
                LcdLineType::LastStopChange => self.last_stop_change_name.clone(),
                LcdLineType::MidiLog => last_log.clone(),
                LcdLineType::Gain => gain_str.clone(),
                LcdLineType::ReverbMix => reverb_str.clone(),
                LcdLineType::MidiPlayerStatus => midi_status.clone(),
            };

            let text_line2 = match display.line2 {
                LcdLineType::Empty => "".to_string(),
                LcdLineType::OrganName => organ_name.clone(),
                LcdLineType::SystemStatus => status_str.clone(),
                LcdLineType::LastPreset => self.last_recalled_preset_name.clone(),
                LcdLineType::LastStopChange => self.last_stop_change_name.clone(),
                LcdLineType::MidiLog => last_log.clone(),
                LcdLineType::Gain => gain_str.clone(),
                LcdLineType::ReverbMix => reverb_str.clone(),
                LcdLineType::MidiPlayerStatus => midi_status.clone(),
            };

            // Send to ALL connected value outputs
            for (_, conn) in &mut self.midi_out {
                midi::send_lcd_sysex(
                    conn,
                    display.id,
                    display.background_color.to_byte(),
                    &text_line1,
                    &text_line2,
                );
            }
        }
    }

    pub fn modify_polyphony(&mut self, delta: i32, audio_tx: &Sender<AppMessage>) {
        let new_val = (self.polyphony as i32 + delta).max(1); // Minimum 1 voice
        self.polyphony = new_val as usize;
        let _ = audio_tx.send(AppMessage::SetPolyphony(self.polyphony));
        self.persist_settings();
        self.refresh_lcds();
        self.ws_broadcast(WsMessage::AudioChanged);
    }

    pub fn set_tremulant_active(
        &mut self,
        trem_id: String,
        active: bool,
        audio_tx: &Sender<AppMessage>,
    ) {
        let follows = |t: &Tremulant| t.follows.is_some();
        if !self.organ.tremulants.get(&trem_id).is_some_and(follows) {
            self.switch_tremulant(trem_id, active, audio_tx);
            return;
        }
        // It has a knob on the console, which can change more than the tremulant
        self.set_console_tremulant(trem_id, active, audio_tx);
        self.sync_console(audio_tx);
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }

    fn switch_tremulant(&mut self, trem_id: String, active: bool, audio_tx: &Sender<AppMessage>) {
        if active {
            self.active_tremulants.insert(trem_id.clone());
        } else {
            self.active_tremulants.remove(&trem_id);
        }
        let _ = audio_tx.send(AppMessage::SetTremulantActive(trem_id, active));
        self.ws_broadcast(WsMessage::TremulantsChanged);
        self.save_organ_state();
    }

    /// A state that neither reads nor writes the user's config directory.
    #[cfg(test)]
    pub fn for_tests(organ: Organ) -> Self {
        let (discard, _) = std::sync::mpsc::channel();
        let mut state = Self::new(Arc::new(organ), "test-organ", 0.5, 64, KeyboardLayout::Qwerty)
            .unwrap();
        state.midi_control_map = MidiControlMap::default();
        state.combinations = Combinations::default();
        state.combinations_tx = std::sync::mpsc::channel().0;
        state.concerts = Concerts::default();
        state.concerts_tx = std::sync::mpsc::channel().0;
        state.midi_control_map_tx = std::sync::mpsc::channel().0;
        state.organ_state_tx = discard;
        state.console_settings_path = None;
        state.console = ConsoleState::new(&state.organ, &ConsoleSettings::default());
        state.console_graphical = false;
        state.console_window = false;
        state
    }

    // --- Console ---

    /// Tells the audio engine what the console wants to sound right now.
    pub fn sync_console(&mut self, audio_tx: &Sender<AppMessage>) {
        for change in self.console.sync(&self.organ) {
            let msg = if change.on {
                AppMessage::NoteOn(change.note, change.velocity, change.stop_index)
            } else {
                AppMessage::NoteOff(change.note, change.stop_index)
            };
            let _ = audio_tx.send(msg);
        }
        self.publish_held_keys();
        if !self.organ.key_switches.is_empty() {
            // The keys can move things on the console
            self.send_voicing(audio_tx);
            self.watch_console();
        }
    }

    pub fn set_held_keys_sender(&mut self, sender: HeldKeysSender) {
        self.held_keys_tx = Some(sender);
        self.publish_held_keys();
    }

    /// Clients that can't keep up skip to the latest keys, so this needs no throttling.
    fn publish_held_keys(&self) {
        let Some(sender) = &self.held_keys_tx else {
            return;
        };
        let manuals = 0..self.organ.manuals.len();
        let held = manuals.map(|manual| self.console.held_keys(manual).collect());
        let held: Vec<BTreeSet<u8>> = held.collect();
        sender.send_if_modified(|shown| {
            let is_changed = *shown != held;
            *shown = held;
            is_changed
        });
    }

    /// Sends the perspective levels and enclosure positions to the engine.
    /// Needed once after the engine starts; later changes are sent as they happen.
    pub fn init_console_audio(&self, audio_tx: &Sender<AppMessage>) {
        for (i, level) in self.console.perspective_levels.iter().enumerate() {
            let _ = audio_tx.send(AppMessage::SetPerspectiveLevel(i, *level));
        }
        for i in 0..self.organ.enclosures.len() {
            self.send_enclosure(i, audio_tx);
        }
        for (i, steps) in self.console.pitch_offsets.iter().enumerate() {
            let _ = audio_tx.send(AppMessage::SetPipePitch(i, *steps));
        }
        for (i, decibels) in self.console.tone_offsets.iter().enumerate() {
            let _ = audio_tx.send(AppMessage::SetPipeTone(i, *decibels));
        }
        if self.organ.voicing.has_delays {
            let delayed = self.console.delays_pipes(&self.organ);
            let _ = audio_tx.send(AppMessage::SetPipeDelays(delayed));
        }
        for (link, opening) in self.console.wind_valves(&self.organ) {
            let _ = audio_tx.send(AppMessage::SetWindValve(link, opening));
        }
    }

    /// Tells the engine what has changed of the pitches and tones that sliders
    /// of the console set, and of the delays of the pipes.
    fn send_voicing(&mut self, audio_tx: &Sender<AppMessage>) {
        let (pitches, tones, delays) = &mut self.sent_voicing;
        for (i, steps) in self.console.pitch_offsets.iter().enumerate() {
            if pitches.get(i) != Some(steps) {
                let _ = audio_tx.send(AppMessage::SetPipePitch(i, *steps));
            }
        }
        pitches.clone_from(&self.console.pitch_offsets);
        for (i, decibels) in self.console.tone_offsets.iter().enumerate() {
            if tones.get(i) != Some(decibels) {
                let _ = audio_tx.send(AppMessage::SetPipeTone(i, *decibels));
            }
        }
        tones.clone_from(&self.console.tone_offsets);
        let delayed = self.console.delays_pipes(&self.organ);
        if *delays != delayed {
            *delays = delayed;
            let _ = audio_tx.send(AppMessage::SetPipeDelays(delayed));
        }
        for (link, opening) in self.console.wind_valves(&self.organ) {
            if self.sent_valves.insert(link, opening) != Some(opening) {
                let _ = audio_tx.send(AppMessage::SetWindValve(link, opening));
            }
        }
    }

    /// Lets time pass for what is on its way on the console, like a switch
    /// that follows another after a delay.
    pub fn advance_console(&mut self, audio_tx: &Sender<AppMessage>) {
        let Some(before) = self.console_moved_at else {
            self.watch_console();
            return;
        };
        let now = Instant::now();
        let ms = now.duration_since(before).as_secs_f32() * 1000.0;
        let organ = Arc::clone(&self.organ);
        let switches = self.console.engaged_switches.clone();
        self.console.advance(&organ, Some(ms.min(1000.0)));
        self.console_moved_at = Some(now);
        self.follow_switches(audio_tx);
        // A pedal that follows another slowly can be a crescendo
        let plays_others = self.console.move_crescendos(&organ);
        if plays_others || self.console.engaged_switches != switches {
            self.sync_console(audio_tx);
            self.ws_broadcast(WsMessage::ConsoleChanged);
        }
    }

    /// Notes whether the console needs `advance_console`.
    fn watch_console(&mut self) {
        let is_moving = self.console.is_moving();
        if !is_moving {
            self.console_moved_at = None;
        } else if self.console_moved_at.is_none() {
            self.console_moved_at = Some(Instant::now());
        }
        self.console_is_moving.store(is_moving, Ordering::Relaxed);
    }

    /// Tells the engine how far an enclosure is open.
    fn send_enclosure(&self, index: usize, audio_tx: &Sender<AppMessage>) {
        // The pedals of the player only play stops
        if self.organ.enclosures.get(index).is_some_and(|e| e.is_added) {
            return;
        }
        let gain = self.console.enclosure_gain(&self.organ, index);
        let _ = audio_tx.send(AppMessage::SetEnclosureLevel(index, gain));
        let position = self.console.enclosure_positions.get(index).copied();
        let _ = audio_tx.send(AppMessage::SetEnclosurePosition(
            index,
            position.unwrap_or(1.0),
        ));
    }

    /// What the user interfaces draw.
    pub fn console_view(&self) -> ConsoleView {
        let mut view = self
            .console
            .view(&self.organ, &self.active_tremulants);
        let map = &self.midi_control_map;
        let describe = |kind: ConsoleTargetKind, index: usize| {
            self.console_target_id(&kind, index)
                .and_then(|id| map.describe_console(&kind, &id))
        };
        for manual in &mut view.manuals {
            for stop in &mut manual.stops {
                stop.binding = describe(ConsoleTargetKind::Stop, stop.index);
            }
            for coupler in &mut manual.couplers {
                coupler.binding = describe(ConsoleTargetKind::Coupler, coupler.index);
            }
            for divisional in &mut manual.divisionals {
                divisional.binding = describe(ConsoleTargetKind::Combination, divisional.index);
            }
        }
        for general in &mut view.generals {
            general.binding = describe(ConsoleTargetKind::Combination, general.index);
        }
        for switch in &mut view.switches {
            switch.binding = describe(ConsoleTargetKind::Switch, switch.index);
        }
        // The button that steps on tells where the stepper is
        if let (Some(stepper), Some(number)) = (self.organ.stepper, self.current_combination)
            && let Some(button) = view.switches.iter_mut().find(|s| s.index == stepper.next)
        {
            button.name += &format!(" [{}]", number);
        }
        view.learning = self.learn_view();
        view
    }

    /// The MIDI-learn request that waits for its event.
    fn learn_view(&self) -> Option<LearnView> {
        self
            .console_learn
            .as_ref()
            .filter(|l| l.started.elapsed() < CONSOLE_LEARN_TIMEOUT)
            .map(|l| LearnView {
                target: l.target.clone(),
                index: l.index,
                enable: l.enable,
                name: l.name.clone(),
            })
    }

    /// Tells the web clients when nothing waits any more, as no event does.
    fn announce_learn_timeout(&self) {
        if let Some(tx) = self.ws_broadcaster.clone() {
            thread::spawn(move || {
                thread::sleep(CONSOLE_LEARN_TIMEOUT + Duration::from_millis(100));
                let _ = tx.send(WsMessage::ConsoleChanged);
            });
        }
    }

    /// Chooses how the console is shown on the desktop: as lists or as the
    /// graphical console, and whether that has a window of its own.
    pub fn set_console_presentation(&mut self, graphical: bool, separate_window: bool) {
        if (graphical, separate_window) != (self.console_graphical, self.console_window) {
            self.console_graphical = graphical;
            self.console_window = separate_window;
            self.save_console_settings();
        }
    }

    /// What the graphical console needs to draw the state of its controls.
    pub fn panel_state(&self) -> PanelState {
        PanelState {
            stops: (0..self.organ.stops.len())
                .filter(|&i| self.console.is_stop_drawn(&self.organ, i))
                .collect(),
            couplers: (0..self.organ.couplers.len())
                .filter(|&i| self.console.is_coupler_drawn(&self.organ, i))
                .collect(),
            tremulants: self
                .organ
                .tremulants
                .keys()
                .filter(|id| self.is_tremulant_shown(id))
                .cloned()
                .collect(),
            switches: self.console.engaged_switches.clone(),
            capture_armed: self.console.capture_armed,
            held: (0..self.organ.manuals.len())
                .map(|manual| self.console.held_keys(manual).collect())
                .collect(),
            enclosures: self.console.enclosure_positions.clone(),
            learning: self.learn_view(),
        }
    }

    /// Presses (velocity > 0) or releases a key of a manual, as the computer
    /// keyboard and the keys of the graphical console do.
    pub fn play_manual_key(
        &mut self,
        manual: usize,
        note: u8,
        velocity: u8,
        audio_tx: &Sender<AppMessage>,
    ) {
        if manual >= self.organ.manuals.len() {
            return;
        }
        let channel = self.console.manual_channels.get(manual).copied().flatten().unwrap_or(0);
        let now = Instant::now();
        if velocity > 0 {
            self.console.key_down(manual, note, velocity);
            self.handle_tui_note_on(note, channel, now);
        } else {
            self.console.key_up(manual, note);
            self.handle_tui_note_off(note, channel, now);
        }
        self.sync_console(audio_tx);
    }

    /// Plays the keys of a web client, given by their manual and note. A key sounds as long as
    /// anything holds it, e.g. a real keyboard or another client.
    pub fn change_client_keys(
        &mut self,
        client: u64,
        before: &BTreeSet<(usize, u8)>,
        after: &BTreeSet<(usize, u8)>,
        audio_tx: &Sender<AppMessage>,
    ) {
        let now = Instant::now();
        for &(manual, note) in before.symmetric_difference(after) {
            let channel = self.console.manual_channels.get(manual).copied().flatten().unwrap_or(0);
            let is_held = |console: &ConsoleState| console.held_keys(manual).any(|n| n == note);
            let was_held = is_held(&self.console);
            if after.contains(&(manual, note)) {
                self.console.client_key_down(client, manual, note);
            } else {
                self.console.client_key_up(client, manual, note);
            }
            match (was_held, is_held(&self.console)) {
                (false, true) => self.handle_tui_note_on(note, channel, now),
                (true, false) => self.handle_tui_note_off(note, channel, now),
                _ => {}
            }
        }
        self.sync_console(audio_tx);
    }

    pub fn cancel_console_learn(&mut self) {
        if let Some(learn) = self.console_learn.take() {
            self.announce_console_learn(learn, LearningState::Cancelled, None);
        }
    }

    /// Tells the page that asked for it how waiting for an input has ended.
    fn announce_console_learn(
        &self,
        learn: ConsoleLearn,
        state: LearningState,
        input: Option<String>,
    ) {
        self.ws_broadcast(WsMessage::ConsoleLearning {
            target: learn.target,
            index: learn.index,
            state,
            input,
        });
    }

    /// Applies one console action (from any UI, the web API or MIDI).
    pub fn console_action(&mut self, action: ConsoleAction, audio_tx: &Sender<AppMessage>) {
        // Removing what something is assigned to also means not to wait for it any more
        if let ConsoleAction::ClearBinding { target, index } = &action {
            let learn = self.console_learn.as_ref();
            if learn.is_some_and(|l| (&l.target, &l.index) == (target, index)) {
                self.cancel_console_learn();
            }
        }
        match action {
            ConsoleAction::SetStop { index, on } => self.set_console_stop(index, on, audio_tx),
            ConsoleAction::ToggleStop { index } => {
                let on = !self.console.is_stop_drawn(&self.organ, index);
                self.set_console_stop(index, on, audio_tx);
            }
            ConsoleAction::SetCoupler { index, on } => {
                self.set_console_coupler(index, on, audio_tx)
            }
            ConsoleAction::ToggleCoupler { index } => {
                let on = !self.console.is_coupler_drawn(&self.organ, index);
                self.set_console_coupler(index, on, audio_tx);
            }
            ConsoleAction::ToggleTremulant { id } => {
                if self.organ.tremulants.contains_key(&id) {
                    let on = !self.is_tremulant_shown(&id);
                    self.set_console_tremulant(id, on, audio_tx);
                }
            }
            ConsoleAction::SetSwitch { index, on } => {
                if let Some(switch) = self.organ.switches.get(index) {
                    self.last_stop_change_name = self.get_stop_activity_label(on) + &switch.name;
                    self.set_console_switch(index, on, audio_tx);
                }
            }
            ConsoleAction::Combination { index } => {
                let Some(name) = self.organ.combinations.get(index).map(|c| c.name.clone()) else {
                    return;
                };
                self.typed_number = TypedNumber::default();
                if self.console.capture_armed {
                    let organ = Arc::clone(&self.organ);
                    self.console.capture(&organ, index, &self.active_tremulants);
                    self.console.capture_armed = false;
                    self.add_midi_log(format!("Stored registration in '{}'", name));
                } else {
                    let elements = self.console.combination_elements(&self.organ, index);
                    self.recall(elements, audio_tx);
                    self.last_stop_change_name = name;
                }
                self.ws_broadcast(WsMessage::CombinationsChanged);
            }
            ConsoleAction::SetCapture { on } => {
                if on != self.console.capture_armed {
                    self.press_button_or_log(CombinationButton::Set, audio_tx);
                }
            }
            ConsoleAction::Step { by } => {
                let button = match by {
                    0 => return,
                    1.. => CombinationButton::Next,
                    _ => CombinationButton::Previous,
                };
                if self.console.capture_armed {
                    self.press_button_or_log(button, audio_tx);
                } else {
                    self.typed_number = TypedNumber::default();
                    let result = self.step_combinations(by, audio_tx);
                    self.log_button_error(result);
                    self.announce_button();
                }
            }
            ConsoleAction::Cancel => {
                self.press_button_or_log(CombinationButton::Cancel, audio_tx);
            }
            ConsoleAction::SetEnclosure { index, position } => {
                // An indicator is only moved by the console itself
                let is_fixed = |e: &crate::organ::Enclosure| e.is_fixed;
                let slot = self.console.enclosure_positions.get_mut(index);
                let slot = slot.filter(|_| !self.organ.enclosures.get(index).is_some_and(is_fixed));
                if let Some(slot) = slot {
                    *slot = position.clamp(0.0, 1.0);
                    self.send_enclosure(index, audio_tx);
                    self.move_console_control(index, audio_tx);
                }
            }
            ConsoleAction::SetPerspectiveLevel { index, level } => {
                if let Some(slot) = self.console.perspective_levels.get_mut(index) {
                    *slot = level.clamp(0.0, 2.0);
                    let _ = audio_tx.send(AppMessage::SetPerspectiveLevel(index, *slot));
                }
            }
            ConsoleAction::SetPerspectiveEnabled { index, on } => {
                if let Some(slot) = self.console.perspectives_enabled.get_mut(index) {
                    *slot = on;
                    // At least one perspective has to stay enabled.
                    if !self.console.perspectives_enabled.iter().any(|e| *e) {
                        self.console.perspectives_enabled[index] = true;
                    }
                }
            }
            ConsoleAction::SetManualChannel { index, channel } => {
                if index < self.console.manual_channels.len() {
                    // Other manuals can move to a free channel as well
                    self.console.release_all_keys();
                    self.console.manual_channels[index] = channel.filter(|c| *c < 16);
                    self.console.separate_keyboard_channels();
                    self.update_assigned_inputs();
                    self.ws_broadcast(WsMessage::MidiFileChanged);
                }
            }
            ConsoleAction::Learn {
                target,
                index,
                enable,
            } => {
                if let Some(name) = self.console_target_name(&target, index) {
                    let enable = enable || !target.has_off_event();
                    self.cancel_control_learning();
                    let learn = self.console_learn.as_ref();
                    if learn.is_some_and(|l| (&l.target, l.index) != (&target, index)) {
                        self.cancel_console_learn();
                    }
                    self.console_learn = Some(ConsoleLearn {
                        target,
                        index,
                        enable,
                        name,
                        started: Instant::now(),
                        moved_controllers: Vec::new(),
                    });
                    self.update_assigned_inputs();
                    self.announce_learn_timeout();
                }
            }
            ConsoleAction::LearnToggle { target, index } => {
                if let Some(id) = self.find_console_id(&target, index) {
                    self.start_control_learning(Control::Console { target, id });
                }
            }
            ConsoleAction::CancelLearn => {
                self.cancel_console_learn();
                self.update_assigned_inputs();
            }
            ConsoleAction::ClearBinding {
                target: ConsoleTargetKind::Manual,
                index,
            } => {
                if let Some(keyboard) = self.console.keyboards.get_mut(index) {
                    *keyboard = None;
                    self.console.release_all_keys();
                    self.update_assigned_inputs();
                }
            }
            ConsoleAction::ClearBinding {
                target: ConsoleTargetKind::Enclosure,
                index,
            } => {
                if let Some(pedal) = self.console.pedals.get_mut(index) {
                    *pedal = None;
                    self.update_assigned_inputs();
                }
            }
            ConsoleAction::ClearBinding { target, index } => {
                if let Some(id) = self.console_target_id(&target, index) {
                    let control = Control::Console { target, id };
                    self.midi_control_map.clear_events(&control);
                    self.midi_control_map.clear_key(&control);
                    self.controls_changed();
                }
            }
        }
        self.sync_console(audio_tx);
        self.save_console_settings();
        self.refresh_lcds();
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }

    /// Has to be called after every change of the keyboards, pedals or channels of the manuals.
    pub fn update_assigned_inputs(&self) {
        let mut inputs = self.console.list_assigned_inputs(&self.organ);
        let learn = self.console_learn.as_ref();
        inputs.learns_pedal_until = learn
            .filter(|l| l.target == ConsoleTargetKind::Enclosure)
            .map(|l| l.started + CONSOLE_LEARN_TIMEOUT);
        *self.assigned_inputs.lock().unwrap() = inputs;
    }

    /// Lets the real keyboard play the manual that waits for it.
    fn assign_keyboard(&mut self, manual: usize, input: KeyboardInput) {
        let name = self.organ.manuals[manual].name.clone();
        self.add_midi_log(format!("{}: {}", name, input.device_name()));
        self.console.assign_keyboard(manual, input);
        // The keys that are down would be released on another manual
        self.console.release_all_keys();
        self.update_assigned_inputs();
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }

    /// Lets the real pedal move the swell box that waits for it.
    fn assign_pedal(&mut self, enclosure: usize, input: PedalInput) {
        let name = self.organ.enclosures[enclosure].name.clone();
        let device = input.keyboard.device_name();
        self.add_midi_log(format!("{}: {}, CC {}", name, device, input.controller));
        self.console.assign_pedal(enclosure, input);
        self.update_assigned_inputs();
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }

    fn find_keyboards_again(
        &mut self,
        ports: &[String],
        new_ports: &[String],
        audio_tx: &Sender<AppMessage>,
    ) {
        let keyboards = self.console.keyboards.clone();
        if sync_ports(self.console.ports_mut(), ports, new_ports) {
            if self.console.keyboards != keyboards {
                self.console.release_all_keys();
                self.sync_console(audio_tx);
            }
            self.update_assigned_inputs();
            self.save_console_settings();
            self.ws_broadcast(WsMessage::ConsoleChanged);
        }
    }

    /// Sets what a combination has stored and leaves the rest as it is.
    fn recall(&mut self, elements: Vec<(ConsoleElement, bool)>, audio_tx: &Sender<AppMessage>) {
        let mut stored_switches = BTreeSet::new();
        let mut registration = self.console.registration(&self.active_tremulants);
        for (element, on) in elements {
            match element {
                ConsoleElement::Stop(i) => set_member(&mut registration.stops, i, on),
                ConsoleElement::Coupler(i) => set_member(&mut registration.couplers, i, on),
                ConsoleElement::Tremulant(id) => set_member(&mut registration.tremulants, id, on),
                ConsoleElement::Switch(i) => {
                    stored_switches.insert(i);
                    set_member(&mut registration.switches, i, on);
                }
            }
        }
        self.apply_registration(&registration, &stored_switches, audio_tx);
    }

    /// Turns everything off that the cancel button of the organ turns off.
    fn cancel_console(&mut self, audio_tx: &Sender<AppMessage>) {
        let mut registration = Registration::default();
        // Stops the definition keeps on (e.g. key action noise) stay on.
        for (i, stop) in self.organ.stops.iter().enumerate() {
            if stop.default_engaged {
                registration.stops.insert(i);
            }
        }
        for (i, switch) in self.organ.switches.iter().enumerate() {
            let current = self.console.engaged_switches.contains(&i);
            if switch.cancel_state.unwrap_or(current) {
                registration.switches.insert(i);
            }
        }
        self.apply_registration(&registration, &BTreeSet::new(), audio_tx);
    }

    /// Turns on a switch that the player operates and everything that follows it.
    fn set_console_switch(&mut self, index: usize, on: bool, audio_tx: &Sender<AppMessage>) {
        let organ = Arc::clone(&self.organ);
        // The buttons of the stepper
        let step = organ.stepper.and_then(|stepper| match index {
            _ if stepper.next == index => Some(CombinationButton::Next),
            _ if stepper.previous == index => Some(CombinationButton::Previous),
            _ => None,
        });
        if let Some(button) = step {
            if on {
                self.press_button_or_log(button, audio_tx);
            }
            return;
        }
        let Some(switch) = organ.switches.get(index).filter(|s| s.is_operated()) else {
            return;
        };
        if switch.momentary {
            // A button is pressed and let go of
            if on {
                self.console.set_switch(&organ, index, true);
                self.console.set_switch(&organ, index, false);
            }
        } else {
            self.console.set_switch(&organ, index, on);
        }
        self.follow_switches(audio_tx);
    }

    pub fn follow_switches(&mut self, audio_tx: &Sender<AppMessage>) {
        let organ = Arc::clone(&self.organ);
        self.console.follow_switches(&organ);
        for index in self.console.follow_controls(&organ) {
            self.send_enclosure(index, audio_tx);
        }
        self.send_voicing(audio_tx);
        self.watch_console();
        if organ.tremulants.values().any(|t| t.follows.is_some()) {
            // Their knobs can change without the sound
            self.ws_broadcast(WsMessage::TremulantsChanged);
        }
        for (id, tremulant) in &organ.tremulants {
            if let Some(logic) = &tremulant.follows {
                let on = logic.is_on(&self.console.engaged_switches);
                if on != self.active_tremulants.contains(id) {
                    self.switch_tremulant(id.clone(), on, audio_tx);
                }
            }
        }
    }

    /// Whether the player sees a tremulant as on.
    pub fn is_tremulant_shown(&self, id: &str) -> bool {
        let active = &self.active_tremulants;
        self.console
            .is_tremulant_drawn(&self.organ, id, active)
    }

    fn set_console_tremulant(&mut self, id: String, on: bool, audio_tx: &Sender<AppMessage>) {
        let Some(tremulant) = self.organ.tremulants.get(&id) else {
            return;
        };
        match (tremulant.knob, &tremulant.follows) {
            (Some(knob), _) => self.set_console_switch(knob, on, audio_tx),
            (None, Some(_)) => {} // Only switches that the player doesn't see as its knob
            (None, None) => self.switch_tremulant(id, on, audio_tx),
        }
    }

    fn set_console_stop(&mut self, index: usize, on: bool, audio_tx: &Sender<AppMessage>) {
        let Some(stop) = self.organ.stops.get(index) else {
            return;
        };
        let (knob, follows) = (stop.knob, stop.follows.is_some());
        self.last_stop_change_name = self.get_stop_activity_label(on) + &stop.name;
        if let Some(knob) = knob {
            self.set_console_switch(knob, on, audio_tx);
        } else if !follows {
            set_member(&mut self.console.engaged_stops, index, on);
        }
    }

    fn set_console_coupler(&mut self, index: usize, on: bool, audio_tx: &Sender<AppMessage>) {
        let Some(coupler) = self.organ.couplers.get(index) else {
            return;
        };
        let (knob, follows) = (coupler.knob, coupler.follows.is_some());
        self.last_stop_change_name = self.get_stop_activity_label(on) + &coupler.name;
        if let Some(knob) = knob {
            self.set_console_switch(knob, on, audio_tx);
        } else if !follows {
            set_member(&mut self.console.engaged_couplers, index, on);
        }
    }

    /// Sets stops, couplers and tremulants to exactly the given registration.
    /// In a network, a switch can turn others. Those of `stored_switches` end as they are given.
    fn apply_registration(
        &mut self,
        registration: &Registration,
        stored_switches: &BTreeSet<usize>,
        audio_tx: &Sender<AppMessage>,
    ) {
        self.console.engaged_stops = registration
            .stops
            .iter()
            .copied()
            .filter(|&i| i < self.organ.stops.len())
            .collect();
        self.console.engaged_couplers = registration
            .couplers
            .iter()
            .copied()
            .filter(|&i| i < self.organ.couplers.len())
            .collect();
        let switches: BTreeSet<usize> = registration
            .switches
            .iter()
            .copied()
            .filter(|&i| i < self.organ.switches.len())
            .collect();
        let organ = Arc::clone(&self.organ);
        if organ.switch_network.is_none() {
            self.console.restore_switches(&organ, switches);
        } else {
            self.console
                .turn_switches(&organ, &switches, stored_switches);
        }
        self.follow_switches(audio_tx);
        let operated = self
            .organ
            .tremulants
            .iter()
            .filter(|(_, t)| t.follows.is_none());
        let mut ids: Vec<String> = operated.map(|(id, _)| id.clone()).collect();
        ids.sort();
        for id in ids {
            let on = registration.tremulants.contains(&id);
            if on != self.active_tremulants.contains(&id) {
                self.switch_tremulant(id, on, audio_tx);
            }
        }
        self.sync_console(audio_tx);
        self.save_console_settings();
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }

    fn registration_from_saved(&self, saved: &SavedRegistration) -> Registration {
        Registration {
            stops: self
                .organ
                .stops
                .iter()
                .enumerate()
                .filter(|(_, s)| s.default_engaged || saved.stops.contains(&s.id_str))
                .map(|(i, _)| i)
                .collect(),
            couplers: self
                .organ
                .couplers
                .iter()
                .enumerate()
                .filter(|(_, c)| saved.couplers.contains(&c.id))
                .map(|(i, _)| i)
                .collect(),
            tremulants: saved.tremulants.iter().cloned().collect(),
            switches: saved.find_switches(&self.organ, &self.console.engaged_switches),
        }
    }

    /// Expression and volume pedals (CC 11 and CC 7) move the swell box of
    /// the manual their channel is assigned to, or the only box there is.
    /// Assigns a pedal to the swell box that waits for one. It has to move clearly, because
    /// other pedals can jitter.
    fn learn_pedal(&mut self, controller: u8, value: u8, source: &MidiSource) {
        const MIN_MOVEMENT: u8 = 8;
        let Some(keyboard) = &source.keyboard else {
            return;
        };
        let learn = self.console_learn.as_mut().filter(|l| {
            l.target == ConsoleTargetKind::Enclosure && l.started.elapsed() < CONSOLE_LEARN_TIMEOUT
        });
        let Some(learn) = learn.filter(|_| is_pedal_controller(controller)) else {
            return;
        };
        let pedal = PedalInput {
            keyboard: keyboard.clone(),
            controller,
        };
        let mut moved = learn.moved_controllers.iter();
        match moved.find(|(p, _)| *p == pedal) {
            Some((_, first)) if first.abs_diff(value) >= MIN_MOVEMENT => {
                if let Some(learn) = self.console_learn.take() {
                    self.assign_pedal(learn.index, pedal);
                    let input = self.console.describe_pedal(learn.index);
                    self.announce_console_learn(learn, LearningState::Learned, input);
                }
            }
            Some(_) => {}
            None => learn.moved_controllers.push((pedal, value)),
        }
    }

    fn handle_control_change(
        &mut self,
        controller: u8,
        value: u8,
        source: &MidiSource,
        audio_tx: &Sender<AppMessage>,
    ) -> bool {
        self.learn_pedal(controller, value, source);
        if self.organ.enclosures.is_empty() {
            return false;
        }
        let position = value as f32 / 127.0;
        if let Some(index) = self.console.find_enclosure(&self.organ, controller, source) {
            self.move_enclosure(index, position, audio_tx);
            return true;
        }
        // The track of a box that this organ doesn't have
        if !matches!(controller, 7 | 11) || source.enclosure.is_some() {
            return false;
        }
        let organ = Arc::clone(&self.organ);
        // A box that several manuals share isn't the one of this manual
        let enclosure_of_manual = |manual: usize| -> Option<usize> {
            let own = organ.list_boxes_of(organ.manuals.get(manual)?);
            if own.len() < 2 {
                return own.first().copied();
            }
            // An added one only borrows its stops
            let manuals = organ.manuals.iter().filter(|m| !m.is_added);
            let all: Vec<_> = manuals.map(|m| organ.list_boxes_of(m)).collect();
            let shared_by = |index: &usize| all.iter().filter(|e| e.contains(index)).count();
            own.iter().copied().min_by_key(shared_by)
        };
        let target = self
            .manuals_for(source)
            .into_iter()
            .find_map(enclosure_of_manual)
            .or_else(|| match organ.list_swell_boxes().as_slice() {
                [only] => Some(*only),
                _ => None,
            });
        if let Some(index) = target {
            self.move_enclosure(index, position, audio_tx);
        }
        target.is_some()
    }

    fn move_enclosure(&mut self, index: usize, position: f32, audio_tx: &Sender<AppMessage>) {
        if let Some(slot) = self.console.enclosure_positions.get_mut(index) {
            *slot = position;
            self.send_enclosure(index, audio_tx);
            let organ = Arc::clone(&self.organ);
            let plays_others = self.console.move_crescendos(&organ);
            if self.move_console_control(index, audio_tx) || plays_others {
                self.sync_console(audio_tx);
            }
            self.ws_broadcast(WsMessage::ConsoleChanged);
        }
    }

    /// Lets the switches of the console follow a pedal or slider, like the stops
    /// of a crescendo. Returns whether there are any.
    fn move_console_control(&mut self, enclosure: usize, audio_tx: &Sender<AppMessage>) -> bool {
        let organ = Arc::clone(&self.organ);
        let has_control = organ.switch_network.is_some()
            && organ.enclosures.get(enclosure).is_some_and(|e| e.control.is_some());
        if has_control {
            self.console.move_control(&organ, enclosure);
            self.follow_switches(audio_tx);
        }
        has_control
    }

    /// Saves the console settings of this organ in the background.
    pub fn save_console_settings(&self) {
        let Some(path) = self.console_settings_path.clone() else {
            return;
        };
        let mut settings = ConsoleSettings {
            graphical: self.console_graphical,
            separate_window: self.console_window,
            ..Default::default()
        };
        self.console.store(&self.organ, &mut settings);
        settings.save_later(path);
    }

    /// Runs whatever is bound to a MIDI event. Returns true when the event
    /// was used up by a pending MIDI learn of the console and must not be
    /// treated as a note.
    fn run_midi_bindings(
        &mut self,
        spec: &MidiEventSpec,
        keyboard: Option<&KeyboardInput>,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<bool> {
        if self.learn_control_event(spec) {
            return Ok(true);
        }
        if let Some(learn) = self
            .console_learn
            .take()
            .filter(|l| l.started.elapsed() < CONSOLE_LEARN_TIMEOUT)
        {
            // A key release right after starting to learn (e.g. of the key
            // that was being played) is not what the user wants to bind.
            let is_release = matches!(spec, MidiEventSpec::Note { is_note_off: true, .. });
            let is_pedal = learn.target == ConsoleTargetKind::Enclosure;
            if is_pedal || learn.enable && is_release {
                self.console_learn = Some(learn);
            } else if learn.target == ConsoleTargetKind::Manual {
                if let Some(input) = keyboard {
                    self.assign_keyboard(learn.index, input.clone());
                    let input = self.console.describe_keyboard(learn.index);
                    self.announce_console_learn(learn, LearningState::Learned, input);
                    self.sync_console(audio_tx);
                    return Ok(true);
                }
                // The note of a MIDI file
                self.console_learn = Some(learn);
            } else if let Some(id) = self.console_target_id(&learn.target, learn.index) {
                self.midi_control_map
                    .learn_console(&learn.target, &id, spec.clone(), learn.enable);
                self.controls_changed();
                self.add_midi_log(format!("Learned {} for '{}'", spec, learn.name));
                return Ok(true);
            }
        }

        for action in self.midi_control_map.check_event(spec) {
            match action {
                ControlAction::SetTremulant { id, active } => {
                    self.set_tremulant_active(id, active, audio_tx);
                }
                ControlAction::PressButton(button) => self.press_button_or_log(button, audio_tx),
                ControlAction::Toggle(control) => self.press_control(control, audio_tx)?,
                _ => {}
            }
        }
        for action in self.midi_control_map.check_console_event(spec) {
            let (target, id, active) = match action {
                ControlAction::ConsoleStop { id, active } => {
                    (ConsoleTargetKind::Stop, id, active)
                }
                ControlAction::ConsoleCoupler { id, active } => {
                    (ConsoleTargetKind::Coupler, id, active)
                }
                ControlAction::ConsoleCombination { id } => {
                    (ConsoleTargetKind::Combination, id, None)
                }
                ControlAction::ConsoleSwitch { id, active } => {
                    (ConsoleTargetKind::Switch, id, active)
                }
                _ => continue,
            };
            let console_action = self.find_console_action(&target, &id, active);
            if let Some(console_action) = console_action {
                self.console_action(console_action, audio_tx);
            }
        }
        Ok(false)
    }

    /// What switches a console element to the given or, without one, to the other state.
    pub fn find_console_action(
        &self,
        target: &ConsoleTargetKind,
        id: &str,
        active: Option<bool>,
    ) -> Option<ConsoleAction> {
        let index = self.find_console_index(target, id)?;
        Some(match (target, active) {
            (ConsoleTargetKind::Stop, Some(on)) => ConsoleAction::SetStop { index, on },
            (ConsoleTargetKind::Stop, None) => ConsoleAction::ToggleStop { index },
            (ConsoleTargetKind::Coupler, Some(on)) => ConsoleAction::SetCoupler { index, on },
            (ConsoleTargetKind::Coupler, None) => ConsoleAction::ToggleCoupler { index },
            (ConsoleTargetKind::Combination, _) => ConsoleAction::Combination { index },
            (ConsoleTargetKind::Switch, active) => {
                // A button is pressed, a knob is turned the other way
                let is_on = self.console.engaged_switches.contains(&index);
                let on = active.unwrap_or(self.organ.switches[index].momentary || !is_on);
                ConsoleAction::SetSwitch { index, on }
            }
            (ConsoleTargetKind::Manual | ConsoleTargetKind::Enclosure, _) => return None,
        })
    }

    pub fn find_console_index(&self, target: &ConsoleTargetKind, id: &str) -> Option<usize> {
        let organ = &self.organ;
        match target {
            ConsoleTargetKind::Stop => organ.stops.iter().position(|s| s.id_str == id),
            ConsoleTargetKind::Coupler => organ.couplers.iter().position(|c| c.id == id),
            ConsoleTargetKind::Combination => organ.combinations.iter().position(|c| c.id == id),
            ConsoleTargetKind::Switch => organ.switches.iter().position(|s| s.id == id),
            ConsoleTargetKind::Manual => organ.manuals.iter().position(|m| m.id == id),
            ConsoleTargetKind::Enclosure => organ.enclosures.iter().position(|e| e.id == id),
        }
    }

    /// The opposite of `find_console_index`.
    fn find_console_id(&self, target: &ConsoleTargetKind, index: usize) -> Option<String> {
        let organ = &self.organ;
        match target {
            ConsoleTargetKind::Stop => organ.stops.get(index).map(|s| s.id_str.clone()),
            ConsoleTargetKind::Coupler => organ.couplers.get(index).map(|c| c.id.clone()),
            ConsoleTargetKind::Combination => organ.combinations.get(index).map(|c| c.id.clone()),
            ConsoleTargetKind::Switch => organ.switches.get(index).map(|s| s.id.clone()),
            // They aren't switched, but played or moved
            ConsoleTargetKind::Manual | ConsoleTargetKind::Enclosure => None,
        }
    }

    /// Only one thing can wait for the next event.
    pub fn cancel_other_learning(&mut self) {
        if self.console_learn.is_some() {
            self.cancel_console_learn();
            self.update_assigned_inputs();
            self.ws_broadcast(WsMessage::ConsoleChanged);
        }
    }

    /// Remembered for the learn windows and the triggers that load an organ.
    fn remember_event(&mut self, event: &MidiEventSpec) {
        if !self.is_learning_control() {
            self.last_midi_event_received = Some((event.clone(), Instant::now()));
        }
    }

    /// The definition id of a console element, which bindings are stored under.
    fn console_target_id(&self, kind: &ConsoleTargetKind, index: usize) -> Option<String> {
        match kind {
            ConsoleTargetKind::Stop => self.organ.stops.get(index).map(|s| s.id_str.clone()),
            ConsoleTargetKind::Coupler => self.organ.couplers.get(index).map(|c| c.id.clone()),
            ConsoleTargetKind::Combination => {
                self.organ.combinations.get(index).map(|c| c.id.clone())
            }
            ConsoleTargetKind::Switch => self.organ.switches.get(index).map(|s| s.id.clone()),
            ConsoleTargetKind::Manual => self.organ.manuals.get(index).map(|m| m.id.clone()),
            ConsoleTargetKind::Enclosure => self.organ.enclosures.get(index).map(|e| e.id.clone()),
        }
    }

    pub fn console_target_name(&self, kind: &ConsoleTargetKind, index: usize) -> Option<String> {
        match kind {
            ConsoleTargetKind::Stop => self.organ.stops.get(index).map(|s| s.name.clone()),
            ConsoleTargetKind::Coupler => self.organ.couplers.get(index).map(|c| c.name.clone()),
            ConsoleTargetKind::Combination => {
                self.organ.combinations.get(index).map(|c| c.name.clone())
            }
            ConsoleTargetKind::Switch => self.organ.switches.get(index).map(|s| s.name.clone()),
            ConsoleTargetKind::Manual => self.organ.manuals.get(index).map(|m| m.name.clone()),
            ConsoleTargetKind::Enclosure => {
                self.organ.enclosures.get(index).map(|e| e.name.clone())
            }
        }
    }

    /// Saves the MIDI bindings in the background (not at all in tests).
    pub fn save_midi_control_map(&self) {
        if self.console_settings_path.is_some() {
            let _ = self.midi_control_map_tx.send(self.midi_control_map.clone());
        }
    }

    /// Processes an incoming TuiMessage, updates state, and sends AppMessages.
    /// This is the core message-handling logic for both UIs.
    pub fn handle_tui_message(
        &mut self,
        msg: TuiMessage,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        match msg {
            TuiMessage::ForceClose => {}
            // --- Raw MIDI events ---
            TuiMessage::MidiNoteOn(note, vel, source) => {
                let channel = source.channel;
                // Create Spec
                let spec = MidiEventSpec::Note {
                    channel,
                    note,
                    is_note_off: false,
                };

                // MIDI control learning / Organ switching detection
                self.remember_event(&spec);

                // Check if this triggers any stop changes
                let keyboard = source.keyboard.as_ref();
                if source.has_controls && self.run_midi_bindings(&spec, keyboard, audio_tx)? {
                    return Ok(());
                }

                let manuals = self.manuals_for(&source);
                if source.keyboard.is_none() {
                    for manual in self.held_file_keys.press(channel, note, manuals.clone()) {
                        self.console.file_key_up(manual, note);
                    }
                }
                for manual in manuals {
                    match source.keyboard {
                        Some(_) => self.console.key_down(manual, note, vel),
                        None => self.console.file_key_down(manual, note, vel),
                    }
                }
                self.sync_console(audio_tx);
            }
            TuiMessage::MidiNoteOff(note, source) => {
                let channel = source.channel;
                // Create Spec
                let spec = MidiEventSpec::Note {
                    channel,
                    note,
                    is_note_off: true,
                };

                // MIDI control learning / Organ switching detection
                self.remember_event(&spec);

                // Check if this triggers any stop changes
                let keyboard = source.keyboard.as_ref();
                if source.has_controls && self.run_midi_bindings(&spec, keyboard, audio_tx)? {
                    return Ok(());
                }

                self.release_key(note, &source, audio_tx);
            }
            TuiMessage::MidiPortsChanged(ports, new_ports) => {
                self.find_keyboards_again(&ports, &new_ports, audio_tx);
            }
            TuiMessage::ReverbFailed(path, reason) => {
                // Another one may have been chosen in the meantime
                if self.reverb_file.as_ref() == Some(&path) {
                    self.reverb_file = None;
                    self.reverb_choice = None;
                    update_settings_later(move |settings| {
                        settings.ir_file.take_if(|file| *file == path);
                    });
                }
                self.add_midi_log(format!("Reverb failed: {}", reason));
                self.ws_broadcast(WsMessage::AudioChanged);
                self.ws_broadcast(WsMessage::ReverbFailed { reason });
            }
            TuiMessage::AudioRecordingDone(number, result) => {
                // Another one may have been started in the meantime
                if result.is_err() && number == self.audio_recording_number {
                    self.is_recording_audio = false;
                    self.recording_changed();
                }
                self.report_recording(RecordingKind::Audio, result);
            }
            TuiMessage::MidiRecordingDone(result) => {
                self.report_recording(RecordingKind::Midi, result)
            }
            TuiMessage::MidiSysEx(data) => {
                // Create Spec
                let spec = MidiEventSpec::SysEx(data.clone());

                // Store for "Learn" UI and Organ Switching
                if !self.is_learning_control() {
                    self.last_sysex = Some(data); // Kept for legacy if needed
                }
                self.remember_event(&spec);

                // Check if this SysEx triggers any stop changes (e.g. Stop Toggle via SysEx)
                if self.run_midi_bindings(&spec, None, audio_tx)? {
                    return Ok(());
                }
            }
            TuiMessage::MidiControlChange(controller, value, source) => {
                let is_pedal = self.handle_control_change(controller, value, &source, audio_tx);
                if is_pedal || !is_button_controller(controller) {
                    return Ok(());
                }
                let channel = source.channel;
                let Some(keyboard) = source.keyboard else {
                    return Ok(());
                };
                if self.controller_buttons.is_pressed(keyboard, controller, value) {
                    let spec = MidiEventSpec::Controller {
                        channel,
                        controller,
                    };
                    self.remember_event(&spec);
                    self.run_midi_bindings(&spec, None, audio_tx)?;
                }
            }
            TuiMessage::MidiProgram(program, source) => {
                let channel = source.channel;
                let spec = MidiEventSpec::Program { channel, program };
                self.remember_event(&spec);
                self.run_midi_bindings(&spec, None, audio_tx)?;
            }
            TuiMessage::MidiChannelNotesOff(source) if source.keyboard.is_none() => {
                self.release_file_keys(Some(source.channel), audio_tx);
            }
            TuiMessage::MidiChannelNotesOff(source) => {
                for manual in self.console.manuals_for(&source) {
                    self.console.release_manual(manual);
                }
                self.sync_console(audio_tx);
            }

            // --- Other TUI messages ---
            TuiMessage::CpuLoadUpdate(cpu_load) => self.cpu_load = cpu_load,
            TuiMessage::ActiveVoicesUpdate(count) => self.active_voice_count = count,
            TuiMessage::AudioUnderrun => self.last_underrun = Some(Instant::now()),
            TuiMessage::MidiLog(log) => self.add_midi_log(log),
            TuiMessage::Error(err) => self.error_msg = Some(err),
            TuiMessage::TuiNoteOn(note, channel, start_time) => {
                self.handle_tui_note_on(note, channel, start_time)
            }
            TuiMessage::TuiNoteOff(note, channel, end_time) => {
                self.handle_tui_note_off(note, channel, end_time)
            }
            TuiMessage::TuiAllNotesOff => self.handle_tui_all_notes_off(),
            TuiMessage::FromMidiFile(playback, message) => {
                if playback == self.midi_playback {
                    self.handle_tui_message(*message, audio_tx)?;
                }
            }
            TuiMessage::MidiProgress(seconds) => {
                if seconds != self.midi_current_time_secs {
                    self.set_midi_file_position(seconds);
                    self.refresh_lcds();
                }
            }
            TuiMessage::MidiPlaybackFinished => self.stop_midi_file(audio_tx),
        }
        Ok(())
    }

    /// Releases a key where it was pressed.
    fn release_key(&mut self, note: u8, source: &MidiSource, audio_tx: &Sender<AppMessage>) {
        if source.keyboard.is_none() {
            let manuals = self.held_file_keys.release(source.channel, note);
            for manual in manuals.unwrap_or_default() {
                self.console.file_key_up(manual, note);
            }
        } else {
            for manual in self.manuals_for(source) {
                self.console.key_up(manual, note);
            }
        }
        self.sync_console(audio_tx);
    }

    pub fn get_stop_activity_label(&self, active: bool) -> String {
        if active {
            "*".to_string()
        } else {
            " ".to_string()
        }
    }

    /// Plays the chosen manual with the computer keyboard.
    pub fn handle_keyboard_note(&mut self, note: u8, velocity: u8, audio_tx: &Sender<AppMessage>) {
        self.play_manual_key(self.keyboard_manual, note, velocity, audio_tx);
    }

    pub fn add_midi_log(&mut self, msg: String) {
        if self.midi_log.len() == MIDI_LOG_CAPACITY {
            self.midi_log.pop_front();
        }
        self.midi_log.push_back(msg);
        self.refresh_lcds();
    }

    pub fn handle_tui_note_on(&mut self, note: u8, channel: u8, start_time: Instant) {
        let played_note = PlayedNote {
            note,
            channel,
            start_time,
            end_time: None,
        };
        self.currently_playing_notes
            .insert(note, played_note.clone());
        self.active_midi_notes.insert((channel, note), played_note);
    }

    pub fn handle_tui_note_off(&mut self, note: u8, channel: u8, end_time: Instant) {
        let mut found = None;
        let mut to_reinsert = Vec::new();

        if let Some(mut played_note) = self.active_midi_notes.remove(&(channel, note)) {
            played_note.end_time = Some(end_time);
            self.finished_notes_display.push_back(played_note);
        }

        for (n, mut played_note) in self.currently_playing_notes.drain() {
            if n == note && played_note.channel == channel && found.is_none() {
                played_note.end_time = Some(end_time);
                self.finished_notes_display.push_back(played_note);
                found = Some(n);
            } else {
                to_reinsert.push((n, played_note));
            }
        }

        for (n, played_note) in to_reinsert {
            self.currently_playing_notes.insert(n, played_note);
        }
    }

    pub fn handle_tui_all_notes_off(&mut self) {
        let now = Instant::now();
        self.active_midi_notes.clear();
        for (_, mut played_note) in self.currently_playing_notes.drain() {
            played_note.end_time = Some(now);
            self.finished_notes_display.push_back(played_note);
        }
    }

    /// The names of the combinations on the function keys.
    pub fn list_function_keys(&self) -> [Option<String>; FUNCTION_KEY_COUNT] {
        std::array::from_fn(|slot| {
            let combination = self.combinations.numbered.get(&(slot as u16 + 1))?;
            let default_name = || t!("gui.default_preset_name_fmt", num = slot + 1).to_string();
            let name = Some(combination.name.clone()).filter(|name| !name.is_empty());
            Some(name.unwrap_or_else(default_name))
        })
    }

    pub fn combinations_view(&self) -> CombinationsView {
        let numbered = self.combinations.numbered.iter();
        let has_changed = |called: &SavedCombination| *called != self.capture_registration();
        CombinationsView {
            is_setting: self.console.capture_armed,
            typed: self.typed_number.digits().to_string(),
            current: self.current_combination,
            is_changed: self.called_registration.as_ref().is_some_and(has_changed),
            numbered: numbered
                .map(|(&number, combination)| CombinationItem {
                    number,
                    name: combination.name.clone(),
                })
                .collect(),
            general_count: self.combinations.general_count,
            divisionals: (0..self.organ.manuals.len())
                .map(|manual| self.divisionals_view(manual))
                .collect(),
        }
    }

    fn divisionals_view(&self, manual: usize) -> DivisionalsView {
        let id = &self.organ.manuals[manual].id;
        let current = self.current_divisionals.get(id);
        let saved = self.combinations.divisionals.get(id);
        let counts = &self.combinations.divisional_counts;
        DivisionalsView {
            manual: id.clone(),
            count: counts.get(id).copied().unwrap_or_default(),
            saved: saved
                .into_iter()
                .flat_map(|all| all.keys().copied())
                .collect(),
            current: current.map(|(number, _)| *number),
            is_changed: current.is_some_and(|(_, called)| *called != self.capture_manual(manual)),
        }
    }

    /// Calls a combination of one manual, or saves it after "Set".
    fn press_divisional(
        &mut self,
        id: String,
        number: u8,
        is_setting: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let manual = self.organ.manuals.iter().position(|m| m.id == id);
        let manual = manual.context("the organ has no such manual")?;
        ensure!(
            (1..=MAX_BUTTONS).contains(&number),
            "there is no such button"
        );
        if is_setting {
            let combination = self.capture_manual(manual);
            let divisionals = self.combinations.divisionals.entry(id.clone());
            divisionals.or_default().insert(number, combination);
            self.combinations_changed();
        } else {
            let saved = self.combinations.divisionals.get(&id);
            let saved = saved.and_then(|all| all.get(&number)?.console.clone());
            let Some(saved) = saved else {
                return Ok(());
            };
            let elements = saved.list_divisional_elements(&self.organ, manual);
            self.recall(elements, audio_tx);
        }
        let current = (number, self.capture_manual(manual));
        self.current_divisionals.insert(id, current);
        Ok(())
    }

    fn capture_manual(&self, manual: usize) -> SavedCombination {
        let tremulants = &self.active_tremulants;
        let registration = self
            .console
            .divisional_registration(&self.organ, manual, tremulants);
        SavedCombination {
            console: Some(registration),
            ..Default::default()
        }
    }

    /// Has to be called after every change of the combinations.
    pub fn combinations_changed(&mut self) {
        let _ = self.combinations_tx.send(self.combinations.clone());
        self.refresh_lcds();
        self.ws_broadcast(WsMessage::CombinationsChanged);
    }

    fn capture_registration(&self) -> SavedCombination {
        let console = &self.console;
        let registration = console.current_registration(&self.organ, &self.active_tremulants);
        SavedCombination {
            console: Some(registration),
            ..Default::default()
        }
    }

    /// Remembers which number the registration has from now on.
    fn set_current_combination(&mut self, number: Option<u16>) {
        self.current_combination = number;
        self.called_registration = number.map(|_| self.capture_registration());
    }

    /// Saves the registration as it is now. Without a name, an existing one is kept.
    pub fn save_combination(&mut self, number: u16, name: Option<String>) {
        let mut combination = self.capture_registration();
        let old = self.combinations.numbered.remove(&number);
        combination.name = name.or(old.map(|c| c.name)).unwrap_or_default();
        self.combinations.numbered.insert(number, combination);
        self.set_current_combination(Some(number));
        self.console.capture_armed = false;
        self.typed_number = TypedNumber::default();
        self.add_midi_log(format!("Combination {:03} saved", number));
        self.combinations_changed();
        // "Set" is off now
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }

    /// Returns false if nothing is saved under this number.
    pub fn rename_combination(&mut self, number: u16, name: String) -> bool {
        let Some(combination) = self.combinations.numbered.get_mut(&number) else {
            return false;
        };
        combination.name = name;
        self.combinations_changed();
        true
    }

    /// Returns false if nothing is saved under this number.
    pub fn delete_combination(&mut self, number: u16) -> bool {
        if self.combinations.numbered.remove(&number).is_none() {
            return false;
        }
        if self.current_combination == Some(number) {
            self.set_current_combination(None);
        }
        self.add_midi_log(format!("Combination {:03} deleted", number));
        self.combinations_changed();
        true
    }

    /// Returns false if nothing is saved under this number.
    pub fn call_combination(&mut self, number: u16, audio_tx: &Sender<AppMessage>) -> Result<bool> {
        self.console.capture_armed = false;
        self.typed_number = TypedNumber::default();
        self.announce_button();
        let Some(combination) = self.combinations.numbered.get(&number).cloned() else {
            self.add_midi_log(format!("Combination {:03} is empty", number));
            return Ok(false);
        };
        match &combination.console {
            // Others stay as they are, e.g. the blower
            Some(saved) if saved.switches.is_some() || self.organ.switches.is_empty() => {
                self.recall(saved.list_general_elements(&self.organ), audio_tx);
            }
            // One from an older version only tells which knobs were drawn
            Some(saved) => {
                let registration = self.registration_from_saved(saved);
                self.apply_registration(&registration, &BTreeSet::new(), audio_tx);
            }
            None => {
                let registration = self.registration_from_channels(&combination)?;
                self.apply_registration(&registration, &BTreeSet::new(), audio_tx);
            }
        }
        self.set_current_combination(Some(number));
        self.current_divisionals.clear();
        let label = format!("{:03} {}", number, combination.name);
        self.last_recalled_preset_name = label.trim_end().to_string();
        self.add_midi_log(format!("Combination {}", self.last_recalled_preset_name));
        self.refresh_lcds();
        Ok(true)
    }

    /// Changes the pieces and concerts. If the current section gets another number, it is called.
    pub fn edit_concerts<T>(
        &mut self,
        edit: impl FnOnce(&mut Concerts) -> T,
        audio_tx: &Sender<AppMessage>,
    ) -> T {
        let find_current = |concerts: &Concerts| {
            let place = concerts.place.filter(|_| !concerts.is_after)?;
            Some((place, concerts.find_section(place)?.number))
        };
        let before = find_current(&self.concerts);
        let result = edit(&mut self.concerts);
        self.concerts_changed();
        if let (Some(before), Some(after)) = (before, find_current(&self.concerts))
            && before.0 == after.0
            && before.1 != after.1
        {
            // The change is saved, whether it can be called or not
            let called = self.call_combination(after.1, audio_tx);
            self.log_button_error(called.map(|_| ()));
        }
        result
    }

    /// Has to be called after every change of the pieces and concerts.
    pub fn concerts_changed(&self) {
        let _ = self.concerts_tx.send(self.concerts.clone());
        self.ws_broadcast(WsMessage::ConcertsChanged);
    }

    /// Moves the place in the concert and returns the number of the section there.
    fn move_in_concert(&mut self, place: Place) -> Result<u16> {
        ensure!(self.concerts.go_to(place), "there is no such section");
        self.concerts_changed();
        let section = self.concerts.find_section(place);
        let (name, number) = section
            .map(|s| (s.name.clone(), s.number))
            .unwrap_or_default();
        // The window has no other view of it
        self.add_midi_log(format!("Concert: {} ({:03})", name, number));
        Ok(number)
    }

    /// Calls the combination of a section. From then on "Next" follows the program.
    /// The place also moves if the combination is empty or can't be called, so that it can go on.
    pub fn go_to_section(&mut self, place: Place, audio_tx: &Sender<AppMessage>) -> Result<()> {
        let number = self.move_in_concert(place)?;
        self.call_combination(number, audio_tx).map(|_| ())
    }

    /// Does what the button does on a real organ. "Set" stays on until something is saved.
    pub fn press_button(
        &mut self,
        button: CombinationButton,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        let result = self.press_combination_button(button, audio_tx);
        // Also after an error, the press has ended "Set"
        self.announce_button();
        result
    }

    fn announce_button(&mut self) {
        self.ws_broadcast(WsMessage::CombinationsChanged);
        self.ws_broadcast(WsMessage::ConsoleChanged);
    }

    fn log_button_error(&mut self, result: Result<()>) {
        if let Err(e) = result {
            self.add_midi_log(t!("errors.recall_preset_fail", err = e).to_string());
        }
    }

    /// An error must not keep the caller from handling the note that pressed the button.
    pub fn press_button_or_log(
        &mut self,
        button: CombinationButton,
        audio_tx: &Sender<AppMessage>,
    ) {
        let result = self.press_button(button, audio_tx);
        self.log_button_error(result);
    }

    pub fn press_key_or_log(&mut self, key: egui::Key, audio_tx: &Sender<AppMessage>) {
        let result = self.press_key(key, audio_tx);
        self.log_button_error(result);
    }

    /// Calls the saved number that is so many steps away, or the last one in this direction.
    /// If it can't be called in this mode, one behind it is, or else one on the way.
    /// While a concert runs, the steps are those of its program.
    fn step_combinations(&mut self, steps: i32, audio_tx: &Sender<AppMessage>) -> Result<()> {
        if self.concerts.place.is_some() {
            let Some(place) = self.concerts.find_step(steps) else {
                self.add_midi_log("Concert: there is no other section".to_string());
                return Ok(());
            };
            return self.go_to_section(place, audio_tx);
        }
        let numbers = self
            .combinations
            .list_from(self.current_combination, steps > 0);
        let skipped = (steps.unsigned_abs() as usize)
            .min(numbers.len())
            .saturating_sub(1);
        let mut refused = Vec::new();
        let (on_the_way, others) = numbers.split_at(skipped);
        for &number in others.iter().chain(on_the_way.iter().rev()) {
            match self.call_combination(number, audio_tx) {
                Ok(_) => {
                    for (number, e) in refused {
                        self.add_midi_log(format!("Combination {:03} skipped: {}", number, e));
                    }
                    return Ok(());
                }
                Err(e) => refused.push((number, e)),
            }
        }
        refused.into_iter().next().map_or(Ok(()), |(_, e)| Err(e))
    }

    fn press_combination_button(
        &mut self,
        button: CombinationButton,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        use CombinationButton::*;
        let was_setting = std::mem::take(&mut self.console.capture_armed);
        let typed = std::mem::take(&mut self.typed_number);
        let current = self.current_combination;
        match button {
            Set => self.console.capture_armed = !was_setting,
            Digit { digit } => {
                self.typed_number = typed;
                match self.typed_number.push(digit) {
                    Some(number) => self.press_number(number, was_setting, audio_tx)?,
                    None => self.console.capture_armed = was_setting,
                }
            }
            Backspace => {
                self.typed_number = typed;
                self.typed_number.erase_last();
                self.console.capture_armed = was_setting;
            }
            Number { number } => self.press_number(number, was_setting, audio_tx)?,
            Divisional { manual, number } => {
                self.press_divisional(manual, number, was_setting, audio_tx)?
            }
            // Saves on the number that the button would call
            Next | Previous if was_setting && self.concerts.place.is_some() => {
                let steps = if button == Next { 1 } else { -1 };
                let place = self.concerts.find_step(steps);
                let number = self.move_in_concert(place.context("there is no other section")?)?;
                self.save_combination(number, None);
            }
            Next if was_setting => {
                let free = self.combinations.find_free(current);
                self.save_combination(free.context("no free number is left")?, None);
            }
            Previous if was_setting => {
                let previous = self.combinations.list_from(current, false);
                let number = previous
                    .first()
                    .context("there is no number before this one")?;
                self.save_combination(*number, None);
            }
            Next => self.step_combinations(1, audio_tx)?,
            Previous => self.step_combinations(-1, audio_tx)?,
            // Only leaves what was started
            Cancel if was_setting || !typed.digits().is_empty() => {}
            Cancel => {
                self.cancel_console(audio_tx);
                self.set_current_combination(None);
                self.current_divisionals.clear();
            }
        }
        Ok(())
    }

    fn press_number(
        &mut self,
        number: u16,
        is_setting: bool,
        audio_tx: &Sender<AppMessage>,
    ) -> Result<()> {
        ensure!(number <= MAX_NUMBER, "the numbers end at {}", MAX_NUMBER);
        if is_setting {
            self.save_combination(number, None);
        } else {
            self.call_combination(number, audio_tx)?;
        }
        Ok(())
    }

    /// What a combination that an older version saved by MIDI channel means: the
    /// stops that any channel played. Couplers and tremulants stay as they are.
    fn registration_from_channels(&self, combination: &SavedCombination) -> Result<Registration> {
        let organ = &self.organ;
        let channels = combination.stop_channels.iter();
        let played = channels.filter(|(_, channels)| !channels.is_empty());
        let mut stops: BTreeSet<usize> = played.map(|(&index, _)| index).collect();
        ensure!(!stops.is_empty(), "it has no stops");
        let fits = combination
            .stop_channels
            .keys()
            .all(|&i| i < organ.stops.len());
        ensure!(fits, "it was made for another version of this organ");

        let mut switches = self.console.engaged_switches.clone();
        // Not those that do more than that, e.g. the blower
        let others = organ.couplers.iter().filter_map(|c| c.knob);
        let others = others.chain(organ.tremulants.values().filter_map(|t| t.knob));
        let others: BTreeSet<usize> = others.collect();
        for knob in organ.stops.iter().filter_map(|stop| stop.knob) {
            let switch = &organ.switches[knob];
            let is_only_its = !switch.default_engaged && !others.contains(&knob);
            if switch.cancel_state == Some(false) && is_only_its {
                switches.remove(&knob);
            }
        }
        for stop in stops.iter().map(|&index| &organ.stops[index]) {
            switches.extend(stop.knob);
            if let Some(logic) = &stop.follows
                && organ.switch_network.is_none()
            {
                turn_on(&organ.switches, logic, &mut switches);
            }
        }
        let all = organ.stops.iter().enumerate();
        stops.extend(all.filter(|(_, s)| s.default_engaged).map(|(i, _)| i));
        Ok(Registration {
            stops,
            couplers: self.console.engaged_couplers.clone(),
            tremulants: self.active_tremulants.clone(),
            switches,
        })
    }

    pub fn update_piano_roll_state(&mut self) {
        let now = Instant::now();

        // Remove notes that are entirely off-screen
        let oldest_time_to_display = now
            .checked_sub(self.piano_roll_display_duration)
            .unwrap_or(Instant::now()); // Safely get the boundary

        while let Some(front_note) = self.finished_notes_display.front() {
            // A note is off-screen if its end_time is older than the oldest_time_to_display
            let is_off_screen = front_note.end_time.map_or(
                false, // Still playing (shouldn't be in this queue, but handle defensively)
                |et| et < oldest_time_to_display, // Finished, and ended too long ago
            );

            if is_off_screen {
                self.finished_notes_display.pop_front();
            } else {
                break; // Stop when we find a note that's still on screen
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::concerts::{ProgramEntry, Section};
    use crate::control_learning::LearningState;
    use crate::organ::{Combination, CombinationKind, Coupler, Division, Manual};
    use crate::organ_switches::{Switch, SwitchFunction, SwitchLogic};
    use crate::test_support::*;
    use std::sync::mpsc;

    fn setup() -> (TempDir, AppState, mpsc::Receiver<AppMessage>, Sender<AppMessage>) {
        let dir = TempDir::new("state");
        let organ = build_fixture_organ(dir.path(), FixtureMode::Streaming);
        let mut state =
            AppState::new(Arc::new(organ), "test-fixture", 0.5, 64, KeyboardLayout::Qwerty)
                .unwrap();
        // Never inherit bindings from, or write registrations to, the
        // developer's own config directory.
        state.midi_control_map = MidiControlMap::default();
        state.combinations = Combinations::default();
        state.combinations_tx = mpsc::channel().0;
        state.concerts = Concerts::default();
        state.concerts_tx = mpsc::channel().0;
        state.midi_control_map_tx = mpsc::channel().0;
        state.organ_state_tx = mpsc::channel().0;
        state.console_settings_path = None;
        let (tx, rx) = mpsc::channel();
        (dir, state, rx, tx)
    }

    fn drain(rx: &mpsc::Receiver<AppMessage>) -> Vec<String> {
        let name = |stop: usize| ["Stop A", "Stop B", "Stop C", "Stop D"][stop];
        let mut out: Vec<String> = rx
            .try_iter()
            .map(|m| match m {
                AppMessage::NoteOn(n, _, s) => format!("on {} {}", n, name(s)),
                AppMessage::NoteOff(n, s) => format!("off {} {}", n, name(s)),
                other => format!("{:?}", other),
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn drawn_stops_follow_held_notes() {
        let (_d, mut state, rx, tx) = console_setup();
        note_on(&mut state, &tx, 60, 0);
        note_on(&mut state, &tx, 64, 0);
        assert!(drain(&rx).is_empty());

        // Drawing a stop while keys are held starts them.
        let set = |on| ConsoleAction::SetStop { index: 0, on };
        state.console_action(set(true), &tx);
        assert_eq!(drain(&rx), ["on 60 Stop A", "on 64 Stop A"]);
        // Setting the same state again is a no-op.
        state.console_action(set(true), &tx);
        assert!(drain(&rx).is_empty());
        state.console_action(set(false), &tx);
        assert_eq!(drain(&rx), ["off 60 Stop A", "off 64 Stop A"]);

        state.console_action(set(true), &tx);
        drain(&rx);
        state
            .handle_tui_message(TuiMessage::MidiChannelNotesOff(0.into()), &tx)
            .unwrap();
        assert_eq!(drain(&rx), ["off 60 Stop A", "off 64 Stop A"]);
    }

    #[test]
    fn web_clients_hear_of_held_keys() {
        let (_d, mut state, _rx, tx) = console_setup();
        note_on(&mut state, &tx, 60, 0);
        let sender = HeldKeysSender::default();
        let mut keys = sender.subscribe();
        state.set_held_keys_sender(sender);
        assert_eq!(keys.borrow_and_update()[0], BTreeSet::from([60]));
        state.play_manual_key(0, 64, 100, &tx);
        assert_eq!(keys.borrow_and_update()[0], BTreeSet::from([60, 64]));
        // Nothing new
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, &tx);
        assert!(!keys.has_changed().unwrap());
        state.panic(&tx);
        assert!(keys.borrow_and_update().iter().all(BTreeSet::is_empty));
    }

    #[test]
    fn an_added_manual_draws_its_stops_on_its_own() {
        let (_d, mut state, rx, tx) = console_setup();
        let stop = |index| ConsoleAction::ToggleStop { index };
        // The player wants no channel to play the first one
        state.console.manual_channels[0] = None;
        let id = state.add_manual("Solo".into(), &tx);
        let index = 2;
        assert_eq!(state.organ.manuals[index].id, id);
        assert_eq!(state.console.manual_channels[0], None);
        assert!(state.console.manual_channels[index].is_some());
        let name = Some("No".to_string());
        assert!(state.change_manual("0", name, None, &tx).is_err());
        let unknown = Some([7].into());
        assert!(state.change_manual(&id, None, unknown, &tx).is_err());
        let picked = Some([0, 1].into());
        state.change_manual(&id, None, picked, &tx).unwrap();
        let view = state.console_view();
        assert_eq!(view.manuals[2].picked_stops, [0, 1]);
        let knobs: Vec<usize> = view.manuals[2].stops.iter().map(|s| s.index).collect();
        assert_eq!(knobs, [2, 3]);
        drain(&rx);

        state.console_action(stop(knobs[0]), &tx);
        state.play_manual_key(0, 60, 100, &tx);
        assert!(drain(&rx).is_empty());
        state.play_manual_key(index, 60, 100, &tx);
        assert_eq!(drain(&rx), ["on 60 Stop A"]);
        // The same pipe isn't started again, and sounds as long as either manual holds it
        state.console_action(stop(0), &tx);
        state.play_manual_key(index, 60, 0, &tx);
        assert!(drain(&rx).is_empty());
        state.play_manual_key(0, 60, 0, &tx);
        assert_eq!(drain(&rx), ["off 60 Stop A"]);

        // Both are found again after a restart
        let mut saved = ConsoleSettings::default();
        state.console.store(&state.organ, &mut saved);
        let json = serde_json::to_string(&saved).unwrap();
        let saved: ConsoleSettings = serde_json::from_str(&json).unwrap();
        let organ = state.organ.with_additions(&Default::default());
        assert_eq!((organ.manuals.len(), organ.stops.len()), (2, 2));
        let organ = organ.with_additions(&saved.layout);
        let channels = state.console.manual_channels.clone();
        let console = ConsoleState::new(&organ, &saved);
        assert_eq!(console.engaged_stops, [0, 2].into());
        assert_eq!(console.manual_channels, channels);
    }

    #[test]
    fn removing_a_manual_moves_the_others_up() {
        let (_d, mut state, rx, tx) = console_setup();
        for (stop, name) in ["A", "B"].into_iter().enumerate() {
            let id = state.add_manual(name.into(), &tx);
            let stops = Some([stop].into());
            state.change_manual(&id, None, stops, &tx).unwrap();
        }
        let of_b = state.console_view().manuals[3].stops[0].index;
        state.console_action(
            ConsoleAction::SetStop {
                index: of_b,
                on: true,
            },
            &tx,
        );
        let divisional = |manual: &str| CombinationButton::Divisional {
            manual: manual.into(),
            number: 1,
        };
        for manual in ["added1", "added2"] {
            state.press_button(CombinationButton::Set, &tx).unwrap();
            state.press_button(divisional(manual), &tx).unwrap();
        }
        state.set_divisional_count("added1", 4).unwrap();
        let order = ["added2", "1", "added1", "0"].map(String::from);
        state.set_manual_order(order.into()).unwrap();
        // The player has sent a channel of a file to the first one, and silenced another
        state.midi_file_manuals = [(0, Some(2)), (1, Some(3)), (2, None)].into();
        state.is_midi_file_recording = true;
        state.play_manual_key(3, 60, 100, &tx);
        drain(&rx);

        state.remove_manual("added1", &tx).unwrap();
        // Another page may still show it
        assert!(state.remove_manual("added1", &tx).is_err());
        assert!(state.remove_manual("1", &tx).is_err());
        assert_eq!(state.midi_file_manuals, [(1, Some(2)), (2, None)].into());
        // No key hangs, and the stop is still drawn
        assert_eq!(drain(&rx), ["off 60 Stop B"]);
        let view = state.console_view();
        assert_eq!(view.manuals.len(), 3);
        assert!(view.manuals[2].name == "B" && view.manuals[2].stops[0].active);
        assert_eq!(view.manual_order, [2, 1, 0]);
        assert!(state.press_button(divisional("added1"), &tx).is_err());
        assert_eq!(state.combinations.divisionals.len(), 1);
        assert!(state.combinations.divisional_counts.is_empty());
        state.play_manual_key(2, 60, 100, &tx);
        assert_eq!(drain(&rx), ["on 60 Stop B"]);
        // What was saved for the first one must not come back with a new one
        state.add_manual("C".into(), &tx);
        assert_eq!(state.organ.manuals[3].id, "added3");

        // In a file from elsewhere the channel goes to the manual that suits it
        state.is_midi_file_recording = false;
        state.midi_file_channels = vec![FileChannel {
            channel: 0,
            ..Default::default()
        }];
        state.midi_file_manuals = [(0, Some(3)), (2, None)].into();
        state.remove_manual("added3", &tx).unwrap();
        let usual = suggest_file_manuals(&state.organ, &state.midi_file_channels);
        assert!(usual[&0].is_some());
        assert_eq!(state.midi_file_manuals, [(0, usual[&0]), (2, None)].into());
    }

    #[test]
    fn a_crescendo_pedal_adds_to_the_drawn_stops() {
        use crate::crescendo::StepTarget;
        let (_d, mut state, rx, tx) = console_setup();
        let own = state.organ.enclosures.len();
        let id = state.add_pedal("Crescendo".into(), &tx);
        let solo = state.add_manual("Solo".into(), &tx);
        state
            .change_manual(&solo, None, Some([1].into()), &tx)
            .unwrap();
        let copy = state.organ.stops[2].id_str.clone();
        let ids = [0, 1].map(|index| state.organ.stops[index].id_str.clone());
        state.change_pedal(&id, None, Some(4), &tx).unwrap();
        let mut set = |target, step| state.set_step(&id, step, target, true, &tx);
        set(StepTarget::Stop(&ids[1]), 2).unwrap();
        set(StepTarget::Coupler("c1"), 3).unwrap();
        set(StepTarget::Stop(&copy), 4).unwrap();
        for wrong in [StepTarget::Stop("none"), StepTarget::Coupler("none")] {
            assert!(set(wrong, 1).is_err());
        }
        assert!(set(StepTarget::Stop(&ids[1]), 5).is_err());

        state.play_manual_key(0, 60, 100, &tx);
        state.console_action(ConsoleAction::ToggleStop { index: 0 }, &tx);
        assert_eq!(drain(&rx), ["on 60 Stop A"]);
        let move_to = |state: &mut AppState, position| {
            let action = ConsoleAction::SetEnclosure {
                index: own,
                position,
            };
            state.console_action(action, &tx);
        };
        // The second step plays a stop of the other manual, the third couples it
        move_to(&mut state, 0.5);
        assert_eq!(drain(&rx), [""; 0]);
        let view = state.console_view();
        let stop = &view.manuals[1].stops[0];
        assert!(stop.is_played && !stop.active);
        assert!(!view.manuals[0].stops[0].is_played);
        move_to(&mut state, 0.75);
        assert_eq!(drain(&rx), ["on 60 Stop B"]);
        assert!(state.console_view().manuals[0].couplers[0].is_played);
        // The drawn stop stays as it was
        move_to(&mut state, 0.0);
        assert_eq!(drain(&rx), ["off 60 Stop B"]);
        assert_eq!(state.console.engaged_stops, [0].into());

        // What is drawn can be taken into a step
        state.take_step(&id, 1, &tx).unwrap();
        let pedal = &state.console.layout.added_pedals[0];
        assert_eq!(pedal.stops[&ids[0]], [1].into());
        state.play_manual_key(0, 60, 0, &tx);
        drain(&rx);

        // It starts closed, and keeps the steps but not those of a manual that is gone
        move_to(&mut state, 1.0);
        let mut saved = ConsoleSettings::default();
        state.console.store(&state.organ, &mut saved);
        assert!(!saved.enclosures.contains_key(&id));
        let console = ConsoleState::new(&state.organ, &saved);
        assert_eq!(console.enclosure_positions[own], 0.0);
        assert_eq!(console.layout, state.console.layout);
        state.remove_manual(&solo, &tx).unwrap();
        assert!(
            !state.console.layout.added_pedals[0]
                .stops
                .contains_key(&copy)
        );
        assert_eq!(state.console.enclosure_positions[own], 1.0);

        state.remove_pedal(&id, &tx).unwrap();
        assert!(state.remove_pedal(&id, &tx).is_err());
        assert_eq!(state.organ.enclosures.len(), own);
        state.play_manual_key(0, 60, 100, &tx);
        assert_eq!(drain(&rx), ["on 60 Stop A"]);
    }

    #[test]
    fn the_steps_of_the_player_replace_the_crescendo_of_the_organ() {
        use crate::crescendo::StepTarget;
        use crate::organ::Enclosure;
        use crate::organ_crescendo::add_crescendos;
        use crate::organ_switches::{Switch, SwitchFunction, SwitchLogic};
        use crate::switch_network::{
            Control, ControlLink, Link, LinkAction, NetworkCombination, Stage, StoredSwitch,
            SwitchNetwork,
        };
        let (_d, mut state, rx, tx) = console_setup();
        let mut organ = state.organ.with_additions(&Default::default());
        // Switch 0 plays the first stop. The crescendo turns the switches 2 and 3 on, which act
        // on the stops through 4 and 5, but only while switch 1 is on.
        let follow = |switch: usize| SwitchLogic {
            switches: vec![switch],
            function: SwitchFunction::Or,
        };
        organ.switches = (0..8).map(|_| Switch::default()).collect();
        organ.stops[0].follows = Some(follow(4));
        organ.stops[0].knob = Some(0);
        organ.stops[1].follows = Some(follow(5));
        organ.stops[1].knob = Some(7);
        let if_enabled = |source, dest| Link {
            source,
            dest,
            source_on: true,
            condition: Some((1, true)),
            reevaluates: true,
            on_activation: LinkAction::Engage,
            on_deactivation: LinkAction::Disengage,
        };
        let links = vec![
            Link::follow(0, 4),
            Link::follow(7, 5),
            if_enabled(2, 4),
            if_enabled(3, 5),
        ];
        // It also turns a tremulant on with switch 11 and a knob, 13, but another knob, 12, off
        let step = |activator, stored: [bool; 5]| NetworkCombination {
            activator,
            can_engage: true,
            can_disengage: true,
            is_stage: true,
            elements: [2, 3, 11, 12, 13]
                .into_iter()
                .zip(stored)
                .map(|(switch, stored)| StoredSwitch {
                    switch,
                    memory: None,
                    stored,
                    inverted: false,
                })
                .collect(),
        };
        organ.switches.extend((0..6).map(|_| Switch::default()));
        for (index, switch) in organ.switches.iter_mut().enumerate() {
            switch.id = index.to_string();
        }
        let combinations = vec![
            step(8, [false; 5]),
            step(9, [true, false, false, false, false]),
            step(10, [true, true, true, false, true]),
        ];
        let stage = |(value, switch)| Stage {
            control: 0,
            value,
            switch,
            engage_rising: true,
            disengage_rising: true,
            engage_falling: true,
            disengage_falling: true,
        };
        let stages = [(0.0, 8), (64.0, 9), (127.0, 10)].map(stage).into();
        let network = SwitchNetwork::new(
            links,
            combinations,
            vec![Control::default(), Control::default()],
            stages,
            vec![ControlLink::new(1, 0)],
            &[0, 1, 7, 12, 13].into(),
        );
        for index in [2, 3, 8, 9, 10, 11] {
            organ.switches[index].is_driven = network.is_driven(index);
            organ.switches[index].is_indicator = true;
        }
        assert!(organ.switches[3].is_driven);
        organ.tremulants.get_mut("001").unwrap().follows = Some(follow(11));
        organ.switch_network = Some(network);
        organ.enclosures.push(Enclosure {
            id: "control0".into(),
            control: Some(0),
            ..Default::default()
        });
        // A slider on a page for the same crescendo
        organ.enclosures.insert(
            1,
            Enclosure {
                id: "control1".into(),
                control: Some(1),
                is_unlisted: true,
                ..Default::default()
            },
        );
        add_crescendos(&mut organ);
        assert_eq!(organ.crescendos[0].id, "control0");
        let ids = [0, 1].map(|index: usize| organ.stops[index].id_str.clone());
        assert_eq!(organ.crescendos.len(), 1);
        let steps = &organ.crescendos[0];
        assert_eq!(
            (steps.scale.step_count, &steps.scale.starts),
            (2, &vec![64, 127])
        );
        assert_eq!(steps.stops[&ids[0]], [1, 2].into());
        assert_eq!(steps.stops[&ids[1]], [2].into());

        let index = organ.enclosures.len() - 1;
        state.console = ConsoleState::new(&organ, &ConsoleSettings::default());
        state.organ = Arc::new(organ);
        let move_to = |state: &mut AppState, position| {
            state.console_action(ConsoleAction::SetEnclosure { index, position }, &tx);
            let mut sent = drain(&rx);
            sent.retain(|message| message.starts_with('o'));
            sent
        };
        let crescendo = |state: &AppState| state.console_view().enclosures[index].crescendo.clone();
        let switch = |state: &mut AppState, on| {
            state.console.set_switch(&state.organ.clone(), 1, on);
            state.follow_switches(&tx);
            state.sync_console(&tx);
            let mut sent = drain(&rx);
            sent.retain(|message| message.starts_with('o'));
            sent
        };
        // The switches of the organ play it
        state.play_manual_key(1, 60, 100, &tx);
        assert!(move_to(&mut state, 1.0).is_empty());
        assert_eq!(switch(&mut state, true), ["on 60 Stop B"]);
        let view = state.console_view();
        assert!(view.manuals[1].stops[0].is_played && !view.manuals[1].stops[0].active);
        assert_eq!(crescendo(&state).unwrap().is_default, Some(true));

        assert!(state.active_tremulants.contains("001"));

        // What can't be changed replaces nothing
        let unknown = StepTarget::Stop("none");
        assert!(state.set_step("control0", 2, unknown, true, &tx).is_err());
        let known = StepTarget::Stop(&ids[1]);
        assert!(state.set_step("control0", 3, known, true, &tx).is_err());
        state.change_pedal("control0", None, Some(2), &tx).unwrap();
        assert_eq!(crescendo(&state).unwrap().is_default, Some(true));

        // A new pedal leaves alone what is drawn while the crescendo is open
        state.console.set_switch(&state.organ.clone(), 12, true);
        let added = state.add_pedal("Mine".into(), &tx);
        state.remove_pedal(&added, &tx).unwrap();
        assert!(state.console.engaged_switches.contains(&12));
        // Only what the player has drawn lasts
        let mut saved = ConsoleSettings::default();
        state.console.store(&state.organ, &mut saved);
        let restored = ConsoleState::new(&state.organ, &saved);
        assert!(state.console.engaged_switches.contains(&13));
        assert!(
            restored.engaged_switches.contains(&12) && !restored.engaged_switches.contains(&13)
        );
        state.play_manual_key(1, 60, 100, &tx);
        drain(&rx);

        // The steps of the player, which start as a copy
        let target = StepTarget::Stop(&ids[1]);
        state.set_step("control0", 2, target, false, &tx).unwrap();
        assert!(drain(&rx).contains(&"off 60 Stop B".to_string()));
        assert_eq!(crescendo(&state).unwrap().is_default, Some(false));
        // What isn't in the table stays with the organ
        assert!(state.active_tremulants.contains("001"));
        assert!(state.console.engaged_switches.is_superset(&[12, 13].into()));
        state.set_step("control0", 1, target, true, &tx).unwrap();
        // It sounds from there on, and the pedal stands at the second step
        assert_eq!(drain(&rx), ["on 60 Stop B"]);
        assert_eq!(move_to(&mut state, 0.0), ["off 60 Stop B"]);
        assert_eq!(move_to(&mut state, 0.5), ["on 60 Stop B"]);
        // The switch of the organ still counts
        assert_eq!(switch(&mut state, false), ["off 60 Stop B"]);
        assert_eq!(switch(&mut state, true), ["on 60 Stop B"]);

        // All that open it start closed
        let mut saved = ConsoleSettings::default();
        state.console.store(&state.organ, &mut saved);
        assert_eq!(saved.enclosures.keys().collect::<Vec<_>>(), ["e1"]);
        let restored = ConsoleState::new(&state.organ, &saved);
        assert!(
            restored
                .engaged_switches
                .is_disjoint(&[2, 3, 9, 10, 11].into())
        );

        state.reset_steps("control0", &tx).unwrap();
        assert_eq!(crescendo(&state).unwrap().is_default, Some(true));
        let mut sent = drain(&rx);
        sent.retain(|message| message.starts_with('o'));
        assert_eq!(sent, ["off 60 Stop B"]);
        assert_eq!(move_to(&mut state, 1.0), ["on 60 Stop B"]);
        assert!(move_to(&mut state, 0.0).len() == 1);
        assert!(!state.console.engaged_switches.contains(&13));
        assert!(state.remove_pedal("control0", &tx).is_err());
        assert!(state.reset_steps("e1", &tx).is_err());
    }

    #[test]
    fn a_divisional_leaves_the_other_manuals_alone() {
        let (_d, mut state, _rx, tx) = console_setup();
        let divisional = CombinationButton::Divisional {
            manual: "0".into(),
            number: 2,
        };
        let set = |index, on| ConsoleAction::SetStop { index, on };
        state.console_action(set(0, true), &tx);
        state.console_action(set(1, true), &tx);
        state.press_button(CombinationButton::Set, &tx).unwrap();
        state.press_button(divisional.clone(), &tx).unwrap();
        assert!(!state.console.capture_armed);
        state.console_action(set(0, false), &tx);
        state.console_action(set(1, false), &tx);
        let great = |state: &AppState| state.combinations_view().divisionals[0].clone();
        let view = great(&state);
        assert!(view.saved == [2] && view.current == Some(2) && view.is_changed);
        state.press_button(divisional, &tx).unwrap();
        assert_eq!(state.console.engaged_stops, [0].into());
        assert!(!great(&state).is_changed);
        // Everything off
        state.press_button(CombinationButton::Cancel, &tx).unwrap();
        assert_eq!(great(&state).current, None);
    }

    #[test]
    fn manuals_and_pedals_are_placed_by_the_player() {
        let (_d, mut state, _rx, tx) = console_setup();
        state.add_manual("Solo".into(), &tx);
        let solo = 2;
        let order = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        state
            .set_manual_order(order(&["added1", "0", "1"]))
            .unwrap();
        // The last one may have been removed on another page
        for wrong in [&["0"][..], &["0", "0", "1"], &["0", "1", "added9"]] {
            assert!(state.set_manual_order(order(wrong)).is_err());
        }
        assert_eq!(state.console_view().manual_order, [solo, 0, 1]);
        // New ones are on top
        state.add_manual("Echo".into(), &tx);
        assert_eq!(state.console_view().manual_order, [solo, 0, 1, 3]);
        state.set_manual_order(Vec::new()).unwrap();
        assert_eq!(state.console_view().manual_order, [0, 1, 2, 3]);
        assert!(state.set_pedal_order(order(&["none"])).is_err());
        let pedal = state.organ.enclosures[0].id.clone();
        state.set_pedal_order(vec![pedal]).unwrap();
        assert!(state.console.layout.pedal_order.is_empty());
    }

    #[test]
    fn a_key_sounds_as_long_as_anything_holds_it() {
        let (_d, mut state, rx, tx) = console_setup();
        let set = ConsoleAction::SetStop { index: 0, on: true };
        state.console_action(set, &tx);
        drain(&rx);
        let keys = |notes: &[u8]| notes.iter().map(|&n| (0, n)).collect::<BTreeSet<_>>();
        let change = |state: &mut AppState, client, before: &[u8], after: &[u8]| {
            state.change_client_keys(client, &keys(before), &keys(after), &tx);
            drain(&rx)
        };
        let sent = change(&mut state, 1, &[], &[60, 64]);
        assert_eq!(sent, ["on 60 Stop A", "on 64 Stop A"]);
        // Another page holds one of them as well
        assert!(change(&mut state, 2, &[], &[60]).is_empty());
        assert_eq!(change(&mut state, 1, &[60, 64], &[]), ["off 64 Stop A"]);
        assert_eq!(change(&mut state, 2, &[60], &[]), ["off 60 Stop A"]);

        // So does a real keyboard
        state.play_manual_key(0, 60, 80, &tx);
        change(&mut state, 1, &[], &[60]);
        assert!(change(&mut state, 1, &[60], &[]).is_empty());
        state.play_manual_key(0, 60, 0, &tx);
        assert_eq!(change(&mut state, 1, &[], &[]), ["off 60 Stop A"]);

        // Panic lets go of all. The first page then can't release the key of the second one.
        change(&mut state, 1, &[], &[60]);
        state.panic(&tx);
        change(&mut state, 1, &[60], &[60]);
        assert_eq!(change(&mut state, 2, &[], &[60]), ["on 60 Stop A"]);
        assert!(change(&mut state, 1, &[60], &[]).is_empty());
        assert_eq!(change(&mut state, 2, &[60], &[]), ["off 60 Stop A"]);
    }

    #[test]
    fn panic_forgets_keys_that_hang() {
        let (_d, mut state, rx, tx) = console_setup();
        let set = |on| ConsoleAction::SetStop { index: 0, on };
        state.console_action(set(true), &tx);
        note_on(&mut state, &tx, 60, 0);
        state.play_manual_key(0, 64, 100, &tx);
        drain(&rx);
        state.panic(&tx);
        let sent = drain(&rx);
        assert_eq!(sent, ["AllNotesOff", "off 60 Stop A", "off 64 Stop A"]);
        assert_eq!(state.console.held_keys(0).count(), 0);

        // They don't come back with the next stop, and can be played again
        state.console_action(set(false), &tx);
        state.console_action(set(true), &tx);
        assert!(drain(&rx).is_empty());
        note_on(&mut state, &tx, 60, 0);
        assert_eq!(drain(&rx), ["on 60 Stop A"]);
    }

    #[test]
    fn a_combination_only_changes_what_differs() {
        let (_d, mut state, rx, tx) = console_setup();
        let mut map = HashMap::new();
        map.insert(1usize, BTreeSet::from([0u8]));
        state.combinations.numbered.insert(3, SavedCombination {
            name: "Flutes".to_string(),
            stop_channels: map,
            console: None,
        });

        for action in [
            ConsoleAction::SetStop { index: 0, on: true },
            ConsoleAction::SetCoupler { index: 0, on: true },
        ] {
            state.console_action(action, &tx);
        }
        state
            .handle_tui_message(TuiMessage::MidiNoteOn(67, 100, 0.into()), &tx)
            .unwrap();
        drain(&rx);

        state.call_combination(3, &tx).unwrap();
        assert_eq!(drain(&rx), ["off 67 Stop A", "on 67 Stop B"]);
        assert_eq!(state.current_combination, Some(3));
        assert_eq!(state.console.engaged_stops, BTreeSet::from([1]));

        // Empty slot and out-of-range slot change nothing.
        state.call_combination(6, &tx).unwrap();
        state.call_combination(41, &tx).unwrap();
        assert!(drain(&rx).is_empty());
    }

    #[test]
    fn computer_keyboard_plays_the_chosen_manual() {
        let (_d, mut state, rx, tx) = console_setup();
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, &tx);
        let note = state.get_keyboard_midi_note(4);
        assert_eq!(note, 52);
        state.handle_keyboard_note(note, 100, &tx);
        assert_eq!(drain(&rx), ["on 52 Stop A"]);
        state.handle_keyboard_note(note, 0, &tx);
        assert_eq!(drain(&rx), ["off 52 Stop A"]);
        assert!(state.active_midi_notes.is_empty());
    }

    /// The fixture organ with a console: manual 0 (channel 1) plays Stop A,
    /// manual 1 (channel 2) plays Stop B, and a coupler adds B to manual 0.
    fn console_setup() -> (TempDir, AppState, mpsc::Receiver<AppMessage>, Sender<AppMessage>) {
        use crate::organ::{Combination, CombinationKind, Coupler, Division, Enclosure, Manual};
        let dir = TempDir::new("console");
        let mut organ = build_fixture_organ(dir.path(), FixtureMode::Streaming);
        for (i, name) in ["Great", "Swell"].iter().enumerate() {
            organ.manuals.push(Manual {
                id: i.to_string(),
                name: name.to_string(),
                short_name: name.to_string(),
                first_midi_note: 36,
                key_count: 61,
                division_indices: vec![i],
                midi_channel_hint: Some(i as u8),
                ..Default::default()
            });
            organ.divisions.push(Division {
                id: i.to_string(),
                name: name.to_string(),
                stop_indices: vec![i],
                tremulant_ids: Vec::new(),
            });
        }
        organ.couplers.push(Coupler {
            id: "c1".into(),
            name: "Swell / Great".into(),
            source_manual: 0,
            dest_division: 1,
            ..Default::default()
        });
        organ.enclosures.push(Enclosure {
            id: "e1".into(),
            name: "Swell box".into(),
            min_level: 0.5,
            ..Default::default()
        });
        organ.ranks.get_mut("002").unwrap().enclosures = [0].into();
        organ.combinations.push(Combination {
            id: "g1".into(),
            name: "Tutti".into(),
            kind: CombinationKind::General,
            elements: vec![
                (ConsoleElement::Stop(0), true),
                (ConsoleElement::Stop(1), true),
                (ConsoleElement::Coupler(0), true),
                (ConsoleElement::Tremulant("001".into()), true),
            ],
        });
        let mut state =
            AppState::new(Arc::new(organ), "test-console", 0.5, 64, KeyboardLayout::Qwerty)
                .unwrap();
        state.midi_control_map = MidiControlMap::default();
        state.combinations = Combinations::default();
        state.combinations_tx = mpsc::channel().0;
        state.concerts = Concerts::default();
        state.concerts_tx = mpsc::channel().0;
        state.midi_control_map_tx = mpsc::channel().0;
        state.organ_state_tx = mpsc::channel().0;
        state.console_settings_path = None;
        state.console = ConsoleState::new(&state.organ, &ConsoleSettings::default());
        let (tx, rx) = mpsc::channel();
        (dir, state, rx, tx)
    }

    fn note_on(state: &mut AppState, tx: &Sender<AppMessage>, note: u8, channel: u8) {
        state
            .handle_tui_message(TuiMessage::MidiNoteOn(note, 100, channel.into()), tx)
            .unwrap();
    }

    fn note_off(state: &mut AppState, tx: &Sender<AppMessage>, note: u8, channel: u8) {
        state
            .handle_tui_message(TuiMessage::MidiNoteOff(note, channel.into()), tx)
            .unwrap();
    }

    #[test]
    fn channels_play_their_manuals() {
        let (_d, mut state, rx, tx) = console_setup();
        note_on(&mut state, &tx, 60, 0);
        assert!(drain(&rx).is_empty(), "no stop drawn yet");

        state.console_action(ConsoleAction::ToggleStop { index: 0 }, &tx);
        assert_eq!(drain(&rx), ["on 60 Stop A"]);
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        assert!(drain(&rx).is_empty(), "Swell stop does not sound on the Great");
        state.console_action(ConsoleAction::ToggleCoupler { index: 0 }, &tx);
        assert_eq!(drain(&rx), ["on 60 Stop B"]);

        note_on(&mut state, &tx, 60, 1); // same pipe from its own manual
        assert!(drain(&rx).is_empty());
        note_off(&mut state, &tx, 60, 0);
        assert_eq!(drain(&rx), ["off 60 Stop A"]);
        note_off(&mut state, &tx, 60, 1);
        assert_eq!(drain(&rx), ["off 60 Stop B"]);
    }

    #[test]
    fn combinations_cancel_and_capture() {
        let (_d, mut state, rx, tx) = console_setup();
        note_on(&mut state, &tx, 64, 0);
        drain(&rx);

        state.console_action(ConsoleAction::Combination { index: 0 }, &tx);
        assert_eq!(
            drain(&rx),
            [
                "SetTremulantActive(\"001\", true)",
                "on 64 Stop A",
                "on 64 Stop B"
            ]
        );
        assert!(state.active_tremulants.contains("001"));

        state.console_action(ConsoleAction::Cancel, &tx);
        assert_eq!(
            drain(&rx),
            [
                "SetTremulantActive(\"001\", false)",
                "off 64 Stop A",
                "off 64 Stop B"
            ]
        );

        // Store "Stop B only" into the combination and recall it.
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        state.console_action(ConsoleAction::SetCapture { on: true }, &tx);
        state.console_action(ConsoleAction::Combination { index: 0 }, &tx);
        assert!(!state.console.capture_armed);
        state.console_action(ConsoleAction::Cancel, &tx);
        state.console_action(ConsoleAction::Combination { index: 0 }, &tx);
        assert_eq!(state.console.engaged_stops, BTreeSet::from([1]));
        assert!(state.console.engaged_couplers.is_empty());
    }

    #[test]
    fn enclosures_perspectives_and_channels() {
        let (_d, mut state, rx, tx) = console_setup();
        drain(&rx);

        state.console_action(ConsoleAction::SetEnclosure { index: 0, position: 0.0 }, &tx);
        assert_eq!(drain(&rx), ["SetEnclosureLevel(0, 0.5)", "SetEnclosurePosition(0, 0.0)"]);
        // An expression pedal on the Swell's channel moves its box.
        state
            .handle_tui_message(TuiMessage::MidiControlChange(11, 127, 1.into()), &tx)
            .unwrap();
        assert_eq!(
            drain(&rx),
            ["SetEnclosureLevel(0, 1.0)", "SetEnclosurePosition(0, 1.0)"]
        );
        assert_eq!(state.console_view().enclosures[0].position, 1.0);

        // Moving a manual to another channel.
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, &tx);
        state.console_action(
            ConsoleAction::SetManualChannel { index: 0, channel: Some(5) },
            &tx,
        );
        note_on(&mut state, &tx, 60, 0);
        assert!(drain(&rx).is_empty());
        note_on(&mut state, &tx, 60, 5);
        assert_eq!(drain(&rx), ["on 60 Stop A"]);
    }

    #[test]
    fn the_pedal_of_a_manual_moves_the_box_it_has_for_itself() {
        let (_d, mut state, rx, tx) = console_setup();
        let organ = Arc::get_mut(&mut state.organ).unwrap();
        organ.enclosures.push(organ.enclosures[0].clone());
        organ.ranks.get_mut("001").unwrap().enclosures = [0].into();
        organ.ranks.get_mut("002").unwrap().enclosures = [0, 1].into();
        state.console.enclosure_positions.push(1.0);
        drain(&rx);
        for (channel, moved) in [
            (0, "SetEnclosureLevel(0, 0.5)"),
            (1, "SetEnclosureLevel(1, 0.5)"),
        ] {
            let pedal = TuiMessage::MidiControlChange(11, 0, channel.into());
            state.handle_tui_message(pedal, &tx).unwrap();
            assert_eq!(drain(&rx)[0], moved);
        }
    }

    #[test]
    fn presets_carry_the_organ_registration() {
        let (_d, mut state, rx, tx) = console_setup();
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        state.console_action(ConsoleAction::SetCoupler { index: 0, on: true }, &tx);
        // Build the preset by hand: `save_preset` would write the user's preset file.
        state.combinations.numbered.insert(1, SavedCombination {
            name: "Swell coupled".into(),
            stop_channels: HashMap::new(),
            console: state.capture_registration().console,
        });
        state.console_action(ConsoleAction::Cancel, &tx);
        note_on(&mut state, &tx, 67, 0);
        drain(&rx);

        state.call_combination(1, &tx).unwrap();
        assert_eq!(drain(&rx), ["on 67 Stop B"]);
        assert_eq!(state.console.engaged_couplers, BTreeSet::from([0]));

        // One that an older version saved for channels turns on the stops that were played
        state.combinations.numbered.insert(3, SavedCombination {
            name: "Channels".into(),
            stop_channels: [(0, [3].into()), (1, BTreeSet::new())].into(),
            console: None,
        });
        state.call_combination(3, &tx).unwrap();
        assert_eq!(state.console.engaged_stops, BTreeSet::from([0]));
        assert_eq!(state.console.engaged_couplers, BTreeSet::from([0]));
        drain(&rx);

        // One for stops that the organ doesn't have changes nothing, like one without any
        state.combinations.numbered.insert(4, SavedCombination {
            name: "Other organ".into(),
            stop_channels: [(25, [3].into())].into(),
            console: None,
        });
        assert!(state.call_combination(4, &tx).is_err());
        assert_eq!(state.console.engaged_stops, BTreeSet::from([0]));

        // One that was saved with everything off turns everything off, whatever the channels
        state.combinations.numbered.insert(5, SavedCombination {
            name: "Silence".into(),
            stop_channels: [(0, [3].into())].into(),
            console: Some(SavedRegistration::default()),
        });
        state.call_combination(5, &tx).unwrap();
        assert!(state.console.engaged_stops.is_empty());
        drain(&rx);

        state.combinations.numbered.insert(2, SavedCombination {
            name: "Old".into(),
            stop_channels: HashMap::new(),
            console: None,
        });
        assert!(state.call_combination(2, &tx).is_err());
        assert!(drain(&rx).is_empty());
        let old: SavedCombination =
            serde_json::from_str(r#"{"name":"x","stop_channels":{}}"#).unwrap();
        assert!(old.console.is_none());
    }

    #[test]
    fn midi_learn_binds_console_elements() {
        let (_d, mut state, rx, tx) = console_setup();
        drain(&rx);
        let learn = |target, index, enable| ConsoleAction::Learn {
            target,
            index,
            enable,
        };

        // Learn a piston for Stop A. The learned key press itself makes no sound.
        state.console_action(learn(ConsoleTargetKind::Stop, 0, true), &tx);
        let view = state.console_view();
        assert_eq!(view.learning.as_ref().unwrap().name, "Stop A");
        note_off(&mut state, &tx, 99, 15); // a stray release is not learned
        assert!(state.console_view().learning.is_some());
        note_on(&mut state, &tx, 20, 15);
        assert!(drain(&rx).is_empty());
        let view = state.console_view();
        assert!(view.learning.is_none());
        assert!(view.manuals[0].stops[0].binding.as_ref().unwrap().contains("20"));
        assert!(view.manuals[1].stops[0].binding.is_none());

        // With only an "on" event the piston toggles the stop.
        note_on(&mut state, &tx, 60, 0);
        note_on(&mut state, &tx, 20, 15);
        assert_eq!(drain(&rx), ["on 60 Stop A"]);
        note_on(&mut state, &tx, 20, 15);
        assert_eq!(drain(&rx), ["off 60 Stop A"]);

        // Coupler with separate on and off events.
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        state.console_action(learn(ConsoleTargetKind::Coupler, 0, true), &tx);
        note_on(&mut state, &tx, 21, 15);
        state.console_action(learn(ConsoleTargetKind::Coupler, 0, false), &tx);
        note_on(&mut state, &tx, 22, 15);
        note_on(&mut state, &tx, 21, 15);
        assert_eq!(drain(&rx), ["on 60 Stop B"]);
        note_on(&mut state, &tx, 21, 15); // "on" again changes nothing
        assert!(drain(&rx).is_empty());
        note_on(&mut state, &tx, 22, 15);
        assert_eq!(drain(&rx), ["off 60 Stop B"]);

        // Removing an event stops waiting for it, but not for that of another control
        let clear = |target, index| ConsoleAction::ClearBinding { target, index };
        state.console_action(learn(ConsoleTargetKind::Coupler, 0, true), &tx);
        state.console_action(clear(ConsoleTargetKind::Stop, 1), &tx);
        assert!(state.console_view().learning.is_some());
        state.console_action(clear(ConsoleTargetKind::Coupler, 0), &tx);
        assert!(state.console_view().learning.is_none());

        // A combination is triggered by its event.
        state.console_action(learn(ConsoleTargetKind::Combination, 0, true), &tx);
        note_on(&mut state, &tx, 23, 15);
        state.console_action(ConsoleAction::Cancel, &tx);
        drain(&rx);
        note_on(&mut state, &tx, 23, 15);
        assert_eq!(state.console.engaged_stops, BTreeSet::from([0, 1]));
        assert!(state.console_view().generals[0].binding.is_some());

        // Cleared bindings do nothing.
        state.console_action(
            ConsoleAction::ClearBinding {
                target: ConsoleTargetKind::Combination,
                index: 0,
            },
            &tx,
        );
        state.console_action(ConsoleAction::Cancel, &tx);
        note_on(&mut state, &tx, 23, 15);
        assert!(state.console.engaged_stops.is_empty());

        // Cancelling a learn request leaves events alone.
        state.console_action(learn(ConsoleTargetKind::Stop, 1, true), &tx);
        state.console_action(ConsoleAction::CancelLearn, &tx);
        assert!(state.console_view().learning.is_none());
    }

    /// Stop A has a knob, stop B is on while the knob is off, the tremulant
    /// follows the knob as well. All but stop B need the blower.
    fn organ_with_switches() -> Organ {
        let logic = |function, switches: &[usize]| {
            let switches = switches.to_vec();
            Some(SwitchLogic { function, switches })
        };
        let switch = |id: &str, on: bool| Switch {
            id: id.to_string(),
            name: id.to_string(),
            default_engaged: on,
            cancel_state: (!on).then_some(false),
            ..Default::default()
        };
        let dir = TempDir::new("switches");
        let mut organ = build_fixture_organ(dir.path(), FixtureMode::Streaming);
        organ.switches = vec![switch("blower", true), switch("knob", false)];
        organ.stops[0].follows = logic(SwitchFunction::And, &[0, 1]);
        organ.stops[1].follows = logic(SwitchFunction::Nor, &[1]);
        organ.tremulants.get_mut("001").unwrap().follows = logic(SwitchFunction::And, &[0, 1]);
        organ.assign_knobs();
        organ
    }

    #[test]
    fn a_preset_for_channels_turns_the_switches_of_its_stops() {
        use crate::organ::{Coupler, Division, Manual};
        let mut organ = organ_with_switches();
        organ.manuals.push(Manual::default());
        organ.divisions.push(Division {
            stop_indices: vec![0],
            ..Default::default()
        });
        organ.switches.push(Switch::default());
        organ.couplers.push(Coupler {
            follows: Some(SwitchLogic {
                function: SwitchFunction::And,
                switches: vec![0, 2],
            }),
            knob: Some(2),
            ..Default::default()
        });
        let (_d, mut state, _rx, tx) = setup();
        state.organ = Arc::new(organ);
        state.console = ConsoleState::new(&state.organ, &ConsoleSettings::default());
        // The coupler is drawn, but silent without the blower
        state.console.engaged_switches = [2].into();
        state.console.engaged_couplers.clear();

        state.combinations.numbered.insert(1, SavedCombination {
            name: "Channels".into(),
            stop_channels: [(0, [3].into())].into(),
            console: None,
        });
        state.call_combination(1, &tx).unwrap();
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0, 1, 2]));
        assert!(state.console.engaged_stops.contains(&0));
        assert!(state.console.engaged_couplers.contains(&0));

        // Another one turns the stop off again, but not the blower, even if a stop has it as knob
        let organ = Arc::get_mut(&mut state.organ).unwrap();
        organ.stops[1].follows = None;
        organ.stops[1].knob = Some(0);
        organ.tremulants.get_mut("001").unwrap().knob = None;
        let preset = state.combinations.numbered.get_mut(&1).unwrap();
        preset.stop_channels = [(1, [3].into())].into();
        state.call_combination(1, &tx).unwrap();
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0, 2]));
        let preset = state.combinations.numbered.get_mut(&1).unwrap();
        preset.stop_channels = [(0, [3].into())].into();
        state.call_combination(1, &tx).unwrap();
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0, 1, 2]));
    }

    #[test]
    fn a_stop_follows_its_knob_after_a_delay() {
        use crate::switch_network::{Control, ControlLink, Motion, Stage, SwitchNetwork};
        // The control 2 rises while the knob is drawn and falls while it
        // isn't, and turns the switch of the stop on at the top
        let mut organ = organ_with_switches();
        organ.switches.push(Switch::default());
        organ.stops[0].follows = Some(SwitchLogic {
            function: SwitchFunction::And,
            switches: vec![2],
        });
        let control = |default: f32| Control {
            default,
            ..Default::default()
        };
        let timed = |source: usize, on: bool| ControlLink {
            condition: Some((1, on)),
            motion: Motion::Speed { ms_per_step: 5.0 },
            ..ControlLink::new(source, 2)
        };
        let stage = |value: f32, rising: bool| Stage {
            control: 2,
            value,
            switch: 2,
            engage_rising: rising,
            disengage_falling: !rising,
            ..Default::default()
        };
        organ.switch_network = Some(SwitchNetwork::new(
            vec![],
            vec![],
            vec![control(127.0), control(0.0), control(0.0)],
            vec![stage(127.0, true), stage(0.0, false)],
            vec![timed(0, true), timed(1, false)],
            &std::collections::HashSet::from([0, 1]),
        ));
        let (tx, rx) = mpsc::channel();
        let mut state = AppState::for_tests(organ);
        let is_moving = |state: &AppState| state.console_is_moving.load(Ordering::Relaxed);
        assert!(!is_moving(&state));

        state.console_action(ConsoleAction::SetSwitch { index: 1, on: true }, &tx);
        assert!(is_moving(&state) && !state.console.engaged_stops.contains(&0));
        drain(&rx);
        state.advance_console(&tx);
        assert!(is_moving(&state) && !state.console.engaged_stops.contains(&0));
        assert!(drain(&rx).is_empty());
        // It takes 10 ms from one end to the other
        std::thread::sleep(Duration::from_millis(15));
        state.advance_console(&tx);
        assert!(!is_moving(&state) && state.console.engaged_stops.contains(&0));
    }

    #[test]
    fn the_stepper_stores_and_recalls_registrations() {
        let mut organ = organ_with_switches();
        for name in ["Stepper previous", "Stepper next"] {
            organ.switches.push(Switch {
                id: name.to_lowercase(),
                name: name.to_string(),
                momentary: true,
                ..Default::default()
            });
        }
        organ.shared_switches = vec![2, 3];
        organ.stepper = Some(crate::organ::Stepper {
            previous: 2,
            next: 3,
        });
        let (tx, _rx) = mpsc::channel();
        let mut state = AppState::for_tests(organ);
        let press = |state: &mut AppState, index: usize| {
            state.console_action(ConsoleAction::SetSwitch { index, on: true }, &tx);
        };
        let knob = |state: &AppState| state.console.engaged_switches.contains(&1);
        let arm = ConsoleAction::SetCapture { on: true };

        // "Next" saves on the next free number while "Set" is on: first with the knob drawn
        state.console_action(ConsoleAction::SetSwitch { index: 1, on: true }, &tx);
        state.console_action(arm.clone(), &tx);
        press(&mut state, 3);
        assert!(!state.console.capture_armed);
        state.console_action(ConsoleAction::SetSwitch { index: 1, on: false }, &tx);
        assert!(state.combinations_view().is_changed);
        state.console_action(arm, &tx);
        press(&mut state, 3);
        assert_eq!(state.current_combination, Some(2));
        assert!(!state.combinations_view().is_changed);
        let buttons = state.console_view().switches;
        assert_eq!(buttons[1].name, "Stepper next [2]");

        press(&mut state, 2);
        assert!(knob(&state) && state.current_combination == Some(1));
        press(&mut state, 3);
        assert!(!knob(&state));
        // There is nothing after the last one and before the first one
        state.console_action(ConsoleAction::Step { by: 5 }, &tx);
        assert!(!knob(&state) && state.current_combination == Some(2));
        state.console_action(ConsoleAction::Step { by: -6 }, &tx);
        assert!(knob(&state) && state.current_combination == Some(1));
    }

    #[test]
    fn one_event_or_key_presses_what_learned_it() {
        let (_d, mut state, _rx, tx) = console_setup();
        let console = |target: ConsoleTargetKind, id: &str| Control::Console {
            target,
            id: id.to_string(),
        };
        let stop = console(ConsoleTargetKind::Stop, &state.organ.stops[1].id_str.clone());
        let coupler = console(ConsoleTargetKind::Coupler, &state.organ.couplers[0].id.clone());
        assert!(state.is_control_known(&stop) && state.is_control_known(&coupler));
        assert!(!state.is_control_known(&console(ConsoleTargetKind::Stop, "none")));
        let is_on = |state: &AppState| state.console.engaged_stops.contains(&1);

        // The event that is learned does nothing else, the next one switches
        state.start_control_learning(stop.clone());
        note_on(&mut state, &tx, 20, 15);
        assert!(!state.is_learning_control() && !is_on(&state));
        note_on(&mut state, &tx, 20, 15);
        assert!(is_on(&state));
        note_on(&mut state, &tx, 20, 15);
        assert!(!is_on(&state));

        // Used already: only after a confirmation, and then no longer by the stop
        state.start_control_learning(coupler.clone());
        note_on(&mut state, &tx, 20, 15);
        assert!(state.is_learning_control());
        assert_eq!(state.midi_control_map.list_controls().len(), 1);
        state.confirm_control_learning().unwrap();
        let learned = state.midi_control_map.list_controls();
        assert!(learned.len() == 1 && learned[0].control == coupler);
        note_on(&mut state, &tx, 20, 15);
        assert!(!is_on(&state) && state.console.engaged_couplers.contains(&0));

        // Keys that play notes are refused, and another one is waited for
        state.start_control_learning(stop.clone());
        state.learn_control_key("S").unwrap();
        assert!(state.is_learning_control());
        state.learn_control_key("F7").unwrap();
        assert!(!state.is_learning_control());
        state.press_key(egui::Key::F7, &tx).unwrap();
        assert!(is_on(&state));
        let item = &state.console_view().manuals[1].stops;
        let item = item.iter().find(|item| item.index == 1).unwrap();
        assert_eq!(item.binding.as_deref(), Some("F7"));
        let clear = ConsoleAction::ClearBinding {
            target: ConsoleTargetKind::Stop,
            index: 1,
        };
        state.console_action(clear, &tx);
        assert_eq!(state.midi_control_map.list_controls().len(), 1);

        // A function key that nothing learned calls its combination
        state.save_combination(7, None);
        state.console_action(ConsoleAction::SetStop { index: 1, on: false }, &tx);
        state.press_key(egui::Key::F7, &tx).unwrap();
        assert!(is_on(&state) && state.current_combination == Some(7));
    }

    #[test]
    fn controllers_and_programs_press_like_notes() {
        let (_d, mut state, _rx, tx) = console_setup();
        let source = || MidiSource {
            keyboard: Some(KeyboardInput::new("Console", 3)),
            ..3.into()
        };
        let press = |state: &mut AppState, control: bool, value: u8| {
            let message = match control {
                true => TuiMessage::MidiControlChange(80, value, source()),
                false => TuiMessage::MidiProgram(value, source()),
            };
            state.handle_tui_message(message, &tx).unwrap();
        };
        for (number, is_control) in [(1, true), (2, false)] {
            state.save_combination(number, None);
            let button = CombinationButton::Number { number };
            state.start_control_learning(Control::Button { button });
            press(&mut state, is_control, 100);
            assert!(!state.is_learning_control());
        }
        press(&mut state, true, 0);
        press(&mut state, true, 127);
        assert_eq!(state.current_combination, Some(1));
        press(&mut state, false, 100);
        assert_eq!(state.current_combination, Some(2));
    }

    #[test]
    fn only_the_latest_one_learns_and_the_others_are_told() {
        let (_d, mut state, _rx, tx) = console_setup();
        let (ws_tx, mut ws_rx) = tokio::sync::broadcast::channel(16);
        state.ws_broadcaster = Some(ws_tx);
        let button = |button| Control::Button { button };
        let (next, set) = (button(CombinationButton::Next), button(CombinationButton::Set));
        let mut cancelled = || {
            let mut controls = Vec::new();
            while let Ok(message) = ws_rx.try_recv() {
                if let WsMessage::ControlLearning {
                    control,
                    state: LearningState::Cancelled,
                    ..
                } = message
                {
                    controls.push(control);
                }
            }
            controls
        };
        state.start_control_learning(next.clone());
        state.start_control_learning(set.clone());
        assert_eq!(cancelled(), [next.clone()]);
        // Nobody learns it any more, but the page that asks doesn't know
        state.cancel_learning_of(&next);
        assert!(cancelled() == [next] && state.is_learning_control());

        // What is pressed for the button must not load an organ
        let message = TuiMessage::MidiSysEx(vec![0xF0, 1, 0xF7]);
        state.handle_tui_message(message, &tx).unwrap();
        assert!(!state.is_learning_control());
        assert!(state.last_sysex.is_none() && state.last_midi_event_received.is_none());
    }

    #[test]
    fn a_pedal_that_moves_a_box_is_no_button() {
        let (_d, mut state, _rx, tx) = console_setup();
        let button = CombinationButton::Next;
        state.start_control_learning(Control::Button { button });
        let press = |state: &mut AppState, controller| {
            let source = MidiSource {
                keyboard: Some(KeyboardInput::new("Console", 0)),
                ..0.into()
            };
            let message = TuiMessage::MidiControlChange(controller, 100, source);
            state.handle_tui_message(message, &tx).unwrap();
        };
        press(&mut state, 11);
        assert!(state.is_learning_control());
        press(&mut state, 80);
        assert!(!state.is_learning_control());
    }

    #[test]
    fn steps_pass_what_cannot_be_called() {
        let (_d, mut state, _rx, tx) = console_setup();
        let mut save = |number: u16, stop: Option<usize>| {
            let combination = SavedCombination {
                stop_channels: stop.map(|stop| (stop, [0].into())).into_iter().collect(),
                ..Default::default()
            };
            state.combinations.numbered.insert(number, combination);
        };
        save(1, Some(0));
        save(2, None); // Without stops
        save(3, Some(1));
        save(4, None);
        state
            .press_button(CombinationButton::Number { number: 1 }, &tx)
            .unwrap();
        state.press_button(CombinationButton::Next, &tx).unwrap();
        assert_eq!(state.current_combination, Some(3));
        assert!(state.press_button(CombinationButton::Next, &tx).is_err());
        assert_eq!(state.current_combination, Some(3));
        state
            .press_button(CombinationButton::Previous, &tx)
            .unwrap();
        assert_eq!(state.current_combination, Some(1));
        state.console_action(ConsoleAction::Step { by: 10 }, &tx);
        assert_eq!(state.current_combination, Some(3));
    }

    #[test]
    fn next_follows_the_program_of_a_concert() {
        use CombinationButton::*;
        let (_d, mut state, _rx, tx) = console_setup();
        let is_on = |state: &AppState| state.console.engaged_stops.contains(&1);
        state.save_combination(1, None);
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        state.save_combination(2, None);
        let sections = |numbers: &[u16]| {
            let sections = numbers.iter().map(|&number| Section {
                number,
                ..Default::default()
            });
            sections.collect::<Vec<_>>()
        };
        let bach = state.concerts.add_piece("Bach".into(), sections(&[2, 1]));
        let franck = state.concerts.add_piece("Franck".into(), sections(&[7, 2]));
        let concert = state.concerts.add_concert("Easter".into());
        let program = [bach, franck].map(|piece| ProgramEntry { id: 0, piece });
        assert!(
            state
                .concerts
                .change_concert(concert, "Easter".into(), program.into())
        );
        let number = |state: &AppState| {
            let place = state.concerts.place?;
            Some(state.concerts.find_section(place)?.number)
        };

        state.press_button(Set, &tx).unwrap();
        let first = state.concerts.find_first(concert).unwrap();
        state.go_to_section(first, &tx).unwrap();
        assert!(is_on(&state) && !state.console.capture_armed);
        state.press_button(Next, &tx).unwrap();
        assert!(!is_on(&state) && number(&state) == Some(1));
        // Other numbers can be called by hand, and an empty one changes nothing but the place
        state.press_button(Number { number: 2 }, &tx).unwrap();
        state.press_button(Next, &tx).unwrap();
        assert!(is_on(&state) && number(&state) == Some(7));
        state.press_button(Previous, &tx).unwrap();
        assert!(!is_on(&state) && number(&state) == Some(1));
        // The stepper of the organ does the same
        state.console_action(ConsoleAction::Step { by: 10 }, &tx);
        assert!(is_on(&state) && number(&state) == Some(2));
        state.console_action(ConsoleAction::Step { by: -2 }, &tx);
        assert!(!is_on(&state) && number(&state) == Some(1));

        // Another number for the current section is called at once
        let mut changed = state.concerts.pieces[0].sections.clone();
        changed[1].number = 2;
        let change = |concerts: &mut Concerts| concerts.change_piece(bach, "Bach".into(), changed);
        assert!(state.edit_concerts(change, &tx) && is_on(&state));

        // "Set" saves on the number that the button would call
        state.press_button(Set, &tx).unwrap();
        state.press_button(Next, &tx).unwrap();
        assert!(number(&state) == Some(7) && is_on(&state));
        assert!(state.combinations.numbered.contains_key(&7) && !state.console.capture_armed);
        assert_eq!(state.combinations.numbered.len(), 3);
        state.press_button(Next, &tx).unwrap();
        state.press_button(Set, &tx).unwrap();
        assert!(state.press_button(Next, &tx).is_err());
        assert_eq!(state.combinations.numbered.len(), 3);

        // "Next" is that of the numbers again
        state.concerts.end();
        state.press_button(Number { number: 1 }, &tx).unwrap();
        state.press_button(Next, &tx).unwrap();
        assert_eq!(state.current_combination, Some(2));
    }

    #[test]
    fn set_ends_with_what_is_saved() {
        use CombinationButton::*;
        let (_d, mut state, _rx, tx) = console_setup();
        for number in [1, 3, 4] {
            state.save_combination(number, None);
        }
        // The registration that is to be saved stays, whichever button saves it
        let stop_is_on = |state: &AppState| state.console.engaged_stops.contains(&1);
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        state.press_button(Set, &tx).unwrap();
        state.press_button(Previous, &tx).unwrap();
        assert!(stop_is_on(&state) && state.current_combination == Some(3));
        state.press_button(Set, &tx).unwrap();
        state.console_action(ConsoleAction::Step { by: 2 }, &tx);
        assert!(stop_is_on(&state) && state.current_combination == Some(5));
        assert_eq!(state.combinations.numbered.len(), 4);

        // Nothing is before the first one
        state.press_button(Number { number: 1 }, &tx).unwrap();
        state.press_button(Set, &tx).unwrap();
        assert!(state.press_button(Previous, &tx).is_err());
        assert!(!state.console.capture_armed);

        // Calling ends what was started, also if no button did it
        state.press_button(Set, &tx).unwrap();
        state.press_button(Digit { digit: 1 }, &tx).unwrap();
        state.call_combination(3, &tx).unwrap();
        let view = state.combinations_view();
        assert!(!view.is_setting && view.typed.is_empty());
    }

    #[test]
    fn numbers_are_typed_saved_and_called() {
        let (_d, mut state, _rx, tx) = console_setup();
        let turn_on = |state: &mut AppState, on: bool| {
            state.console_action(ConsoleAction::SetStop { index: 1, on }, &tx);
        };
        let is_on = |state: &AppState| state.console.engaged_stops.contains(&1);
        let press = |state: &mut AppState, buttons: &[CombinationButton]| {
            for button in buttons {
                state.press_button(button.clone(), &tx).unwrap();
            }
        };
        use CombinationButton::*;
        let digit = |digit| Digit { digit };

        turn_on(&mut state, true);
        press(
            &mut state,
            &[Set, digit(0), digit(0), Backspace, digit(2)],
        );
        let view = state.combinations_view();
        assert!(view.is_setting && view.typed == "02");
        press(&mut state, &[digit(3)]);
        let view = state.combinations_view();
        assert!(!view.is_setting && view.typed.is_empty());
        assert_eq!(view.current, Some(23));

        // "Cancel" first leaves what was started, then it turns everything off
        press(&mut state, &[Set, Cancel]);
        assert!(is_on(&state) && !state.console.capture_armed);
        press(&mut state, &[Cancel]);
        assert!(!is_on(&state) && state.current_combination.is_none());
        press(&mut state, &[0, 2, 3].map(digit));
        assert!(is_on(&state) && !state.combinations_view().is_changed);
        turn_on(&mut state, false);
        assert!(state.combinations_view().is_changed);

        // A number without a combination changes nothing
        press(&mut state, &[Number { number: 24 }]);
        assert_eq!(state.current_combination, Some(23));
        assert!(state.press_button(Number { number: 1000 }, &tx).is_err());

        // Saving again keeps the name
        assert!(state.rename_combination(23, "Flutes".to_string()));
        press(
            &mut state,
            &[Set, Number { number: 23 }, Number { number: 23 }],
        );
        assert!(!is_on(&state));
        assert_eq!(state.combinations_view().numbered[0].name, "Flutes");
        assert!(state.delete_combination(23) && !state.delete_combination(23));
        assert_eq!(state.current_combination, None);
    }

    #[test]
    fn midi_events_press_buttons_for_combinations() {
        let (_d, mut state, _rx, tx) = console_setup();
        let event = |note| MidiEventSpec::Note {
            channel: 0,
            note,
            is_note_off: false,
        };
        let number = CombinationButton::Number { number: 0 };
        for (note, button) in [(20, CombinationButton::Set), (21, number)] {
            state.midi_control_map.learn_button(button, event(note));
            note_on(&mut state, &tx, note, 0);
        }
        let view = state.combinations_view();
        let learned = state.midi_control_map.list_controls();
        assert_eq!((view.current, learned.len()), (Some(0), 2));
    }

    #[test]
    fn switches_of_the_console_can_be_bound() {
        let mut organ = organ_with_switches();
        organ.switches.push(Switch {
            id: "button".to_string(),
            name: "Button".to_string(),
            momentary: true,
            ..Default::default()
        });
        organ.shared_switches.push(2);
        let (tx, _rx) = mpsc::channel();
        let mut state = AppState::for_tests(organ);
        for (index, note) in [(1, 20), (2, 21)] {
            let learn = ConsoleAction::Learn {
                target: ConsoleTargetKind::Switch,
                index,
                enable: true,
            };
            state.console_action(learn, &tx);
            note_on(&mut state, &tx, note, 15);
        }
        let buttons = state.console_view().switches;
        assert!(buttons[1].binding.as_ref().unwrap().contains("21"));

        // A knob is turned the other way each time, a button is only pressed
        note_on(&mut state, &tx, 20, 15);
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0, 1]));
        note_on(&mut state, &tx, 21, 15);
        note_on(&mut state, &tx, 20, 15);
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0]));
    }

    #[test]
    fn stops_and_tremulants_follow_switches() {
        let (tx, _rx) = mpsc::channel();
        let mut state = AppState::for_tests(organ_with_switches());
        let stops = |state: &AppState| state.console.engaged_stops.clone();
        let has_tremulant = |state: &AppState| state.active_tremulants.contains("001");
        assert_eq!(stops(&state), BTreeSet::from([1]));

        // Switching the stop turns its knob
        state.console_action(ConsoleAction::ToggleStop { index: 0 }, &tx);
        assert_eq!(stops(&state), BTreeSet::from([0]));
        assert!(has_tremulant(&state));

        // Without the blower it stays drawn but is silent
        state.console_action(
            ConsoleAction::SetSwitch {
                index: 0,
                on: false,
            },
            &tx,
        );
        assert!(stops(&state).is_empty() && !has_tremulant(&state));
        assert!(state.panel_state().stops.contains(&0));
        state.console_action(ConsoleAction::SetSwitch { index: 0, on: true }, &tx);
        assert_eq!(stops(&state), BTreeSet::from([0]));

        // A stop without a knob can't be switched
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        assert_eq!(stops(&state), BTreeSet::from([0]));

        // The cancel button leaves the blower on
        state.console_action(ConsoleAction::Cancel, &tx);
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0]));
        assert!(!has_tremulant(&state));

        // The tremulant shares the knob
        state.set_tremulant_active("001".to_string(), true, &tx);
        assert_eq!(stops(&state), BTreeSet::from([0]));
        let saved = state.capture_registration().console.unwrap();
        assert!(saved.stops.is_empty() && saved.tremulants.is_empty());
        let on = [("blower", true), ("knob", true)].map(|(id, on)| (id.to_string(), on));
        assert_eq!(saved.switches, Some(on.into()));
    }

    #[test]
    fn registrations_of_older_versions_turn_the_knobs() {
        let organ = organ_with_switches();
        let saved = SavedRegistration {
            stops: vec!["001".to_string()],
            ..Default::default()
        };
        let blower = BTreeSet::from([0]);
        assert_eq!(saved.find_switches(&organ, &blower), BTreeSet::from([0, 1]));
        let settings = ConsoleSettings {
            engaged_stops: saved.stops,
            ..Default::default()
        };
        let console = ConsoleState::new(&organ, &settings);
        assert_eq!(console.engaged_stops, BTreeSet::from([0]));

        // What is saved now comes back, even if nothing but the blower is off
        let mut settings = ConsoleSettings::default();
        ConsoleState::default().store(&organ, &mut settings);
        let off = [("blower", false), ("knob", false)].map(|(id, on)| (id.to_string(), on));
        assert_eq!(settings.switches, Some(off.into()));
        let console = ConsoleState::new(&organ, &settings);
        assert!(console.engaged_switches.is_empty());
    }

    #[test]
    fn saved_switches_survive_other_versions_of_the_organ() {
        let mut organ = organ_with_switches();
        // A new switch gets its default, and captures without a combination are kept
        let registration = SavedRegistration {
            switches: Some([("knob".to_string(), true)].into()),
            ..Default::default()
        };
        let current = BTreeSet::from([0]);
        assert_eq!(
            registration.find_switches(&organ, &current),
            BTreeSet::from([0, 1])
        );
        let settings = ConsoleSettings {
            captured: [("gone".to_string(), registration)].into(),
            ..Default::default()
        };
        let mut stored = ConsoleSettings::default();
        ConsoleState::new(&organ, &settings).store(&organ, &mut stored);
        assert_eq!(stored.captured, settings.captured);

        // Older versions: a coupler that is on by default was turned off
        organ.switches[1].default_engaged = true;
        organ.stops[0].follows = None;
        organ.tremulants.get_mut("001").unwrap().follows = None;
        organ.couplers = vec![Coupler {
            id: "c1".to_string(),
            follows: Some(SwitchLogic {
                function: SwitchFunction::And,
                switches: vec![1],
            }),
            ..Default::default()
        }];
        organ.assign_knobs();
        let old = SavedRegistration::default();
        assert_eq!(
            old.find_switches(&organ, &BTreeSet::from([0, 1])),
            BTreeSet::from([0])
        );
    }

    #[test]
    fn combinations_leave_out_what_the_definition_excludes() {
        let mut organ = organ_with_switches();
        organ.unstored_in_generals = [ConsoleElement::Switch(0)].into();
        organ.combinations.push(Combination {
            id: "g1".to_string(),
            name: "1".to_string(),
            kind: CombinationKind::General,
            elements: Vec::new(),
        });
        let (tx, _rx) = mpsc::channel();
        let mut state = AppState::for_tests(organ);
        state.console_action(
            ConsoleAction::SetSwitch {
                index: 0,
                on: false,
            },
            &tx,
        );
        state.console_action(ConsoleAction::SetCapture { on: true }, &tx);
        state.console_action(ConsoleAction::Combination { index: 0 }, &tx);
        state.console_action(ConsoleAction::SetSwitch { index: 0, on: true }, &tx);
        state.console_action(ConsoleAction::ToggleStop { index: 0 }, &tx);
        state.console_action(ConsoleAction::Combination { index: 0 }, &tx);
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0]));
    }

    #[test]
    fn older_files_keep_the_blower_on() {
        let mut organ = organ_with_switches();
        organ.switches[0].default_engaged = false;
        organ.combinations.push(Combination {
            id: "g1".to_string(),
            name: "1".to_string(),
            kind: CombinationKind::General,
            elements: Vec::new(),
        });
        let old = SavedRegistration {
            stops: vec!["001".to_string()],
            ..Default::default()
        };
        let settings = ConsoleSettings {
            engaged_stops: old.stops.clone(),
            captured: [("g1".to_string(), old.clone())].into(),
            ..Default::default()
        };
        let console = ConsoleState::new(&organ, &settings);
        assert_eq!(console.engaged_stops, BTreeSet::from([0]));
        // Combinations and presets don't touch it
        let knob = (ConsoleElement::Switch(1), true);
        assert_eq!(console.combination_elements(&organ, 0), [knob]);
        assert_eq!(
            old.find_switches(&organ, &BTreeSet::new()),
            BTreeSet::from([1])
        );

        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        console.turn_on_tremulant(&organ, "001");
        assert_eq!(console.engaged_switches, BTreeSet::from([0, 1]));
    }

    #[test]
    fn older_combinations_keep_stops_off_that_are_on_by_default() {
        let mut organ = organ_with_switches();
        organ.switches[1].default_engaged = true;
        organ.stops[0].follows.as_mut().unwrap().switches = vec![1];
        organ.stops[1].follows = None;
        organ.tremulants.get_mut("001").unwrap().follows = None;
        organ.assign_knobs();
        organ.combinations.push(Combination {
            id: "g1".to_string(),
            name: "1".to_string(),
            kind: CombinationKind::General,
            elements: Vec::new(),
        });
        let old = SavedRegistration::default();
        // Presets couldn't turn them off
        assert_eq!(
            old.find_switches(&organ, &BTreeSet::new()),
            BTreeSet::from([1])
        );
        let settings = ConsoleSettings {
            captured: [("g1".to_string(), old)].into(),
            ..Default::default()
        };
        let elements = ConsoleState::new(&organ, &settings).combination_elements(&organ, 0);
        assert!(elements.contains(&(ConsoleElement::Switch(1), false)));
    }

    #[test]
    fn divisionals_store_the_knobs_of_their_manual() {
        let mut organ = organ_with_switches();
        let manual = |id: &str, division: usize| Manual {
            id: id.to_string(),
            division_indices: vec![division],
            ..Default::default()
        };
        organ.manuals = vec![manual("a", 0), manual("b", 1)];
        organ.divisions = vec![
            Division {
                stop_indices: vec![0],
                ..Default::default()
            },
            Division::default(),
        ];
        organ.combinations = (0..2)
            .map(|m| Combination {
                id: m.to_string(),
                name: m.to_string(),
                kind: CombinationKind::Divisional(m),
                elements: Vec::new(),
            })
            .collect();
        let mut console = ConsoleState::new(&organ, &ConsoleSettings::default());
        console.capture(&organ, 0, &BTreeSet::new());
        console.capture(&organ, 1, &BTreeSet::new());
        let knob = (ConsoleElement::Switch(1), false);
        assert_eq!(console.combination_elements(&organ, 0), [knob]);
        assert!(console.combination_elements(&organ, 1).is_empty());
    }

    #[test]
    fn knobs_react_while_another_switch_turns_their_stop_on() {
        let mut organ = organ_with_switches();
        let logic = |switches: &[usize]| SwitchLogic {
            function: SwitchFunction::Or,
            switches: switches.to_vec(),
        };
        organ.stops[0].follows = Some(logic(&[0, 1]));
        organ.stops[1].follows = Some(logic(&[0]));
        organ.assign_knobs();
        let (tx, _rx) = mpsc::channel();
        let mut state = AppState::for_tests(organ);
        assert!(state.console.engaged_stops.contains(&0));
        assert!(!state.panel_state().stops.contains(&0));
        state.console_action(ConsoleAction::ToggleStop { index: 0 }, &tx);
        assert!(state.panel_state().stops.contains(&0));
        assert_eq!(state.console.engaged_switches, BTreeSet::from([0, 1]));
    }

    #[test]
    fn the_console_switches_tremulants() {
        let (tx, _rx) = mpsc::channel();
        let (ws_tx, mut ws_rx) = tokio::sync::broadcast::channel(64);
        let mut state = AppState::for_tests(organ_with_switches());
        state.ws_broadcaster = Some(ws_tx);
        let toggle = || ConsoleAction::ToggleTremulant {
            id: "001".to_string(),
        };
        state.console_action(toggle(), &tx);
        assert!(state.active_tremulants.contains("001"));
        state.console_action(toggle(), &tx);
        assert!(state.active_tremulants.is_empty());
        state.console_action(toggle(), &tx);
        state.console_action(ConsoleAction::Cancel, &tx);
        assert!(state.active_tremulants.is_empty());

        // The pages hear of a knob that turns without the blower
        let blower_off = ConsoleAction::SetSwitch {
            index: 0,
            on: false,
        };
        state.console_action(blower_off, &tx);
        while ws_rx.try_recv().is_ok() {}
        state.console_action(toggle(), &tx);
        assert!(state.is_tremulant_shown("001") && state.active_tremulants.is_empty());
        let mut messages = std::iter::from_fn(|| ws_rx.try_recv().ok());
        assert!(messages.any(|m| matches!(m, WsMessage::TremulantsChanged)));
    }

    #[test]
    fn a_key_press_assigns_the_keyboard_to_a_manual() {
        let (_d, mut state, rx, tx) = console_setup();
        drain(&rx);
        let key = |state: &mut AppState, port: &str, note: u8, is_down: bool| {
            let source = MidiSource {
                channel: 9,
                keyboard: Some(KeyboardInput::new(port, 0)),
                has_controls: true,
                enclosure: None,
            };
            let message = if is_down {
                TuiMessage::MidiNoteOn(note, 100, source)
            } else {
                TuiMessage::MidiNoteOff(note, source)
            };
            state.handle_tui_message(message, &tx).unwrap();
        };
        let held = |state: &AppState| [0, 1].map(|m| state.console.held_keys(m).count());
        let keyboards = |state: &AppState| -> Vec<Option<String>> {
            let manuals = state.console_view().manuals.into_iter();
            manuals.map(|m| m.keyboard).collect()
        };
        let assign = |state: &mut AppState, manual: usize, port: &str| {
            let learn = ConsoleAction::Learn {
                target: ConsoleTargetKind::Manual,
                index: manual,
                enable: false,
            };
            state.console_action(learn, &tx);
            // The note of a MIDI file doesn't count
            note_on(state, &tx, 50, 9);
            assert!(state.console_view().learning.is_some());
            key(state, port, 51, true);
            assert!(state.console_view().learning.is_none());
            assert_eq!(held(state), [0, 0]);
            key(state, port, 51, false);
        };
        assign(&mut state, 1, "Piano 24:0");
        assert_eq!(keyboards(&state), [None, Some("Piano".to_string())]);
        key(&mut state, "Piano 24:0", 60, true);
        assert_eq!(held(&state), [0, 1]);
        // Others still use their channel, where no manual is
        key(&mut state, "Organ 20:0", 62, true);
        assert_eq!(held(&state), [0, 1]);

        // It only plays one manual, and no key stays down when it changes
        assign(&mut state, 0, "Piano 24:0");
        key(&mut state, "Piano 24:0", 60, false);
        key(&mut state, "Piano 24:0", 64, true);
        assert_eq!(held(&state), [1, 0]);

        // The channel of a manual doesn't matter
        for (index, channel) in [(0, None), (1, Some(0))] {
            state.console_action(ConsoleAction::SetManualChannel { index, channel }, &tx);
        }
        key(&mut state, "Piano 24:0", 65, true);
        assert_eq!(held(&state), [1, 0]);

        // An equal device is another keyboard
        assign(&mut state, 1, "Piano 28:0");
        let ports = ["Piano 24:0", "Piano 28:0"].map(|p| Some(p.to_string()));
        assert_eq!(keyboards(&state), ports);

        let mut settings = ConsoleSettings::default();
        state.console.store(&state.organ, &mut settings);
        let restored = ConsoleState::new(&state.organ, &settings);
        assert_eq!(restored.keyboards, state.console.keyboards);

        let clear = ConsoleAction::ClearBinding {
            target: ConsoleTargetKind::Manual,
            index: 0,
        };
        state.console_action(clear, &tx);
        assert_eq!(keyboards(&state), [None, Some("Piano".to_string())]);
    }

    #[test]
    fn moving_a_pedal_assigns_it_to_a_swell_box() {
        let (_d, mut state, rx, tx) = console_setup();
        let organ = Arc::get_mut(&mut state.organ).unwrap();
        let mut second = organ.enclosures[0].clone();
        second.id = "second".to_string();
        organ.enclosures.push(second);
        state.console = ConsoleState::new(&state.organ, &ConsoleSettings::default());
        let source = MidiSource {
            channel: 1,
            keyboard: Some(KeyboardInput::new("Pedals 20:0", 3)),
            has_controls: true,
            enclosure: None,
        };
        let move_pedal = |state: &mut AppState, controller, value, source: &MidiSource| {
            let message = TuiMessage::MidiControlChange(controller, value, source.clone());
            state.handle_tui_message(message, &tx).unwrap();
            state.console.enclosure_positions.clone()
        };
        let assign = |state: &mut AppState, index| {
            let learn = ConsoleAction::Learn {
                target: ConsoleTargetKind::Enclosure,
                index,
                enable: true,
            };
            state.console_action(learn, &tx);
        };
        assign(&mut state, 1);
        // Keys, files and the fine half of another controller aren't pedals
        note_on(&mut state, &tx, 60, 0);
        move_pedal(&mut state, 11, 0, &0.into());
        // A pedal that only jitters isn't the one
        for (controller, values) in [(36, [0, 127]), (88, [0, 127]), (11, [60, 62])] {
            for value in values {
                move_pedal(&mut state, controller, value, &source);
            }
        }
        assert!(state.console_view().learning.is_some());
        assert!(
            state
                .assigned_inputs
                .lock()
                .unwrap()
                .learns_pedal_until
                .is_some()
        );
        move_pedal(&mut state, 4, 20, &source);
        state.console.enclosure_positions = vec![1.0, 1.0];
        drain(&rx);
        assert_eq!(move_pedal(&mut state, 4, 0, &source), [1.0, 0.0]);
        assert_eq!(
            drain(&rx),
            ["SetEnclosureLevel(1, 0.5)", "SetEnclosurePosition(1, 0.0)"]
        );
        assert!(state.console_view().learning.is_none());
        assert!(
            state
                .assigned_inputs
                .lock()
                .unwrap()
                .learns_pedal_until
                .is_none()
        );
        let pedals = |state: &AppState| -> Vec<Option<String>> {
            let enclosures = state.console_view().enclosures.into_iter();
            enclosures.map(|e| e.pedal).collect()
        };
        assert_eq!(pedals(&state), [None, Some("Pedals, CC 4".to_string())]);

        // Only this pedal, others go by their channel
        assert_eq!(move_pedal(&mut state, 5, 127, &source), [1.0, 0.0]);
        assert_eq!(move_pedal(&mut state, 11, 0, &source), [0.0, 0.0]);

        // A recording tells the box, whatever the controller is
        let track = MidiSource {
            enclosure: Some("second".into()),
            ..MidiSource::from(0)
        };
        assert_eq!(move_pedal(&mut state, 4, 127, &track), [0.0, 1.0]);
        let unknown = MidiSource {
            enclosure: Some("other".into()),
            ..MidiSource::from(1)
        };
        assert_eq!(move_pedal(&mut state, 11, 127, &unknown), [0.0, 1.0]);

        // It only moves one box
        assign(&mut state, 0);
        move_pedal(&mut state, 4, 0, &source);
        assert_eq!(move_pedal(&mut state, 4, 127, &source), [1.0, 0.0]);
        assert_eq!(pedals(&state), [Some("Pedals, CC 4".to_string()), None]);
        assert_eq!(
            state.assigned_inputs.lock().unwrap().pedals[0].1,
            state.organ.enclosures[0].id.as_str().into()
        );
        let ports = vec!["Pedals 24:0".to_string()];
        let reconnected = TuiMessage::MidiPortsChanged(ports.clone(), ports);
        state.handle_tui_message(reconnected, &tx).unwrap();
        // The key from the beginning is still down
        assert_eq!(state.console.held_keys(0).count(), 1);
        let mut settings = ConsoleSettings::default();
        state.console.store(&state.organ, &mut settings);
        let saved = serde_json::to_string(&settings).unwrap();
        let settings: ConsoleSettings = serde_json::from_str(&saved).unwrap();
        let restored = ConsoleState::new(&state.organ, &settings);
        assert_eq!(restored.pedals, state.console.pedals);
        assert_eq!(
            restored.pedals[0].as_ref().unwrap().keyboard.port,
            "Pedals 24:0"
        );

        let clear = ConsoleAction::ClearBinding {
            target: ConsoleTargetKind::Enclosure,
            index: 0,
        };
        state.console_action(clear, &tx);
        assert_eq!(pedals(&state), [None, None]);

        assign(&mut state, 1);
        move_pedal(&mut state, 4, 0, &source);
        move_pedal(&mut state, 4, 127, &source);
        assert!(pedals(&state)[1].is_some());
    }

    fn part(channel: u8, name: &str) -> FileChannel {
        FileChannel {
            channel,
            name: name.to_string(),
            note_count: 2,
            lowest_note: 60,
            highest_note: 72,
        }
    }

    /// Opens a file with two channels and behaves as if it was played.
    fn play_file(state: &mut AppState, is_recording: bool, tx: &Sender<AppMessage>) {
        let info = MidiFileInfo {
            channels: vec![part(0, "Swell"), part(5, "")],
            is_recording,
            duration_secs: 100,
        };
        state.open_midi_file(PathBuf::from("/files/piece.mid"), info, tx);
        state.midi_playback += 1;
        state.midi_seek_tx = Some(mpsc::channel().0);
    }

    fn send_from_file(state: &mut AppState, message: TuiMessage, tx: &Sender<AppMessage>) {
        let message = TuiMessage::FromMidiFile(state.midi_playback, Box::new(message));
        state.handle_tui_message(message, tx).unwrap();
    }

    #[test]
    fn a_stopped_midi_file_leaves_no_keys_held() {
        let (_d, mut state, rx, tx) = console_setup();
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, &tx);
        play_file(&mut state, true, &tx);
        send_from_file(&mut state, TuiMessage::MidiNoteOn(60, 100, 0.into()), &tx);
        assert_eq!(state.console.held_keys(0).count(), 1);
        // What the player has sent already may arrive later
        let late = TuiMessage::MidiNoteOn(62, 100, 0.into());
        let late = TuiMessage::FromMidiFile(state.midi_playback, Box::new(late));
        drain(&rx);

        state.stop_midi_file(&tx);
        assert!(!state.is_midi_file_playing());
        assert_eq!(drain(&rx), ["off 60 Stop A"]);
        state.handle_tui_message(late, &tx).unwrap();
        assert_eq!(state.console.held_keys(0).count(), 0);
        // Nothing starts again with the next change
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, &tx);
        assert!(drain(&rx).iter().all(|message| !message.starts_with("on ")));
    }

    #[test]
    fn stopping_a_midi_file_keeps_the_keys_of_the_player() {
        let (_d, mut state, rx, tx) = console_setup();
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, &tx);
        let piano = MidiSource {
            keyboard: Some(KeyboardInput::new("Piano 20:0", 0)),
            ..MidiSource::from(0)
        };
        let key = TuiMessage::MidiNoteOn(48, 100, piano);
        state.handle_tui_message(key, &tx).unwrap();
        play_file(&mut state, true, &tx);
        send_from_file(&mut state, TuiMessage::MidiNoteOn(60, 100, 0.into()), &tx);
        // The same key, which goes on
        send_from_file(&mut state, TuiMessage::MidiNoteOn(48, 100, 0.into()), &tx);
        drain(&rx);
        state.stop_midi_file(&tx);
        assert_eq!(drain(&rx), ["off 60 Stop A"]);
        assert_eq!(state.console.held_keys(0).collect::<Vec<_>>(), [48]);
    }

    #[test]
    fn manuals_can_be_chosen_for_the_channels_of_a_midi_file() {
        let (_d, mut state, rx, tx) = console_setup();
        for index in [0, 1] {
            state.console_action(ConsoleAction::SetStop { index, on: true }, &tx);
        }
        let manuals = |state: &AppState| -> Vec<_> {
            let channels = state.list_file_channels().into_iter();
            channels.map(|(c, manual)| (c.channel, manual)).collect()
        };
        // A recording plays the manuals that it was made on
        play_file(&mut state, true, &tx);
        assert_eq!(manuals(&state), [(0, Some(0)), (5, None)]);
        // For other files it's a suggestion
        play_file(&mut state, false, &tx);
        assert_eq!(manuals(&state), [(0, Some(1)), (5, Some(0))]);
        drain(&rx);
        send_from_file(&mut state, TuiMessage::MidiNoteOn(60, 100, 0.into()), &tx);
        assert_eq!(drain(&rx), ["on 60 Stop B"]);

        // A key that is held moves with its release, not without it
        state.set_file_manual(0, Some(0), &tx).unwrap();
        assert_eq!(drain(&rx), ["off 60 Stop B"]);
        send_from_file(&mut state, TuiMessage::MidiNoteOff(60, 0.into()), &tx);
        send_from_file(&mut state, TuiMessage::MidiNoteOn(62, 100, 0.into()), &tx);
        assert_eq!(drain(&rx), ["on 62 Stop A"]);
        state.set_file_manual(5, None, &tx).unwrap();
        send_from_file(&mut state, TuiMessage::MidiNoteOn(64, 100, 5.into()), &tx);
        assert!(!drain(&rx).iter().any(|message| message.starts_with("on ")));
        assert!(state.set_file_manual(7, Some(0), &tx).is_err());
        assert!(state.set_file_manual(0, Some(9), &tx).is_err());

        // They are remembered
        let mut settings = ConsoleSettings::default();
        state.console.store(&state.organ, &mut settings);
        state.console = ConsoleState::new(&state.organ, &settings);
        play_file(&mut state, false, &tx);
        assert_eq!(manuals(&state), [(0, Some(0)), (5, None)]);
        // The channels of real keyboards stay as they are
        let piano = MidiSource {
            keyboard: Some(KeyboardInput::new("Piano 20:0", 0)),
            ..MidiSource::from(1)
        };
        assert_eq!(state.manuals_for(&piano), [1]);
        state.forget_midi_file(Path::new("/files/piece.mid"), &tx);
        assert!(state.console.midi_files.is_empty());
    }

    #[test]
    fn a_jump_releases_what_the_midi_file_holds() {
        let (_d, mut state, rx, tx) = console_setup();
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, &tx);
        assert!(state.seek_midi_file(10, &tx).is_err());
        play_file(&mut state, true, &tx);
        let (seek_tx, seek_rx) = mpsc::channel();
        state.midi_seek_tx = Some(seek_tx);
        send_from_file(&mut state, TuiMessage::MidiNoteOn(60, 100, 0.into()), &tx);
        drain(&rx);
        state.seek_midi_file(90, &tx).unwrap();
        assert_eq!(drain(&rx), ["off 60 Stop A"]);
        // Several taps add up, but don't leave the file
        state.skip_midi_file(-15, &tx).unwrap();
        state.skip_midi_file(-15, &tx).unwrap();
        state.skip_midi_file(60, &tx).unwrap();
        state.skip_midi_file(-300, &tx).unwrap();
        let jumps: Vec<Jump> = seek_rx.try_iter().collect();
        let seconds: Vec<_> = jumps.iter().map(|jump| jump.seconds).collect();
        assert_eq!(seconds, [90, 75, 60, 100, 0]);

        // What the player sent before the last jump doesn't count, what comes after does
        let old = TuiMessage::MidiNoteOn(62, 100, 0.into());
        let old = TuiMessage::FromMidiFile(jumps[3].playback, Box::new(old));
        state.handle_tui_message(old, &tx).unwrap();
        assert!(drain(&rx).is_empty());
        assert_eq!(jumps[4].playback, state.midi_playback);
    }

    #[test]
    fn a_failed_recording_only_ends_itself() {
        let (_d, mut state, rx, tx) = console_setup();
        let fail = |state: &mut AppState, number| {
            let done = TuiMessage::AudioRecordingDone(number, Err("disk full".into()));
            state.handle_tui_message(done, &tx).unwrap();
            state.is_recording_audio
        };
        for active in [true, false, true] {
            state.set_audio_recording(active, &tx);
        }
        let numbers = rx.try_iter().filter_map(|message| match message {
            AppMessage::StartAudioRecording(_, number) => Some(number),
            _ => None,
        });
        assert_eq!(numbers.collect::<Vec<_>>(), [1, 2]);
        assert!(state.set_recording_format(RecordingFormat::Flac).is_err());
        assert!(fail(&mut state, 1));
        assert!(!fail(&mut state, 2));
        assert!(state.error_msg.take().unwrap().contains("disk full"));

        // The time is that of what is still running
        state.set_midi_recording(true, &tx);
        let midi_since = state.recording_since().unwrap();
        state.set_audio_recording(true, &tx);
        assert_eq!(state.recording_since(), Some(midi_since));
        state.set_midi_recording(false, &tx);
        assert!(
            state
                .recording_since()
                .is_some_and(|since| since > midi_since)
        );
        state.set_audio_recording(false, &tx);
        assert_eq!(state.recording_since(), None);

        drop(rx);
        state.set_audio_recording(true, &tx);
        state.set_midi_recording(true, &tx);
        assert!(!state.is_recording_audio && !state.is_recording_midi);
        assert!(state.error_msg.is_some());
    }

    #[test]
    fn recordings_keep_the_manuals_of_assigned_keyboards() {
        let (_d, mut state, _rx, tx) = console_setup();
        let recorded = |state: &AppState| state.assigned_inputs.lock().unwrap().keyboards.clone();
        let piano = KeyboardInput::new("Console 20:0", 1);
        state.assign_keyboard(1, piano.clone());
        assert_eq!(recorded(&state), [(piano.clone(), 1)]);
        let source = MidiSource {
            channel: 4,
            keyboard: Some(piano),
            has_controls: true,
            enclosure: None,
        };
        let press = TuiMessage::MidiNoteOn(60, 100, source);
        state.handle_tui_message(press, &tx).unwrap();
        assert_eq!(state.console.held_keys(1).count(), 1);
        let ports = vec!["Console 24:0".to_string()];
        let reconnected = TuiMessage::MidiPortsChanged(ports.clone(), ports);
        state.handle_tui_message(reconnected, &tx).unwrap();
        assert_eq!(state.console.held_keys(1).count(), 0);
        let piano = KeyboardInput::new("Console 24:0", 1);
        assert_eq!(recorded(&state), [(piano, 1)]);

        // Played back, they aren't taken for the controls of other devices
        let learn = ConsoleAction::Learn {
            target: ConsoleTargetKind::Stop,
            index: 0,
            enable: true,
        };
        state.console_action(learn, &tx);
        let panel = MidiSource {
            channel: 1,
            keyboard: Some(KeyboardInput::new("Panel", 0)),
            has_controls: true,
            enclosure: None,
        };
        let press = |state: &mut AppState, source: MidiSource| {
            let message = TuiMessage::MidiNoteOn(36, 100, source);
            state.handle_tui_message(message, &tx).unwrap();
            state.console.engaged_stops.contains(&0)
        };
        press(&mut state, panel.clone());
        let music = MidiSource {
            has_controls: false,
            ..1.into()
        };
        assert!(!press(&mut state, music));
        assert!(press(&mut state, 1.into()));

        // Each manual with a keyboard needs a channel of its own
        let set_channel = ConsoleAction::SetManualChannel {
            index: 0,
            channel: Some(1),
        };
        state.console_action(set_channel, &tx);
        assert_eq!(state.console.manual_channels, [Some(1), Some(15)]);
        assert_eq!(recorded(&state)[0].1, 15);
    }
}
