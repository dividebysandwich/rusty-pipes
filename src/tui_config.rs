use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use midir::MidiInput;
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
};
use rust_i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::app::LOGO;
use crate::audio::get_supported_sample_rates;
use crate::config::{AppSettings, ConfigShared, ConfigState, RuntimeConfig};
use crate::tui::{cleanup_terminal, setup_terminal};
use crate::tui_filepicker;
use crate::tui_lcd;
use crate::tui_midi;

#[derive(Clone)]
enum ConfigMode {
    Main,
    AudioSelection,
    SampleRateSelection,
    IrSelection,              // Reverb Impulse Response File selection
    TextInput(usize, String), // Holds (config_index, buffer)
    MidiDeviceList,           // List of detected devices
    MidiMapping(usize),       // Editing device at specific index in settings.midi_devices
    LcdConfig,                // New LCD Config Mode
}

struct TuiConfigState {
    config_state: ConfigState,
    list_state: ListState,
    audio_list_state: ListState,
    sample_rate_list_state: ListState,
    ir_list_state: ListState,
    midi_dev_list_state: ListState,
    midi_mapping_state: tui_midi::TuiMidiState,
    lcd_state: tui_lcd::TuiLcdState,
    mode: ConfigMode,
}

#[derive(Copy, Clone, PartialEq)]
enum SettingRow {
    OrganFile = 0,
    MidiDevices = 1,
    MidiFile = 2,
    AudioDevice = 3,
    SampleRate = 4,
    ReverbIRFile = 5,
    ReverbMix = 6,
    Gain = 7,
    Polyphony = 8,
    AudioBuffer = 9,
    MaxRAMGB = 10,
    Precache = 11,
    CompressPrecache = 12,
    ConvertTo16Bit = 13,
    OriginalTuning = 14,
    LcdConfiguration = 15,
    Start = 16,
    Quit = 17,
}

const SETTING_ROWS: usize = SettingRow::Quit as usize + 1;

impl SettingRow {
    // The "Safe Helper"
    pub fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::OrganFile),
            1 => Some(Self::MidiDevices),
            2 => Some(Self::MidiFile),
            3 => Some(Self::AudioDevice),
            4 => Some(Self::SampleRate),
            5 => Some(Self::ReverbIRFile),
            6 => Some(Self::ReverbMix),
            7 => Some(Self::Gain),
            8 => Some(Self::Polyphony),
            9 => Some(Self::AudioBuffer),
            10 => Some(Self::MaxRAMGB),
            11 => Some(Self::Precache),
            12 => Some(Self::CompressPrecache),
            13 => Some(Self::ConvertTo16Bit),
            14 => Some(Self::OriginalTuning),
            15 => Some(Self::LcdConfiguration),
            16 => Some(Self::Start),
            17 => Some(Self::Quit),
            _ => None,
        }
    }
}

