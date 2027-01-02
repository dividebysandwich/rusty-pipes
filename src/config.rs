use anyhow::Result;
use midir::{MidiInput, MidiInputPort};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

use crate::app::WsMessage;
use crate::audio::{
    get_audio_device_names, get_default_audio_device_name, get_most_outputs,
    get_supported_sample_rates, is_same_device,
};
use crate::audio_outputs::list_output_counts;
use crate::gui_theme::WindowTheme;
use crate::input::KeyboardLayout;
use crate::midi_devices::{MIDI_SCAN_INTERVAL, list_midi_ports};
use crate::recordings::RecordingFormat;
use crate::voice::MAX_NEW_VOICES_PER_BLOCK;

fn default_output_channels() -> u16 {
    2
}

fn default_max_new_voices_per_block() -> usize {
    MAX_NEW_VOICES_PER_BLOCK
}

/// Represents a specific MIDI trigger (Note or SysEx)
fn default_temperament() -> String {
    crate::temperament::EQUAL.to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MidiEventSpec {
    Note {
        channel: u8, // 0-15
        note: u8,
        is_note_off: bool,
    },
    SysEx(Vec<u8>),
    /// A button that sends a control change, when it is pressed
    Controller {
        channel: u8, // 0-15
        controller: u8,
    },
    Program {
        channel: u8, // 0-15
        program: u8,
    },
}

impl MidiEventSpec {
    /// A button was let go, which only counts where that was learned on purpose.
    pub fn is_release(&self) -> bool {
        matches!(
            self,
            Self::Note {
                is_note_off: true,
                ..
            }
        )
    }

    /// Pressing and letting go of a key are events of the same button.
    pub fn is_same_button(&self, other: &Self) -> bool {
        let key_of = |event: &Self| match event {
            Self::Note { channel, note, .. } => Some((*channel, *note)),
            _ => None,
        };
        self == other || (key_of(self).is_some() && key_of(self) == key_of(other))
    }

    /// As `to_string`, but without the state of a note that is pressed.
    pub fn describe(&self) -> String {
        match self {
            Self::Note {
                channel,
                note,
                is_note_off: false,
            } => format!("Ch{} Note {}", channel + 1, note),
            other => other.to_string(),
        }
    }
}

impl fmt::Display for MidiEventSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MidiEventSpec::Note {
                channel,
                note,
                is_note_off,
            } => {
                let status = if *is_note_off { "Off" } else { "On" };
                write!(f, "Ch{} Note {} ({})", channel + 1, note, status)
            }
            MidiEventSpec::SysEx(bytes) => {
                let hex: Vec<String> = bytes.iter().map(|b| format!("{:02X}", b)).collect();
                // Truncate if too long for display
                if hex.len() > 8 {
                    write!(f, "SysEx: {}...", hex[0..8].join(" "))
                } else {
                    write!(f, "SysEx: {}", hex.join(" "))
                }
            }
            MidiEventSpec::Controller {
                channel,
                controller,
            } => write!(f, "Ch{} CC {}", channel + 1, controller),
            MidiEventSpec::Program { channel, program } => {
                write!(f, "Ch{} Program {}", channel + 1, program)
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub enum MidiMappingMode {
    /// All input channels from this device map to a single target channel
    Simple,
    /// Each input channel (0-15) is individually mapped to a target channel
    Complex,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MidiDeviceConfig {
    pub name: String,
    pub enabled: bool,
    pub mapping_mode: MidiMappingMode,
    /// Used if mode is Simple: All inputs go to this channel (0-15)
    pub simple_target_channel: u8,
    /// Used if mode is Complex: Index = Input Channel, Value = Target Channel
    pub complex_mapping: [u8; 16],
}

impl Default for MidiDeviceConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: false,
            mapping_mode: MidiMappingMode::Simple,
            simple_target_channel: 0,
            // Default 1:1 mapping (0->0, 1->1, etc.)
            complex_mapping: std::array::from_fn(|i| i as u8),
        }
    }
}

/// Returns the part of a MIDI port name that stays the same when a device is
/// reconnected. ALSA appends the client and port number, which can change
/// ("Digital Piano MIDI 1 16:0").
pub fn stable_midi_name(name: &str) -> &str {
    let is_number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match name.rsplit_once(' ') {
        Some((base, address))
            if address
                .split_once(':')
                .is_some_and(|(client, port)| is_number(client) && is_number(port)) =>
        {
            base
        }
        _ => name,
    }
}

/// Matches the saved devices with the connected ports. A known device that got
/// a new port number keeps its settings, a new one is added (disabled). Equal
/// devices can't be told apart, so an enabled entry is preferred.
pub fn sync_midi_devices(devices: &mut Vec<MidiDeviceConfig>, port_names: &[String]) {
    for name in port_names {
        if devices.iter().any(|d| d.name == *name) {
            continue;
        }
        let known_device = devices
            .iter_mut()
            .filter(|d| {
                stable_midi_name(&d.name) == stable_midi_name(name) && !port_names.contains(&d.name)
            })
            .min_by_key(|d| !d.enabled);
        if let Some(device) = known_device {
            device.name = name.clone();
        } else {
            devices.push(MidiDeviceConfig {
                name: name.clone(),
                ..Default::default()
            });
        }
    }
}

/// Settings that are saved to the configuration file.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppSettings {
    pub organ_file: Option<PathBuf>,
    pub ir_file: Option<PathBuf>,
    pub reverb_mix: f32,
    pub audio_buffer_frames: usize,
    pub max_ram_gb: f32,
    pub precache: bool,
    /// Keep pre-cached samples in RAM as FLAC
    #[serde(default)]
    pub compress_precache: bool,
    pub convert_to_16bit: bool,
    pub original_tuning: bool,
    /// The temperament of organs that are not played in their original
    /// tuning, see `temperament::TEMPERAMENTS`.
    #[serde(default = "default_temperament")]
    pub temperament: String,
    pub tui_mode: bool,
    pub gain: f32,
    pub polyphony: usize,
    /// Maximum number of new voices spawned per audio block. Smooths the CPU
    /// load from large simultaneous note-on bursts (e.g. dense MIDI playback).
    #[serde(default = "default_max_new_voices_per_block")]
    pub max_new_voices_per_block: usize,
    pub audio_device_name: Option<String>,
    pub sample_rate: u32,
    /// How many outputs of the device are used, as stereo pairs.
    #[serde(default = "default_output_channels")]
    pub output_channels: u16,
    #[serde(default)]
    pub recording_format: RecordingFormat,
    pub keyboard_layout: KeyboardLayout,
    #[serde(default)]
    pub midi_devices: Vec<MidiDeviceConfig>,
    #[serde(default)]
    pub lcd_displays: Vec<LcdDisplayConfig>,
    /// Last-used UI locale (e.g. `"de"`, `"en"`, `"zh-CN"`). When unset
    /// (e.g. on first run, or when the user has never explicitly chosen a
    /// language) the system locale is used at startup.
    #[serde(default)]
    pub locale: Option<String>,
    /// Of the desktop windows.
    #[serde(default)]
    pub theme: WindowTheme,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum LcdColor {
    Off,
    White,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
}

impl Default for LcdColor {
    fn default() -> Self {
        Self::White
    }
}