// Helper to get the display string for a config item
fn get_item_display(idx: usize, state: &ConfigState) -> String {
    let settings = &state.settings;
    let row = SettingRow::from_index(idx).unwrap(); // Safe unwrap
    match row {
        SettingRow::OrganFile => t!(
            "tui_config.fmt_organ",
            val = path_to_str(settings.organ_file.as_deref())
        )
        .to_string(),
        SettingRow::AudioDevice => {
            let val = state
                .selected_audio_device_name
                .as_deref()
                .unwrap_or("Default");
            t!("tui_config.fmt_audio", val = val).to_string()
        }
        SettingRow::SampleRate => t!("tui_config.fmt_rate", val = settings.sample_rate).to_string(),
        SettingRow::MidiDevices => {
            let count = settings.midi_devices.iter().filter(|d| d.enabled).count();
            t!("tui_config.fmt_midi_devs", count = count).to_string()
        }
        SettingRow::MidiFile => t!(
            "tui_config.fmt_midi_file",
            val = path_to_str(state.midi_file.as_deref())
        )
        .to_string(),
        SettingRow::ReverbIRFile => t!(
            "tui_config.fmt_ir",
            val = path_to_str(settings.ir_file.as_deref())
        )
        .to_string(),
        SettingRow::ReverbMix => t!(
            "tui_config.fmt_mix",
            val = format!("{:.2}", settings.reverb_mix)
        )
        .to_string(),
        SettingRow::Gain => {
            t!("tui_config.fmt_gain", val = format!("{:.2}", settings.gain)).to_string()
        }
        SettingRow::Polyphony => t!("tui_config.fmt_poly", val = settings.polyphony).to_string(),
        SettingRow::AudioBuffer => {
            t!("tui_config.fmt_buffer", val = settings.audio_buffer_frames).to_string()
        }
        SettingRow::MaxRAMGB => t!("tui_config.fmt_preload", val = settings.max_ram_gb).to_string(),
        SettingRow::Precache => t!(
            "tui_config.fmt_precache",
            val = bool_to_str(settings.precache)
        )
        .to_string(),
        SettingRow::CompressPrecache => t!(
            "tui_config.fmt_compress",
            val = bool_to_str(settings.compress_precache)
        )
        .to_string(),
        SettingRow::ConvertTo16Bit => t!(
            "tui_config.fmt_convert",
            val = bool_to_str(settings.convert_to_16bit)
        )
        .to_string(),
        // Either the original tuning or one of the temperaments
        SettingRow::OriginalTuning if settings.original_tuning => t!(
            "tui_config.fmt_tuning",
            val = bool_to_str(settings.original_tuning)
        )
        .to_string(),
        SettingRow::OriginalTuning => t!(
            "tui_config.fmt_tuning",
            val = format!(
                "{} ({})",
                bool_to_str(false),
                crate::temperament::title(&settings.temperament)
            )
        )
        .to_string(),
        SettingRow::LcdConfiguration => t!(
            "tui_config.fmt_lcd_config",
            count = settings.lcd_displays.len()
        )
        .to_string(),
        SettingRow::Start => t!("config.btn_start").to_string(),
        SettingRow::Quit => t!("config.btn_quit").to_string(),
    }
}

fn bool_to_str(val: bool) -> String {
    if val {
        t!("tui_config.val_on").to_string()
    } else {
        t!("tui_config.val_off").to_string()
    }
}

fn path_to_str(path: Option<&std::path::Path>) -> String {
    path.and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map_or(t!("config.status_none").to_string(), |s| s.to_string())
}

/// Runs the TUI configuration loop.
pub fn run_config_ui(
    settings: AppSettings,
    midi_input_arc: Arc<Mutex<Option<MidiInput>>>,
    shared: Arc<Mutex<ConfigShared>>,
) -> Result<Option<RuntimeConfig>> {
    let mut terminal = setup_terminal()?;

    // Populate shared state from settings if it hasn't been already.
    {
        let mut s = shared.lock().unwrap();
        if s.state.available_audio_devices.is_empty()
            && s.state.system_midi_ports.is_empty()
            && s.state.available_ir_files.is_empty()
        {
            s.state = ConfigState::new(settings, &midi_input_arc)?;
            s.revision = s.revision.wrapping_add(1);
        }
    }

    // Set up initial list-state selections from current shared state.
    let (initial_audio_index, initial_ir_index) = {
        let s = shared.lock().unwrap();
        let audio_idx = s
            .state
            .selected_audio_device_name
            .as_ref()
            .and_then(|selected_name| {
                s.state
                    .available_audio_devices
                    .iter()
                    .position(|name| name == selected_name)
            })
            .map_or(0, |i| i + 1);
        let ir_idx = s
            .state
            .settings
            .ir_file
            .as_ref()
            .and_then(|current_path| {
                s.state
                    .available_ir_files
                    .iter()
                    .position(|(_, path)| path == current_path)
            })
            .map(|i| i + 1)
            .unwrap_or(0);
        (audio_idx, ir_idx)
    };

    let mut audio_list_state = ListState::default();
    audio_list_state.select(Some(initial_audio_index));

    let mut ir_list_state = ListState::default();
    ir_list_state.select(Some(initial_ir_index));

    // Local TuiConfigState — the config_state field is a *snapshot* that we
    // refresh from the shared mutex at the start of every poll iteration.
    // Existing draw/event code reads/writes this snapshot; we propagate its
    // mutations back to shared state at the end of each iteration.
    let snapshot = shared.lock().unwrap().state.clone_snapshot();
    let mut state = TuiConfigState {
        config_state: snapshot,
        list_state: ListState::default(),
        audio_list_state,
        midi_dev_list_state: ListState::default(),
        midi_mapping_state: tui_midi::TuiMidiState::new(),
        sample_rate_list_state: ListState::default(),
        ir_list_state,
        lcd_state: tui_lcd::TuiLcdState::new(),
        mode: ConfigMode::Main,
    };
    state.list_state.select(Some(0));
    state.midi_dev_list_state.select(Some(0));

    let mut final_config: Option<RuntimeConfig> = None;
    let mut last_seen_revision: u64 = shared.lock().unwrap().revision;

    'config_loop: loop {
        // --- Sync local <-> shared at the top of each iteration ---
        {
            let mut s = shared.lock().unwrap();
            if let Some(rc) = s.web_start_request.take() {
                final_config = Some(rc);
                break 'config_loop;
            }
            if s.web_quit_request {
                s.web_quit_request = false;
                break 'config_loop;
            }
            if s.revision == last_seen_revision {
                // No external mutation: push our local snapshot.
                s.state = state.config_state.clone_snapshot();
                s.revision = s.revision.wrapping_add(1);
                last_seen_revision = s.revision;
            } else {
                // Web mutated: adopt their view (our latest event-driven
                // mutation, if any, is discarded — last writer wins).
                state.config_state = s.state.clone_snapshot();
                last_seen_revision = s.revision;
            }
            if s.poll_midi_ports() {
                // Keep the cursor on the same device
                let selected = state
                    .midi_dev_list_state
                    .selected()
                    .and_then(|i| state.config_state.system_midi_ports.get(i))
                    .map(|(_, name)| name.clone());
                state.config_state = s.state.clone_snapshot();
                last_seen_revision = s.revision;
                let index = state
                    .config_state
                    .system_midi_ports
                    .iter()
                    .position(|(_, name)| Some(name) == selected.as_ref())
                    .unwrap_or(0);
                state.midi_dev_list_state.select(Some(index));
            }
        }

        terminal.draw(|f| draw_config_ui(f, &mut state))?;

        if !event::poll(Duration::from_millis(50))? {
            continue;
        }

        let event = event::read()?;
        if let Event::Key(key) = event {
            if key.kind != KeyEventKind::Press {
                continue;
            }

            let current_mode = state.mode.clone();

            match current_mode {
                ConfigMode::Main => {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break 'config_loop,
                        KeyCode::Down | KeyCode::Char('j') => {
                            let i = state.list_state.selected().map_or(0, |i| (i + 1) % SETTING_ROWS);
                            state.list_state.select(Some(i));
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            let last = SETTING_ROWS - 1;
                            let i = state
                                .list_state
                                .selected()
                                .map_or(last, |i| (i + last) % SETTING_ROWS);
                            state.list_state.select(Some(i));
                        }
                        KeyCode::Enter => {
                            if let Some(idx) = state.list_state.selected() {
                                match SettingRow::from_index(idx).unwrap() {
                                    SettingRow::OrganFile => {
                                        // Organ File
                                        let path = tui_filepicker::run_file_picker(
                                            &mut terminal,
                                            &t!("config.picker_organ"),
                                            &["organ", "orgue", "Organ_Hauptwerk_xml", "xml"],
                                        )?;
                                        if let Some(p) = path {
                                            state.config_state.settings.organ_file = Some(p);
                                        }
                                    }
                                    SettingRow::AudioDevice => {
                                        // Audio Device
                                        state.mode = ConfigMode::AudioSelection;
                                    }
                                    SettingRow::SampleRate => {
                                        state.mode = ConfigMode::SampleRateSelection;
                                    }
                                    SettingRow::MidiDevices => {
                                        state.mode = ConfigMode::MidiDeviceList;
                                    }
                                    SettingRow::MidiFile => {
                                        // MIDI File
                                        let path = tui_filepicker::run_file_picker(
                                            &mut terminal,
                                            &t!("config.picker_midi"),
                                            &["mid", "midi"],
                                        )?;
                                        state.config_state.midi_file = path;
                                    }
                                    SettingRow::ReverbIRFile => {
                                        // IR File
                                        state.mode = ConfigMode::IrSelection;
                                    }
                                    SettingRow::ReverbMix => {
                                        // Reverb Mix
                                        let buffer =
                                            state.config_state.settings.reverb_mix.to_string();
                                        state.mode = ConfigMode::TextInput(idx, buffer);
                                    }
                                    SettingRow::Gain => {
                                        // Gain
                                        let gain = state.config_state.settings.gain.to_string();
                                        state.mode = ConfigMode::TextInput(idx, gain);
                                    }
                                    SettingRow::Polyphony => {
                                        // Polyphony
                                        let polyphony =
                                            state.config_state.settings.polyphony.to_string();
                                        state.mode = ConfigMode::TextInput(idx, polyphony);
                                    }
                                    SettingRow::AudioBuffer => {
                                        // Audio Buffer
                                        let buffer = state
                                            .config_state
                                            .settings
                                            .audio_buffer_frames
                                            .to_string();
                                        state.mode = ConfigMode::TextInput(idx, buffer);
                                    }
                                    SettingRow::MaxRAMGB => {
                                        // Max RAM GB
                                        if !state.config_state.settings.precache {
                                            let buffer =
                                                state.config_state.settings.max_ram_gb.to_string();
                                            state.mode = ConfigMode::TextInput(idx, buffer);
                                        }
                                    }
                                    SettingRow::Precache => {
                                        state.config_state.settings.precache =
                                            !state.config_state.settings.precache
                                    }
                                    SettingRow::CompressPrecache => {
                                        if state.config_state.settings.precache {
                                            state.config_state.settings.compress_precache =
                                                !state.config_state.settings.compress_precache
                                        }
                                    }
                                    SettingRow::ConvertTo16Bit => {
                                        state.config_state.settings.convert_to_16bit =
                                            !state.config_state.settings.convert_to_16bit
                                    }
                                    SettingRow::OriginalTuning => {
                                        // The original tuning, then each of the
                                        // temperaments, then the original again
                                        let settings = &mut state.config_state.settings;
                                        let next = crate::temperament::next(&settings.temperament);
                                        if settings.original_tuning {
                                            settings.original_tuning = false;
                                            settings.temperament =
                                                crate::temperament::EQUAL.to_string();
                                        } else if next == crate::temperament::EQUAL {
                                            settings.original_tuning = true;
                                        } else {
                                            settings.temperament = next.to_string();
                                        }
                                    }
                                    SettingRow::LcdConfiguration => {
                                        state.mode = ConfigMode::LcdConfig;
                                    }
                                    SettingRow::Start => {
                                        // Start
                                        if state.config_state.settings.organ_file.is_none() {
                                            state.config_state.error_msg =
                                                Some(t!("config.warn_select_organ").to_string());
                                        } else {
                                            let s = &state.config_state.settings;
                                            final_config = Some(RuntimeConfig {
                                                organ_file: s.organ_file.clone().unwrap(),
                                                ir_file: s.ir_file.clone(),
                                                reverb_mix: s.reverb_mix,
                                                audio_buffer_frames: s.audio_buffer_frames,
                                                max_ram_gb: s.max_ram_gb,
                                                precache: s.precache,
                                                compress_precache: s.compress_precache,
                                                convert_to_16bit: s.convert_to_16bit,
                                                original_tuning: s.original_tuning,
                                                temperament: s.temperament.clone(),
                                                midi_file: state.config_state.midi_file.clone(),
                                                midi_devices: s.midi_devices.clone(),
                                                gain: s.gain,
                                                polyphony: s.polyphony,
                                                max_new_voices_per_block: s
                                                    .max_new_voices_per_block,
                                                audio_device_name: state
                                                    .config_state
                                                    .selected_audio_device_name
                                                    .clone(),
                                                sample_rate: s.sample_rate,
                                                output_channels: s.output_channels,
                                                lcd_displays: s.lcd_displays.clone(),
                                            });
                                            break 'config_loop;
                                        }
                                    }
                                    SettingRow::Quit => break 'config_loop, // Quit
                                }
                            }
                        }
                        _ => {}
                    }
                }
                ConfigMode::MidiDeviceList => {
                    let count = state.config_state.system_midi_ports.len();
                    match key.code {
                        KeyCode::Esc => state.mode = ConfigMode::Main,
                        KeyCode::Down | KeyCode::Char('j') => {
                            if count > 0 {
                                let i = state
                                    .midi_dev_list_state
                                    .selected()
                                    .map_or(0, |i| (i + 1) % count);
                                state.midi_dev_list_state.select(Some(i));
                            }
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            if count > 0 {
                                let i = state
                                    .midi_dev_list_state
                                    .selected()
                                    .map_or(count - 1, |i| (i + count - 1) % count);
                                state.midi_dev_list_state.select(Some(i));
                            }
                        }
                        KeyCode::Char(' ') => {
                            // Toggle Enabled
                            if let Some(idx) = state.midi_dev_list_state.selected() {
                                if let Some((_, name)) =
                                    state.config_state.system_midi_ports.get(idx)
                                {
                                    if let Some(cfg) = state
                                        .config_state
                                        .settings
                                        .midi_devices
                                        .iter_mut()
                                        .find(|d| d.name == *name)
                                    {
                                        cfg.enabled = !cfg.enabled;
                                    }
                                }
                            }
                        }
                        KeyCode::Enter => {
                            // Go to Mapping
                            if let Some(idx) = state.midi_dev_list_state.selected() {
                                if let Some((_, name)) =
                                    state.config_state.system_midi_ports.get(idx)
                                {
                                    // We need to find the index in settings.midi_devices
                                    if let Some(cfg_idx) = state
                                        .config_state
                                        .settings
                                        .midi_devices
                                        .iter()
                                        .position(|d| d.name == *name)
                                    {
                                        // Reset the midi state for the new device
                                        state.midi_mapping_state = tui_midi::TuiMidiState::new();
                                        state.mode = ConfigMode::MidiMapping(cfg_idx);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                ConfigMode::MidiMapping(idx) => {
                    let action = if let Some(device) =
                        state.config_state.settings.midi_devices.get_mut(idx)
                    {
                        tui_midi::handle_input(key, &mut state.midi_mapping_state, device)
                    } else {
                        tui_midi::MappingAction::Back
                    };

                    match action {
                        tui_midi::MappingAction::Back => state.mode = ConfigMode::MidiDeviceList,
                        _ => {}
                    }
                }
                ConfigMode::LcdConfig => {
                    let action = tui_lcd::handle_input(
                        key,
                        &mut state.lcd_state,
                        &mut state.config_state.settings.lcd_displays,
                    );

                    if let tui_lcd::LcdConfigAction::Back = action {
                        state.mode = ConfigMode::Main;
                    }
                }
                ConfigMode::AudioSelection => {
                    match key.code {
                        KeyCode::Esc => state.mode = ConfigMode::Main,
                        KeyCode::Down | KeyCode::Char('j') => {
                            let len = state.config_state.available_audio_devices.len() + 1; // +1 for "Default"
                            if len > 0 {
                                let i = state
                                    .audio_list_state
                                    .selected()
                                    .map_or(0, |i| (i + 1) % len);
                                state.audio_list_state.select(Some(i));
                            }
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            let len = state.config_state.available_audio_devices.len() + 1; // +1 for "Default"
                            if len > 0 {
                                let i = state
                                    .audio_list_state
                                    .selected()
                                    .map_or(len - 1, |i| (i + len - 1) % len);
                                state.audio_list_state.select(Some(i));
                            }
                        }
                        KeyCode::Enter => {
                            if let Some(idx) = state.audio_list_state.selected() {
                                // Update selection
                                if idx == 0 {
                                    state.config_state.selected_audio_device_name = None;
                                } else {
                                    state.config_state.selected_audio_device_name = state
                                        .config_state
                                        .available_audio_devices
                                        .get(idx - 1)
                                        .cloned();
                                }

                                // REFRESH RATES
                                if let Ok(rates) = get_supported_sample_rates(
                                    state.config_state.selected_audio_device_name.clone(),
                                ) {
                                    state.config_state.available_sample_rates = rates;
                                    // Reset current selection if invalid
                                    if !state
                                        .config_state
                                        .available_sample_rates
                                        .contains(&state.config_state.settings.sample_rate)
                                    {
                                        if let Some(&first) =
                                            state.config_state.available_sample_rates.first()
                                        {
                                            state.config_state.settings.sample_rate = first;
                                        }
                                    }
                                }
                                state.config_state.refresh_output_counts();
                            }
                            state.mode = ConfigMode::Main;
                        }
                        _ => {}
                    }
                }
                ConfigMode::SampleRateSelection => match key.code {
                    KeyCode::Esc => state.mode = ConfigMode::Main,
                    KeyCode::Down | KeyCode::Char('j') => {
                        let len = state.config_state.available_sample_rates.len();
                        if len > 0 {
                            let i = state
                                .sample_rate_list_state
                                .selected()
                                .map_or(0, |i| (i + 1) % len);
                            state.sample_rate_list_state.select(Some(i));
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        let len = state.config_state.available_sample_rates.len();
                        if len > 0 {
                            let i = state
                                .sample_rate_list_state
                                .selected()
                                .map_or(len - 1, |i| (i + len - 1) % len);
                            state.sample_rate_list_state.select(Some(i));
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(idx) = state.sample_rate_list_state.selected() {
                            if let Some(&rate) = state.config_state.available_sample_rates.get(idx)
                            {
                                state.config_state.settings.sample_rate = rate;
                                state.config_state.refresh_output_counts();
                            }
                        }
                        state.mode = ConfigMode::Main;
                    }
                    _ => {}
                },
                ConfigMode::IrSelection => {
                    match key.code {
                        KeyCode::Esc => state.mode = ConfigMode::Main,
                        KeyCode::Down | KeyCode::Char('j') => {
                            let len = state.config_state.available_ir_files.len() + 1; // +1 for "None"
                            if len > 0 {
                                let i = state.ir_list_state.selected().map_or(0, |i| (i + 1) % len);
                                state.ir_list_state.select(Some(i));
                            }
                        }
                        KeyCode::Up | KeyCode::Char('k') => {
                            let len = state.config_state.available_ir_files.len() + 1;
                            if len > 0 {
                                let i = state
                                    .ir_list_state
                                    .selected()
                                    .map_or(len - 1, |i| (i + len - 1) % len);
                                state.ir_list_state.select(Some(i));
                            }
                        }
                        KeyCode::Enter => {
                            if let Some(idx) = state.ir_list_state.selected() {
                                if idx == 0 {
                                    state.config_state.settings.ir_file = None;
                                } else {
                                    if let Some((_, path)) =
                                        state.config_state.available_ir_files.get(idx - 1)
                                    {
                                        state.config_state.settings.ir_file = Some(path.clone());
                                    }
                                }
                            }
                            state.mode = ConfigMode::Main;
                        }
                        _ => {}
                    }
                }
                ConfigMode::TextInput(idx, mut buffer) => {
                    match key.code {
                        KeyCode::Char(c) => {
                            buffer.push(c);
                            state.mode = ConfigMode::TextInput(idx, buffer); // Update buffer in state
                        }
                        KeyCode::Backspace => {
                            buffer.pop();
                            state.mode = ConfigMode::TextInput(idx, buffer);
                        }
                        KeyCode::Esc => state.mode = ConfigMode::Main,
                        KeyCode::Enter => {
                            match SettingRow::from_index(idx).unwrap() {
                                SettingRow::ReverbMix => {
                                    if let Ok(val) = buffer.parse::<f32>() {
                                        state.config_state.settings.reverb_mix =
                                            val.clamp(0.0, 1.0);
                                    }
                                }
                                SettingRow::Gain => {
                                    if let Ok(val) = buffer.parse::<f32>() {
                                        state.config_state.settings.gain = val.clamp(0.0, 1.0);
                                    }
                                }
                                SettingRow::Polyphony => {
                                    if let Ok(val) = buffer.parse::<usize>() {
                                        state.config_state.settings.polyphony = val.clamp(1, 1024);
                                    }
                                }
                                SettingRow::AudioBuffer => {
                                    if let Ok(val) = buffer.parse::<usize>() {
                                        state.config_state.settings.audio_buffer_frames = val;
                                    }
                                }
                                SettingRow::MaxRAMGB => {
                                    if let Ok(val) = buffer.parse::<f32>() {
                                        state.config_state.settings.max_ram_gb = val;
                                    }
                                }
                                _ => {}
                            }
                            state.mode = ConfigMode::Main;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    cleanup_terminal()?;
    Ok(final_config)
}

/// Renders the Configuration UI.
fn draw_config_ui(frame: &mut Frame, state: &mut TuiConfigState) {
    let area = frame.area();

    // Check if we are in a fullscreen sub-mode (Mapping)
    if let ConfigMode::MidiMapping(idx) = state.mode {
        // Clone device to avoid double borrow (one mutable for state, one immutable for device)
        if let Some(dev) = state.config_state.settings.midi_devices.get(idx).cloned() {
            tui_midi::draw(frame, area, &mut state.midi_mapping_state, &dev);
            return;
        }
    }

    // --- Calculate header height ---
    let pipes_lines_count = LOGO.lines().count();
    let header_height = (pipes_lines_count + 5) as u16;

    // --- Main Layout ---
    let main_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_height), // Pipes + Title
            Constraint::Min(0),                // Config List
            Constraint::Length(3),             // Help/Error
        ])
        .split(area);

    // --- Build the header ---
    let orange_style = Style::default().fg(Color::Rgb(255, 165, 0));
    let gray_style = Style::default().fg(Color::Gray);
    let white_style = Style::default().fg(Color::White);

    let mut header_lines: Vec<Line> = LOGO
        .lines()
        .map(|line| Line::from(Span::styled(line, gray_style)))
        .collect();
    header_lines.push(Line::from(Span::styled(
        t!("config.subtitle"),
        orange_style,
    )));
    header_lines.push(Line::from("")); // Blank line
    header_lines.push(Line::from(Span::styled(
        t!("tui_config.header_title"),
        white_style.add_modifier(Modifier::BOLD),
    )));

    let title_widget = Paragraph::new(header_lines)
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL).title_bottom(
            Line::from(format!(" v{} ", env!("CARGO_PKG_VERSION"))).right_aligned(),
        ));

    frame.render_widget(title_widget, main_layout[0]);

    // Build config items
    let items: Vec<ListItem> = (0..SETTING_ROWS)
        .map(|i| {
            let text = get_item_display(i, &state.config_state);
            let mut list_item = ListItem::new(text.clone());
            let row = SettingRow::from_index(i);

            // Style the "Start" button
            if row == Some(SettingRow::Start) {
                list_item = list_item.style(
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                );
            }

            // Style the Disabled RAM option
            if row == Some(SettingRow::MaxRAMGB) && state.config_state.settings.precache {
                list_item = list_item.style(Style::default().fg(Color::DarkGray));
            }

            // Compression only applies to pre-cached samples
            if row == Some(SettingRow::CompressPrecache) && !state.config_state.settings.precache {
                list_item = list_item.style(Style::default().fg(Color::DarkGray));
            }

            list_item
        })
        .collect();

    let list_widget = List::new(items)
        .block(Block::default().borders(Borders::ALL).title("Settings"))
        .highlight_style(Style::default().fg(Color::Black).bg(Color::Cyan))
        .highlight_symbol("» ");
    frame.render_stateful_widget(list_widget, main_layout[1], &mut state.list_state);

    // Footer
    let footer_text = if let Some(err) = &state.config_state.error_msg {
        Line::styled(err.clone(), Style::default().fg(Color::Red))
    } else {
        Line::from(t!("tui_config.footer_nav").to_string())
    };
    let footer = Paragraph::new(footer_text)
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL));
    frame.render_widget(footer, main_layout[2]);

    // --- Modals ---
    match state.mode {
        ConfigMode::MidiDeviceList => {
            draw_midi_device_list(frame, state);
        }
        ConfigMode::LcdConfig => {
            tui_lcd::draw(
                frame,
                frame.area(),
                &mut state.lcd_state,
                &state.config_state.settings.lcd_displays,
            );
        }
        ConfigMode::AudioSelection => {
            let mut items = vec![t!("config.status_default").to_string()];
            items.extend(state.config_state.available_audio_devices.iter().cloned());
            draw_modal_list(
                frame,
                &t!("tui_config.title_select_audio"),
                &items,
                &mut state.audio_list_state,
            );
        }
        ConfigMode::SampleRateSelection => {
            let items: Vec<String> = state
                .config_state
                .available_sample_rates
                .iter()
                .map(|r| format!("{}", r))
                .collect();
            draw_modal_list(
                frame,
                &t!("tui_config.title_select_rate"),
                &items,
                &mut state.sample_rate_list_state,
            );
        }
        ConfigMode::IrSelection => {
            let mut items = vec![format!("[ {} ]", t!("config.status_no_reverb"))];
            items.extend(
                state
                    .config_state
                    .available_ir_files
                    .iter()
                    .map(|(name, _)| name.clone()),
            );

            draw_modal_list(
                frame,
                &t!("tui_config.title_select_ir"),
                &items,
                &mut state.ir_list_state,
            );
        }
        ConfigMode::TextInput(idx, ref buffer) => {
            let title = match SettingRow::from_index(idx).unwrap() {
                SettingRow::ReverbMix => t!("tui_config.prompt_reverb").to_string(),
                SettingRow::Gain => t!("tui_config.prompt_gain").to_string(),
                SettingRow::Polyphony => t!("tui_config.prompt_poly").to_string(),
                SettingRow::AudioBuffer => t!("tui_config.prompt_buffer").to_string(),
                SettingRow::MaxRAMGB => t!("config.group_preload").to_string(),
                _ => t!("tui_config.prompt_generic").to_string(),
            };
            draw_text_input_modal(frame, &title, buffer, 40, 3);
        }
        _ => {}
    }
}

fn draw_midi_device_list(frame: &mut Frame, state: &mut TuiConfigState) {
    let area = centered_rect(frame.area(), 60, 60);

    let items: Vec<ListItem> = state
        .config_state
        .system_midi_ports
        .iter()
        .map(|(_, name)| {
            // Find config status
            let enabled = if let Some(cfg) = state
                .config_state
                .settings
                .midi_devices
                .iter()
                .find(|d| d.name == *name)
            {
                cfg.enabled
            } else {
                false
            };

            let checkbox = if enabled { "[x]" } else { "[ ]" };
            ListItem::new(format!("{} {}", checkbox, name))
        })
        .collect();

    let block = Block::default()
        .borders(Borders::ALL)
        .title(t!("tui_config.title_midi_devs"))
        .title_bottom(t!("tui_config.footer_midi"));

    let list = List::new(items)
        .block(block)
        .highlight_style(Style::default().bg(Color::Cyan).fg(Color::Black));

    frame.render_widget(Clear, area);
    frame.render_stateful_widget(list, area, &mut state.midi_dev_list_state);
}

fn draw_modal_list(frame: &mut Frame, title: &str, items: &[String], list_state: &mut ListState) {
    let area = centered_rect(frame.area(), 60, 50);

    let items: Vec<ListItem> = items
        .iter()
        .map(|name| ListItem::new(name.clone()))
        .collect();

    let list_widget = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(Style::default().fg(Color::Black).bg(Color::Cyan))
        .highlight_symbol("» ");

    frame.render_widget(Clear, area); // Clear background
    frame.render_stateful_widget(list_widget, area, list_state);
}

fn draw_text_input_modal(
    frame: &mut Frame,
    title: &str,
    buffer: &str,
    width_percent: u16,
    height_lines: u16,
) {
    // Manually calculate the centered rect with fixed line height
    let area = {
        let r = frame.area();
        let popup_layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length((r.height.saturating_sub(height_lines)) / 2),
                Constraint::Length(height_lines),
                Constraint::Length((r.height.saturating_sub(height_lines)) / 2),
            ])
            .split(r);

        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage((100 - width_percent) / 2),
                Constraint::Percentage(width_percent),
                Constraint::Percentage((100 - width_percent) / 2),
            ])
            .split(popup_layout[1])[1]
    };

    let text = format!("{}▋", buffer); // Show buffer with a "cursor"

    let paragraph = Paragraph::new(text)
        .style(Style::default().fg(Color::Yellow))
        .block(Block::default().borders(Borders::ALL).title(title));

    frame.render_widget(Clear, area); // Clear background
    frame.render_widget(paragraph, area);
}

/// Helper to create a centered rectangle.
fn centered_rect(r: Rect, percent_x: u16, percent_y: u16) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}