impl LcdColor {
    pub fn to_byte(&self) -> u8 {
        match self {
            LcdColor::Off => 0,
            LcdColor::White => 1,
            LcdColor::Red => 2,
            LcdColor::Green => 3,
            LcdColor::Yellow => 4,
            LcdColor::Blue => 5,
            LcdColor::Magenta => 6,
            LcdColor::Cyan => 7,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum LcdLineType {
    Empty,
    OrganName,
    SystemStatus, // "Loading... / Ready / CPU: x%"
    LastPreset,
    LastStopChange,
    MidiLog,
    Gain,
    ReverbMix,
    MidiPlayerStatus,
}

impl Default for LcdLineType {
    fn default() -> Self {
        Self::Empty
    }
}

impl fmt::Display for LcdLineType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LcdLineType::Empty => write!(f, "Empty"),
            LcdLineType::OrganName => write!(f, "Organ Name"),
            LcdLineType::SystemStatus => write!(f, "System Status"),
            LcdLineType::LastPreset => write!(f, "Last Preset"),
            LcdLineType::LastStopChange => write!(f, "Last Stop Change"),
            LcdLineType::MidiLog => write!(f, "Last MIDI Log"),
            LcdLineType::Gain => write!(f, "Gain"),
            LcdLineType::ReverbMix => write!(f, "Reverb Mix"),
            LcdLineType::MidiPlayerStatus => write!(f, "MIDI Player Status"),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LcdDisplayConfig {
    pub id: u8, // 7-bit ID
    pub line1: LcdLineType,
    pub line2: LcdLineType,
    pub background_color: LcdColor,
}

impl Default for LcdDisplayConfig {
    fn default() -> Self {
        Self {
            id: 1,
            line1: LcdLineType::OrganName,
            line2: LcdLineType::SystemStatus,
            background_color: LcdColor::White,
        }
    }
}

/// Default settings for a new installation.
impl Default for AppSettings {
    fn default() -> Self {
        Self {
            organ_file: None,
            ir_file: None,
            reverb_mix: 0.5,
            audio_buffer_frames: 256,
            max_ram_gb: 8.0,
            precache: false,
            compress_precache: false,
            convert_to_16bit: false,
            original_tuning: false,
            temperament: default_temperament(),
            tui_mode: false, // Default to GUI
            gain: 0.4,       // Conservative default gain
            polyphony: 128,
            max_new_voices_per_block: default_max_new_voices_per_block(),
            audio_device_name: None,
            sample_rate: 48000,
            output_channels: default_output_channels(),
            recording_format: RecordingFormat::default(),
            keyboard_layout: KeyboardLayout::Qwerty,
            midi_devices: Vec::new(),
            lcd_displays: Vec::new(),
            locale: None,
            theme: WindowTheme::default(),
        }
    }
}

/// A complete configuration passed from the config UI to the main app.
/// This is *not* saved to disk.
#[derive(Clone)]
pub struct RuntimeConfig {
    // --- Saved Settings ---
    pub organ_file: PathBuf,
    pub ir_file: Option<PathBuf>,
    pub reverb_mix: f32,
    pub audio_buffer_frames: usize,
    pub max_ram_gb: f32,
    pub precache: bool,
    pub compress_precache: bool,
    pub convert_to_16bit: bool,
    pub original_tuning: bool,
    pub temperament: String,
    pub gain: f32,
    pub polyphony: usize,
    pub max_new_voices_per_block: usize,

    // --- Runtime-Only Settings ---
    pub midi_file: Option<PathBuf>,
    pub audio_device_name: Option<String>,
    pub sample_rate: u32,
    pub output_channels: u16,
    /// All known devices, connected or not. The enabled ones are used.
    pub midi_devices: Vec<MidiDeviceConfig>,
    pub lcd_displays: Vec<LcdDisplayConfig>,
}

/// Loads settings from disk.
pub fn load_settings() -> Result<AppSettings> {
    // The file is incomplete while it is written
    let _lock = SETTINGS_LOCK.lock().unwrap();
    read_settings()
}

fn read_settings() -> Result<AppSettings> {
    let settings: AppSettings = confy::load("rusty-pipes", "settings")?;
    Ok(settings)
}

/// Held while the settings file is written.
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

/// Saves settings to disk.
pub fn save_settings(settings: &AppSettings) -> Result<()> {
    let _lock = SETTINGS_LOCK.lock().unwrap();
    confy::store("rusty-pipes", "settings", settings)?;
    Ok(())
}

/// Changes some of the saved settings. They are read again first, so that changes
/// made at the same time don't undo each other.
pub fn update_settings(change: impl FnOnce(&mut AppSettings)) -> Result<()> {
    let _lock = SETTINGS_LOCK.lock().unwrap();
    let mut settings = read_settings()?;
    change(&mut settings);
    confy::store("rusty-pipes", "settings", &settings)?;
    Ok(())
}

enum SettingsJob {
    Change(Box<dyn FnOnce(&mut AppSettings) + Send>),
    /// Answers when everything before it is saved.
    Finish(mpsc::Sender<()>),
}

static SETTINGS_QUEUE: LazyLock<mpsc::Sender<SettingsJob>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            // A slider makes many changes in a short time, they are saved together
            let (mut changes, mut waiting) = (Vec::new(), Vec::new());
            for job in std::iter::once(first).chain(rx.try_iter()) {
                match job {
                    SettingsJob::Change(change) => changes.push(change),
                    SettingsJob::Finish(done) => waiting.push(done),
                }
            }
            if !changes.is_empty()
                && let Err(e) = update_settings(|settings| {
                    changes.into_iter().for_each(|change| change(settings))
                })
            {
                log::error!("Failed to persist settings: {:#}", e);
            }
            for done in waiting {
                let _ = done.send(());
            }
        }
    });
    tx
});

/// The same without waiting for the disk. The changes are made in the order of the calls.
pub fn update_settings_later(change: impl FnOnce(&mut AppSettings) + Send + 'static) {
    let _ = SETTINGS_QUEUE.send(SettingsJob::Change(Box::new(change)));
}

/// To be called before the program ends, or the last changes could be lost.
pub fn finish_saving_settings() {
    let (tx, rx) = mpsc::channel();
    let _ = SETTINGS_QUEUE.send(SettingsJob::Finish(tx));
    if rx.recv_timeout(Duration::from_secs(3)).is_err() {
        log::warn!("The last changes of the settings may not be saved");
    }
}

/// Helper to get the Reverb directory, creating it if it doesn't exist.
pub fn get_reverb_directory() -> Result<PathBuf> {
    let config_path = confy::get_configuration_file_path("rusty-pipes", "settings")?;
    let parent = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("No config parent dir"))?;
    let reverb_dir = parent.join("reverb");

    if !reverb_dir.exists() {
        fs::create_dir_all(&reverb_dir)?;
    }
    Ok(reverb_dir)
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct OrganProfile {
    /// Never changes, also not when the organ is renamed or moved. Used in file names.
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// Size of the definition file, to recognise it after it was moved.
    #[serde(default)]
    pub definition_size: u64,
    /// MIDI SysEx command bytes that trigger loading this organ.
    /// We use a hex string for easier JSON editing/viewing, but store as Vec codes in runtime if needed.
    #[serde(default)]
    pub activation_trigger: Option<MidiEventSpec>,
}

#[derive(Debug, Serialize, Deserialize, Default, Clone, PartialEq)]
pub struct OrganLibrary {
    pub organs: Vec<OrganProfile>,
    /// Organs that were removed. Their IDs must not be used for other organs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<OrganProfile>,
}

pub fn load_organ_library() -> Result<OrganLibrary> {
    let lib: OrganLibrary = confy::load("rusty-pipes", "organ_library")?;
    Ok(lib)
}

pub fn save_organ_library(lib: &OrganLibrary) -> Result<()> {
    confy::store("rusty-pipes", "organ_library", lib)?;
    Ok(())
}

/// Scans the reverb directory for supported audio files.
/// Returns a vector of (Display Name, PathBuf).
pub fn get_available_ir_files() -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();

    // Add "None" option logic implicitly, but here we just list files.

    if let Ok(dir) = get_reverb_directory() {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                        match ext.to_lowercase().as_str() {
                            "wav" | "flac" | "mp3" => {
                                let name = path
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("Unknown")
                                    .to_string();
                                files.push((name, path));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    // Sort alphabetically by name
    files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    files
}

/// Helper struct to pass around in the config UIs
pub struct ConfigState {
    pub settings: AppSettings,
    pub midi_file: Option<PathBuf>,

    // List of currently connected system ports: (Port, Name)
    pub system_midi_ports: Vec<(MidiInputPort, String)>,

    pub error_msg: Option<String>,

    // Audio-related fields
    pub available_audio_devices: Vec<String>,
    pub selected_audio_device_name: Option<String>,
    pub available_sample_rates: Vec<u32>,
    pub available_output_counts: Vec<u16>,
    pub available_ir_files: Vec<(String, PathBuf)>,
}

/// State shared between the local configuration UI (GUI/TUI) and the web
/// configuration server. Both read from and write to the same instance, so
/// changes made in either UI become visible in the other.
pub struct ConfigShared {
    pub state: ConfigState,
    /// MIDI input handle used for rescanning system ports on demand.
    pub midi_input_arc: Arc<Mutex<Option<MidiInput>>>,
    /// Set to Some by the web UI when the user clicks "Start". The local UI
    /// polls this; when set, it closes itself and main.rs uses the runtime
    /// config it contains.
    pub web_start_request: Option<RuntimeConfig>,
    /// Set to true when the web UI sends "Quit". The local UI polls this and
    /// closes when set.
    pub web_quit_request: bool,
    /// Bumped whenever shared state is mutated externally. The local UI uses
    /// this to decide whether to refresh internal mirror fields (e.g. the
    /// audio device combo's selected index).
    pub revision: u64,
    /// Tells connected web clients about changes found by `poll_midi_ports`.
    ws_broadcaster: broadcast::Sender<WsMessage>,
    last_midi_scan: Instant,
}

impl ConfigShared {
    pub fn new(
        state: ConfigState,
        midi_input_arc: Arc<Mutex<Option<MidiInput>>>,
        ws_broadcaster: broadcast::Sender<WsMessage>,
    ) -> Self {
        Self {
            state,
            midi_input_arc,
            web_start_request: None,
            web_quit_request: false,
            revision: 0,
            ws_broadcaster,
            last_midi_scan: Instant::now(),
        }
    }

    /// Looks for MIDI devices that were switched on or off, at most once per
    /// scan interval. Returns true if the list has changed.
    pub fn poll_midi_ports(&mut self) -> bool {
        if self.last_midi_scan.elapsed() < MIDI_SCAN_INTERVAL {
            return false;
        }
        let names = |ports: &[(MidiInputPort, String)]| -> Vec<String> {
            ports.iter().map(|(_, name)| name.clone()).collect()
        };
        let old_names = names(&self.state.system_midi_ports);
        let old_revision = self.revision;
        if self.rescan_midi_ports().is_err() || names(&self.state.system_midi_ports) == old_names {
            self.revision = old_revision;
            return false;
        }
        let _ = self.ws_broadcaster.send(WsMessage::Refetch);
        true
    }

    /// Re-enumerates connected MIDI ports and updates the shared state. New
    /// devices appear disabled by default; existing entries keep their
    /// enabled/mapping configuration. Devices that disappear stay in the
    /// settings list (so unplugging a device doesn't lose its mapping) but
    /// will not appear in `system_midi_ports`.
    pub fn rescan_midi_ports(&mut self) -> Result<()> {
        self.last_midi_scan = Instant::now();
        let mut new_ports = Vec::new();
        if let Some(midi_in) = self.midi_input_arc.lock().unwrap().as_ref() {
            new_ports = list_midi_ports(midi_in);
            let names: Vec<String> = new_ports.iter().map(|(_, name)| name.clone()).collect();
            sync_midi_devices(&mut self.state.settings.midi_devices, &names);
        }
        self.state.system_midi_ports = new_ports;
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
}

impl ConfigState {
    /// Create a deep copy of the state. Used to share state between the
    /// local UI's working snapshot and the shared `ConfigShared`.
    pub fn clone_snapshot(&self) -> Self {
        Self {
            settings: self.settings.clone(),
            midi_file: self.midi_file.clone(),
            system_midi_ports: self.system_midi_ports.clone(),
            error_msg: self.error_msg.clone(),
            available_audio_devices: self.available_audio_devices.clone(),
            selected_audio_device_name: self.selected_audio_device_name.clone(),
            available_sample_rates: self.available_sample_rates.clone(),
            available_output_counts: self.available_output_counts.clone(),
            available_ir_files: self.available_ir_files.clone(),
        }
    }

    pub fn new(
        mut settings: AppSettings,
        midi_input_arc: &Arc<Mutex<Option<MidiInput>>>,
    ) -> Result<Self> {
        let mut error_msg = None;

        let mut system_midi_ports = Vec::new();

        if let Some(midi_in) = midi_input_arc.lock().unwrap().as_ref() {
            system_midi_ports = list_midi_ports(midi_in);
            let names: Vec<String> = system_midi_ports
                .iter()
                .map(|(_, name)| name.clone())
                .collect();
            sync_midi_devices(&mut settings.midi_devices, &names);
        } else {
            error_msg = Some("Failed to initialize MIDI.".to_string());
        }

        let mut available_audio_devices = Vec::new();
        let mut selected_audio_device_name = None;

        match get_audio_device_names() {
            Ok(names) => {
                if names.is_empty() {
                    let msg = "No audio output devices found.".to_string();
                    error_msg = Some(error_msg.map_or(msg.clone(), |e| format!("{} {}", e, msg)));
                }
                available_audio_devices = names;
            }
            Err(e) => {
                let msg = format!("Error finding audio devices: {}", e);
                error_msg = Some(error_msg.map_or(msg.clone(), |err| format!("{} {}", err, msg)));
            }
        }

        // Try to select the saved audio device
        if let Some(saved_name) = &settings.audio_device_name {
            selected_audio_device_name = available_audio_devices
                .iter()
                .find(|name| is_same_device(name, saved_name))
                .cloned();
        }

        // If no saved device, try to select the system default
        if selected_audio_device_name.is_none() {
            if let Ok(Some(default_name)) = get_default_audio_device_name() {
                if available_audio_devices.contains(&default_name) {
                    selected_audio_device_name = Some(default_name);
                }
            }
        }

        // Get available sample rates for the selected audio device
        let available_sample_rates = get_supported_sample_rates(selected_audio_device_name.clone())
            .unwrap_or_else(|_| vec![44100, 48000]);

        // If the current setting (e.g. default 48000) is not supported by the device,
        // auto-select the best available one.
        if !available_sample_rates.contains(&settings.sample_rate) {
            if available_sample_rates.contains(&48000) {
                settings.sample_rate = 48000;
            } else if available_sample_rates.contains(&44100) {
                settings.sample_rate = 44100;
            } else if let Some(&first) = available_sample_rates.first() {
                settings.sample_rate = first;
            }
        }

        let available_ir_files = get_available_ir_files();

        let mut state = Self {
            settings,
            midi_file: None,
            system_midi_ports,
            error_msg,
            available_audio_devices,
            selected_audio_device_name,
            available_sample_rates,
            available_output_counts: Vec::new(),
            available_ir_files,
        };
        state.refresh_output_counts();
        Ok(state)
    }

    /// Has to be called after every change of the audio device or the sample rate.
    pub fn refresh_output_counts(&mut self) {
        let device = self.selected_audio_device_name.clone();
        let most = get_most_outputs(device, self.settings.sample_rate).unwrap_or_else(|e| {
            log::warn!("Can't tell how many outputs the audio device has: {:#}", e);
            default_output_channels()
        });
        self.available_output_counts = list_output_counts(most, self.settings.output_channels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, channel: u8) -> MidiDeviceConfig {
        MidiDeviceConfig {
            name: name.to_string(),
            enabled: true,
            simple_target_channel: channel,
            ..Default::default()
        }
    }

    fn sync(devices: &mut Vec<MidiDeviceConfig>, ports: &[&str]) -> Vec<(String, bool, u8)> {
        let ports: Vec<String> = ports.iter().map(|p| p.to_string()).collect();
        sync_midi_devices(devices, &ports);
        devices
            .iter()
            .map(|d| (d.name.clone(), d.enabled, d.simple_target_channel))
            .collect()
    }

    #[test]
    fn device_keeps_settings_with_new_port_number() {
        let mut devices = vec![device("Piano:Piano MIDI 1 16:0", 3)];
        assert_eq!(
            sync(
                &mut devices,
                &["Through:Through 14:0", "Piano:Piano MIDI 1 24:0"]
            ),
            [
                ("Piano:Piano MIDI 1 24:0".to_string(), true, 3),
                ("Through:Through 14:0".to_string(), false, 0),
            ]
        );
        // Switched off: stays in the list
        assert_eq!(sync(&mut devices, &[]).len(), 2);
    }

    #[test]
    fn equal_devices_are_not_mixed_up() {
        let mut devices = vec![device("Keys:Keys 20:0", 1)];
        assert_eq!(
            sync(&mut devices, &["Keys:Keys 24:0", "Keys:Keys 20:0"]),
            [
                ("Keys:Keys 20:0".to_string(), true, 1),
                ("Keys:Keys 24:0".to_string(), false, 0),
            ]
        );
        // An enabled device wins over a disabled one with the same name
        let mut devices = vec![
            MidiDeviceConfig {
                enabled: false,
                ..device("Keys:Keys 20:0", 1)
            },
            device("Keys:Keys 24:0", 2),
        ];
        assert_eq!(
            sync(&mut devices, &["Keys:Keys 28:0"])[1],
            ("Keys:Keys 28:0".to_string(), true, 2)
        );
        // Names without a port number only match exactly
        let mut devices = vec![device("Organ 1", 1)];
        assert_eq!(sync(&mut devices, &["Organ 2"]).len(), 2);
    }
}
