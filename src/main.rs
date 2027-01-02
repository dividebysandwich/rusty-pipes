use anyhow::Result;
use clap::{Parser, ValueEnum};
use midir::MidiInput;
use rust_i18n::t;
use simplelog::{Config, LevelFilter, WriteLogger};
use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

rust_i18n::i18n!("locales", fallback = "en");

mod api_rest;
mod app;
mod app_state;
mod i18n_web;
mod audio;
mod audio_convolver;
mod audio_engine;
mod audio_event;
mod audio_loader;
mod audio_outputs;
mod audio_pipes;
mod audio_recorder;
mod audio_swell;
#[cfg(test)]
mod audio_tests;
mod combinations;
mod concerts;
mod config;
mod console_graphics;
mod console_layout;
mod console_state;
mod control_learning;
mod crescendo;
mod crescendo_order;
mod gui;
mod gui_config;
mod gui_console;
mod gui_console_graphic;
mod gui_filepicker;
mod gui_keyboard;
mod gui_midi;
mod gui_midi_learn;
mod gui_organ_manager;
mod gui_theme;
mod input;
mod json_file;
mod loading_ui;
mod midi;
mod midi_control;
mod midi_devices;
mod midi_file;
mod midi_keyboards;
mod midi_recorder;
mod recordings;
mod organ;
mod organ_cache;
mod organ_crescendo;
mod organ_flac;
mod organ_grandorgue;
mod organ_grandorgue_panels;
mod organ_hauptwerk;
mod organ_hauptwerk_display;
mod organ_hauptwerk_switches;
mod organ_knobs;
mod organ_library;
mod organ_manuals;
mod organ_pallets;
mod organ_perspectives;
mod organ_state;
mod organ_switches;
mod stop_names;
mod stop_sound;
mod switch_network;
mod temperament;
#[cfg(test)]
mod test_support;
mod tui;
mod tui_config;
mod tui_console;
mod tui_filepicker;
mod tui_lcd;
mod tui_midi;
mod tui_midi_learn;
mod tui_organ_manager;
mod tui_progress;
mod voice;
mod wind;
mod wav;
mod wav_converter;
mod wavpack;

use app::{AppMessage, TuiMessage};
use app_state::AppState;
use config::{AppSettings, ConfigShared, ConfigState, MidiDeviceConfig, RuntimeConfig};
use input::KeyboardLayout;
use midi_devices::MidiDeviceWatcher;
use organ::Organ;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, ValueEnum, Debug)]
#[value(rename_all = "lower")]
enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Args {
    /// Path to organ definition file (e.g., friesach/friesach.organ or friesach/OrganDefinitions/Friesach.Organ_Hauptwerk_xml)
    #[arg(value_name = "ORGAN_DEFINITION")]
    organ_file: Option<PathBuf>,

    /// Optional path to a MIDI file to play
    #[arg(long = "midi-file", value_name = "MIDI_FILE")]
    midi_file: Option<PathBuf>,

    /// Pre-cache all samples on startup (uses more memory, reduces latency)
    #[arg(long)]
    precache: Option<bool>,

    /// Keep pre-cached samples compressed in memory, without loss (only used with --precache)
    #[arg(long)]
    compress_precache: Option<bool>,

    /// Convert all samples to 16-bit PCM on load (saves memory, may reduce quality)
    #[arg(long)]
    convert_to_16bit: Option<bool>,

    /// Set the application log level
    #[arg(long, value_name = "LEVEL", default_value = "info")]
    log_level: LogLevel,

    /// Optional path to a convolution reverb Impulse Response (IR) file
    #[arg(long, value_name = "IR_FILE")]
    ir_file: Option<PathBuf>,

    /// Reverb mix level (0.0 = dry, 1.0 = fully wet)
    #[arg(long, value_name = "REVERB_MIX")]
    reverb_mix: Option<f32>,

    /// Preserve original (de)tuning of recorded samples up to +/- 20 cents to preserve organ character
    #[arg(long)]
    original_tuning: Option<bool>,

    /// Temperament for organs that are not played in their original tuning
    /// (equal, werckmeister3, kirnberger3, vallotti, young, kellner, meantone6, meantone4, pythagorean)
    #[arg(long, value_name = "NAME")]
    temperament: Option<String>,

    /// List all available MIDI input devices and exit
    #[arg(long)]
    list_midi_devices: bool,

    /// Select a MIDI device by name (Enables this device with default 1:1 channel mapping)
    #[arg(long, value_name = "MIDI_DEVICE")]
    midi_device: Option<String>,

    /// Select an audio device by name
    #[arg(long, value_name = "AUDIO_DEVICE")]
    audio_device: Option<String>,

    /// Audio buffer size in frames (lower values reduce latency but may cause glitches)
    #[arg(long, value_name = "NUM_FRAMES")]
    audio_buffer_frames: Option<usize>,

    /// How many audio frames to pre-load for each pipe's samples (uses RAM, prevents buffer underruns)
    #[arg(long, value_name = "NUM_PRELOAD_FRAMES")]
    preload_frames: Option<usize>,

    /// Run in terminal UI (TUI) mode as a fallback
    #[arg(long)]
    tui: bool,

    /// HTTP Port that the REST API server will listen on
    #[arg(long, value_name = "API_PORT", default_value_t = 8080)]
    api_server_port: u16,

    /// Force a specific language/locale (e.g., "en", "de", "nl-BE")
    #[arg(long, value_name = "LANG")]
    lang: Option<String>,

    /// Skip the configuration UI and start playing immediately
    #[arg(long)]
    auto_start: bool,
}

// Handle struct that manages the lifecycle for the midi thread
#[allow(dead_code)]
struct LogicThreadHandle {
    stop_signal: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for LogicThreadHandle {
    fn drop(&mut self) {
        log::info!("Signaling MIDI Logic thread to stop...");
        self.stop_signal.store(true, Ordering::SeqCst);
        // Wait for the thread to actually exit. The thread polls the stop
        // signal every 250ms (via recv_timeout), so this blocks at most
        // that long. Without the join the thread keeps holding its
        // Arc<Mutex<AppState>> clone — and through it the Arc<Organ> —
        // for an unbounded amount of time, which causes both the old and
        // new organ samples to coexist in RAM during an organ switch.
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg_attr(feature = "hotpath", hotpath::main(percentiles = [99]))]
fn main() -> Result<()> {
    let args = Args::parse();

    // --- Load persisted settings up-front so we can consult `settings.locale` ---
    // Errors here aren't fatal — we fall back to defaults so the rest of
    // startup (logging, locale, MIDI listing, etc.) can still proceed.
    let mut settings = config::load_settings().unwrap_or_default();

    // --- Setup Locale ---
    // Priority: 1. CLI argument, 2. config file, 3. system locale,
    // 4. fallback "en-US".
    let chosen_language = match &args.lang {
        Some(lang) => Some(i18n_web::find_language(lang).map_or(lang.clone(), String::from)),
        None => settings.locale.as_deref().and_then(|saved| {
            i18n_web::find_saved_choice(saved, sys_locale::get_locale().as_deref())
        }),
    };
    i18n_web::use_language(chosen_language);

    // --- Setup logging ---
    let log_level = match args.log_level {
        LogLevel::Error => LevelFilter::Error,
        LogLevel::Warn => LevelFilter::Warn,
        LogLevel::Info => LevelFilter::Info,
        LogLevel::Debug => LevelFilter::Debug,
        LogLevel::Trace => LevelFilter::Trace,
    };

    let settings_path = confy::get_configuration_file_path("rusty-pipes", "settings")?;

    // Get the parent directory (e.g., .../Application Support/rusty-pipes/)
    let log_dir = settings_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Could not get log directory"))?;

    // Ensure this directory exists
    if !log_dir.exists() {
        fs::create_dir_all(log_dir)?;
    }

    // Create the log file inside that directory
    let log_path = log_dir.join("rusty-pipes.log");

    WriteLogger::init(log_level, Config::default(), File::create(log_path)?)?;
    log::info!("RustyPipes v{}", VERSION);

    // --- List MIDI devices and exit ---
    if args.list_midi_devices {
        println!("{}", t!("main.list_devices_header"));
        match midi::get_midi_device_names() {
            Ok(names) => {
                if names.is_empty() {
                    println!("  {}", t!("main.list_devices_none"));
                } else {
                    for (i, name) in names.iter().enumerate() {
                        println!("  {}: {}", i, name);
                    }
                }
            }
            Err(e) => {
                eprintln!("{}", t!("errors.midi_fetch_fail", err = e));
            }
        }
        return Ok(());
    }

    let midi_input_arc = Arc::new(Mutex::new(match MidiInput::new("Rusty Pipes MIDI Input") {
        Ok(mi) => Some(mi),
        Err(e) => {
            log::error!("Failed to initialize MIDI: {}", e);
            None
        }
    }));

    // --- Merge CLI Args into the settings already loaded for locale resolution ---
    let tui_mode = args.tui;

    let active_layout = KeyboardLayout::detect();
    log::info!(
        "Detected system locale, defaulting keyboard layout to: {:?}",
        active_layout
    );

    // Command-line arguments override saved config
    if let Some(f) = args.organ_file {
        settings.organ_file = Some(f);
    }
    if let Some(f) = args.ir_file {
        settings.ir_file = Some(f);
    }
    if let Some(m) = args.reverb_mix {
        settings.reverb_mix = m;
    }
    if let Some(b) = args.audio_buffer_frames {
        settings.audio_buffer_frames = b;
    }
    if let Some(p) = args.precache {
        settings.precache = p;
    }
    if let Some(c) = args.compress_precache {
        settings.compress_precache = c;
    }
    if let Some(c) = args.convert_to_16bit {
        settings.convert_to_16bit = c;
    }
    if let Some(o) = args.original_tuning {
        settings.original_tuning = o;
    }
    if let Some(name) = args.temperament {
        if temperament::offsets(&name).is_some() {
            settings.temperament = name;
        } else {
            log::warn!("Unknown temperament '{}'", name);
        }
    }
    if let Some(d) = args.audio_device {
        settings.audio_device_name = Some(d);
    }

    // Reconnected devices may have a new port number. Update the saved names, so
    // that the ones listed by --list-midi-devices are found.
    if let Some(midi_in) = midi_input_arc.lock().unwrap().as_ref() {
        let names: Vec<String> = midi_devices::list_midi_ports(midi_in)
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        config::sync_midi_devices(&mut settings.midi_devices, &names);
    }

    // --- CLI: MIDI Device Selection ---
    // If a device is specified via CLI, we ensure it exists in settings and is enabled.
    // We treat it as a passthrough (1:1 mapping), which is the default for MidiDeviceConfig.
    if let Some(device_name) = args.midi_device {
        if let Some(dev) = settings
            .midi_devices
            .iter_mut()
            .find(|d| d.name == device_name)
        {
            dev.enabled = true;
        } else {
            // New device from CLI, add it with defaults (Enabled=true, Simple/Complex defaults to 1:1)
            settings.midi_devices.push(MidiDeviceConfig {
                name: device_name,
                enabled: true,
                ..Default::default()
            });
        }
    }

    // --- Single, long-lived web context shared across the whole program ---
    // The API server itself starts once below (when the configuration UI is
    // not skipped) and lives until the program exits. It switches between
    // Idle / Config / Play modes by writing to `web_mode`. The broadcaster
    // and loading-state are likewise long-lived, so WebSocket connections
    // persist across organ reloads and the loading modal updates in real
    // time during play-mode reloads.
    let web_mode: Arc<Mutex<api_rest::Mode>> = Arc::new(Mutex::new(api_rest::Mode::Idle));
    let loading_state: Arc<Mutex<app::LoadingState>> =
        Arc::new(Mutex::new(app::LoadingState::default()));
    let (ws_broadcaster, _) = tokio::sync::broadcast::channel::<app::WsMessage>(256);
    let held_keys_tx = app_state::HeldKeysSender::default();

    // Start the unified web server up-front, regardless of auto-start, so
    // any web client connected before the first organ load can see the
    // loading modal driven by LoadingProgress events. The server lives
    // for the rest of the program; mode flips happen by writing to
    // `web_mode`. Wrapped in Option so we can drop it explicitly at exit
    // (and so an auto-start binding failure isn't fatal).
    let api_server_handle: Option<api_rest::ApiServerHandle> =
        Some(api_rest::start_api_server(
            Arc::clone(&web_mode),
            Arc::clone(&loading_state),
            ws_broadcaster.clone(),
            Arc::clone(&held_keys_tx),
            args.api_server_port,
        ));

    let config_result = if args.auto_start {
        // Create a RuntimeConfig directly from the merged settings
        Ok(Some(RuntimeConfig {
            organ_file: settings.organ_file.clone().unwrap_or_default(),
            ir_file: settings.ir_file.clone(),
            reverb_mix: settings.reverb_mix,
            audio_buffer_frames: settings.audio_buffer_frames,
            max_ram_gb: settings.max_ram_gb,
            precache: settings.precache,
            compress_precache: settings.compress_precache,
            convert_to_16bit: settings.convert_to_16bit,
            original_tuning: settings.original_tuning,
            temperament: settings.temperament.clone(),
            midi_devices: settings.midi_devices.clone(),
            gain: settings.gain,
            polyphony: settings.polyphony,
            max_new_voices_per_block: settings.max_new_voices_per_block,
            audio_device_name: settings.audio_device_name.clone(),
            sample_rate: settings.sample_rate,
            output_channels: settings.output_channels,
            midi_file: args.midi_file.clone(),
            lcd_displays: settings.lcd_displays.clone(),
        }))
    } else {
        // --- Initialize shared config state, start the unified API server ---
        let initial_state = match ConfigState::new(settings.clone(), &midi_input_arc) {
            Ok(s) => s,
            Err(e) => {
                if tui_mode {
                    let _ = tui::cleanup_terminal();
                }
                return Err(e);
            }
        };
        let config_shared = Arc::new(Mutex::new(ConfigShared::new(
            initial_state,
            Arc::clone(&midi_input_arc),
            ws_broadcaster.clone(),
        )));

        // Server already running; flip it into Config mode so the web UI
        // exposes the configuration routes.
        *web_mode.lock().unwrap() = api_rest::Mode::Config(Arc::clone(&config_shared));
        let _ = ws_broadcaster.send(app::WsMessage::Refetch);

        let result = if tui_mode {
            tui_config::run_config_ui(
                settings.clone(),
                Arc::clone(&midi_input_arc),
                Arc::clone(&config_shared),
            )
        } else {
            gui_config::run_config_ui(
                settings.clone(),
                Arc::clone(&midi_input_arc),
                Arc::clone(&config_shared),
            )
        };

        // If the local UI returned None, see whether the web triggered Start.
        let result = match result {
            Ok(Some(rc)) => Ok(Some(rc)),
            Ok(None) => Ok(config_shared.lock().unwrap().web_start_request.take()),
            Err(e) => Err(e),
        };

        // Hand the server back to Idle while we load the first organ. Any
        // connected web client will see the Refetch and switch into the
        // "loading" branch (driven by upcoming LoadingProgress events).
        *web_mode.lock().unwrap() = api_rest::Mode::Idle;
        let _ = ws_broadcaster.send(app::WsMessage::Refetch);

        result
    };

    // `config` is the final, user-approved configuration
    let mut config: RuntimeConfig = match config_result {
        Ok(Some(config)) => config,
        Ok(None) => {
            // User quit the config screen
            println!("{}", t!("main.config_cancelled"));
            return Ok(());
        }
        Err(e) => {
            // Need to make sure TUI is cleaned up if it failed
            if args.tui {
                let _ = tui::cleanup_terminal();
            }
            log::error!("Error in config UI: {}", e);
            return Err(e);
        }
    };

    if config.organ_file.as_os_str().is_empty() {
        return Err(anyhow::anyhow!("No organ file specified. Use --organ-file or run without --auto-start to select one."));
    }

    // --- Save Final Settings (excluding runtime options) ---
    let settings_to_save = AppSettings {
        organ_file: Some(config.organ_file.clone()),
        ir_file: config.ir_file.clone(),
        reverb_mix: config.reverb_mix,
        audio_buffer_frames: config.audio_buffer_frames,
        max_ram_gb: config.max_ram_gb,
        precache: config.precache,
        compress_precache: config.compress_precache,
        convert_to_16bit: config.convert_to_16bit,
        original_tuning: config.original_tuning,
        temperament: config.temperament.clone(),
        // Includes devices that aren't connected right now, so they aren't forgotten
        midi_devices: config.midi_devices.clone(),
        gain: config.gain,
        polyphony: config.polyphony,
        max_new_voices_per_block: config.max_new_voices_per_block,
        audio_device_name: config.audio_device_name.clone(),
        sample_rate: config.sample_rate,
        output_channels: config.output_channels,
        tui_mode,
        keyboard_layout: active_layout,
        lcd_displays: config.lcd_displays.clone(),
        // Includes a change in the web UI during the configuration
        locale: i18n_web::chosen_language(),
        theme: settings.theme,
        recording_format: settings.recording_format,
    };
    if let Err(e) = config::save_settings(&settings_to_save) {
        log::warn!("Failed to save settings: {}", e);
    }

    // Can be changed while an organ is loaded
    let mut recording_format = settings.recording_format;

    // --- APPLICATION MAIN LOOP ---
    loop {
        if tui_mode {
            println!(
                "\n{}\n",
                t!("main.title", version = env!("CARGO_PKG_VERSION"))
            );
        }

        let organ: Arc<Organ>;
        let shared_midi_recorder = Arc::new(Mutex::new(None));

        let reverb_files = config::get_available_ir_files();

        if !tui_mode {
            // --- GUI Pre-caching with Progress Window ---
            log::info!("Starting GUI loading process...");

            // Two paired channels: `organ` is what Organ::load writes to,
            // `ui` is what the loading window reads. A short tee thread
            // copies each event from organ→ui and broadcasts it to web
            // clients via the long-lived broadcaster, while also keeping
            // the shared loading-state snapshot up to date so newly-
            // connecting WebSocket clients can pick up the current
            // progress immediately.
            let (organ_progress_tx, organ_progress_rx) = mpsc::channel::<(f32, String)>();
            let (ui_progress_tx, ui_progress_rx) = mpsc::channel::<(f32, String)>();
            {
                let ws_tx = ws_broadcaster.clone();
                let loading_state = Arc::clone(&loading_state);
                thread::spawn(move || {
                    while let Ok((percent, message)) = organ_progress_rx.recv() {
                        let _ = ui_progress_tx.send((percent, message.clone()));
                        {
                            let mut ls = loading_state.lock().unwrap();
                            ls.active = true;
                            ls.percent = percent;
                            ls.message = message.clone();
                        }
                        let _ = ws_tx.send(app::WsMessage::LoadingProgress {
                            percent,
                            message,
                        });
                    }
                    // Loading finished — clear the snapshot and fire one
                    // explicit completion event so the modal closes.
                    {
                        let mut ls = loading_state.lock().unwrap();
                        ls.active = false;
                        ls.percent = 1.0;
                    }
                    let _ = ws_tx.send(app::WsMessage::LoadingComplete);
                });
            }

            let is_finished = Arc::new(AtomicBool::new(false));

            // We need to move the config and is_finished Arc into the loading thread
            let load_config = config.clone();
            // Which perspectives to load was chosen on the console the last
            // time this organ was used.
            let load_perspectives = console_state::ConsoleSettings::load(
                &console_state::ConsoleSettings::file_path(&organ_library::register_organ(
                    &config.organ_file,
                )),
            )
            .perspective_selection();
            let is_finished_clone = Arc::clone(&is_finished);

            // This Arc<Mutex<...>> will hold the result from the loading thread
            let organ_result_arc = Arc::new(Mutex::new(None));
            let organ_result_clone = Arc::clone(&organ_result_arc);

            // --- Spawn the Loading Thread ---
            thread::spawn(move || {
                log::info!("[LoadingThread] Started.");

                // Call Organ::load, passing the progress transmitter
                let load_result = Organ::load(
                    &load_config.organ_file,
                    load_config.convert_to_16bit,
                    load_config.precache,
                    load_config.compress_precache,
                    load_config.original_tuning,
                    load_config.sample_rate,
                    Some(organ_progress_tx),
                    (load_config.max_ram_gb * 1024.0) as usize,
                    &load_perspectives,
                );

                log::info!("[LoadingThread] Finished.");

                // Store the result
                *organ_result_clone.lock().unwrap() = Some(load_result);

                // Signal the UI thread that we are done
                is_finished_clone.store(true, Ordering::SeqCst);
            });

            // --- Run the Loading UI on the Main Thread ---
            // This will block until the loading thread sets `is_finished` to true
            // and the eframe window closes itself.
            if let Err(e) = loading_ui::run_loading_ui(ui_progress_rx, is_finished) {
                log::error!("Failed to run loading UI: {}", e);
                // We might still be able to recover, but it's safer to exit
                return Err(anyhow::anyhow!(t!("errors.loading_ui_fail", err = e)));
            }

            // --- Retrieve the loaded organ ---
            let organ_result = organ_result_arc
                .lock()
                .unwrap()
                .take()
                .ok_or_else(|| anyhow::anyhow!("Loading thread did not produce an organ"))?;

            let mut loaded = organ_result?;
            loaded.apply_temperament(&config.temperament);
            organ = Arc::new(loaded);
        } else {
            // --- TUI Loading ---
            log::info!("Starting TUI loading process...");

            // Same tee pattern as the GUI branch — see comments above.
            let (organ_progress_tx, organ_progress_rx) = mpsc::channel::<(f32, String)>();
            let (tui_progress_tx, tui_progress_rx) = mpsc::channel::<(f32, String)>();
            {
                let ws_tx = ws_broadcaster.clone();
                let loading_state = Arc::clone(&loading_state);
                thread::spawn(move || {
                    while let Ok((percent, message)) = organ_progress_rx.recv() {
                        let _ = tui_progress_tx.send((percent, message.clone()));
                        {
                            let mut ls = loading_state.lock().unwrap();
                            ls.active = true;
                            ls.percent = percent;
                            ls.message = message.clone();
                        }
                        let _ = ws_tx.send(app::WsMessage::LoadingProgress {
                            percent,
                            message,
                        });
                    }
                    {
                        let mut ls = loading_state.lock().unwrap();
                        ls.active = false;
                        ls.percent = 1.0;
                    }
                    let _ = ws_tx.send(app::WsMessage::LoadingComplete);
                });
            }

            let load_config = config.clone();
            // Which perspectives to load was chosen on the console the last
            // time this organ was used.
            let load_perspectives = console_state::ConsoleSettings::load(
                &console_state::ConsoleSettings::file_path(&organ_library::register_organ(
                    &config.organ_file,
                )),
            )
            .perspective_selection();

            // Result container for the background thread
            let organ_result_arc = Arc::new(Mutex::new(None));
            let organ_result_clone = Arc::clone(&organ_result_arc);

            // Start the loading thread
            thread::spawn(move || {
                let load_result = Organ::load(
                    &load_config.organ_file,
                    load_config.convert_to_16bit,
                    load_config.precache,
                    load_config.compress_precache,
                    load_config.original_tuning,
                    load_config.sample_rate,
                    Some(organ_progress_tx),
                    (load_config.max_ram_gb * 1024.0) as usize,
                    &load_perspectives,
                );
                *organ_result_clone.lock().unwrap() = Some(load_result);
            });

            // Initialize Terminal for Progress UI
            if tui_mode {
                use ratatui::Terminal;
                use ratatui::backend::CrosstermBackend;

                crossterm::terminal::enable_raw_mode()?;
                let mut stdout = std::io::stdout();
                crossterm::execute!(stdout, crossterm::terminal::EnterAlternateScreen)?;
                let backend = CrosstermBackend::new(stdout);
                let mut terminal = Terminal::new(backend)?;

                // Run the progress UI (blocks until thread sends enough updates or drops)
                let _ = tui_progress::run_progress_ui(&mut terminal, tui_progress_rx);

                // Cleanup Terminal immediately so we can print or transition
                crossterm::terminal::disable_raw_mode()?;
                crossterm::execute!(
                    terminal.backend_mut(),
                    crossterm::terminal::LeaveAlternateScreen
                )?;
            }

            // Retrieve the result
            let organ_result = loop {
                if let Some(res) = organ_result_arc.lock().unwrap().take() {
                    break res;
                }
                thread::sleep(Duration::from_millis(50));
            };

            let mut loaded = organ_result?;
            loaded.apply_temperament(&config.temperament);
            organ = Arc::new(loaded);
        }

        if tui_mode {
            println!("{}", t!("main.organ_loaded_fmt", name = organ.name));
            println!("{}", t!("main.found_stops_fmt", count = organ.stops.len()));
        }

        // --- Create channels for thread communication ---
        let (audio_tx, audio_rx) = mpsc::channel::<AppMessage>();
        let (tui_tx, tui_rx) = mpsc::channel::<TuiMessage>();
        let (gui_ctx_tx, gui_ctx_rx) = mpsc::channel::<egui::Context>();

        // --- Start the Audio thread ---
        if tui_mode {
            println!("{}", t!("main.starting_audio"));
        }
        let audio_handle = audio::start_audio_playback(
            audio_rx,
            Arc::clone(&organ),
            config.audio_buffer_frames,
            config.gain,
            config.polyphony,
            config.max_new_voices_per_block,
            config.audio_device_name.clone(),
            config.output_channels,
            config.sample_rate,
            tui_tx.clone(),
            shared_midi_recorder.clone(),
        )?;
        if tui_mode {
            println!("{}", t!("main.audio_running"));
        }

        // --- Create thread-safe AppState ---
        let organ_id = organ_library::register_organ(&config.organ_file);
        // Only now that it has loaded, so that a damaged file can't stop the next start
        let organ_file = Some(config.organ_file.clone());
        if let Err(e) = config::update_settings(|settings| settings.organ_file = organ_file) {
            log::warn!("Failed to save the chosen organ: {:#}", e);
        }
        let app_state = Arc::new(Mutex::new(AppState::new(
            organ.clone(),
            &organ_id,
            config.gain,
            config.polyphony,
            active_layout,
        )?));

        // The broadcaster is the long-lived one created at the top of main;
        // hand a clone to AppState so it can push state-change hints (stops,
        // presets, tremulants, audio) to connected web clients.
        app_state.lock().unwrap().ws_broadcaster = Some(ws_broadcaster.clone());

        {
            let mut state = app_state.lock().unwrap();
            state.console.output_pair_count = audio_handle.pair_count;
            state.set_held_keys_sender(Arc::clone(&held_keys_tx));
            state.reverb_mix = config.reverb_mix;
            state.recording_format = recording_format;
            state.reverb_choice = config.ir_file.clone();
            match &config.ir_file {
                Some(path) if path.exists() => state.select_reverb(Some(path.clone()), &audio_tx),
                Some(path) => log::warn!("IR file not found: {}", path.display()),
                None => {}
            }
        }

        app_state.lock().unwrap().restore_organ_state(&audio_tx)?;
        app_state.lock().unwrap().init_console_audio(&audio_tx);
        app_state.lock().unwrap().organ_file = config.organ_file.clone();

        // --- Initialize MIDI Output & LCDs ---
        {
            let mut state = app_state.lock().unwrap();

            state.lcd_displays = config.lcd_displays.clone();
            state.refresh_lcds();
        }

        let exit_action = Arc::new(Mutex::new(app::MainLoopAction::Exit));

        // --- Switch the server into play mode ---
        // Refresh reverb files (the user may have added some via the file
        // browser) and publish a fresh PlayContext to the web layer. The
        // long-lived server then exposes the play-mode routes and any
        // connected client refetches via the broadcast Refetch.
        let reverb_files_for_play = Arc::new(Mutex::new(config::get_available_ir_files()));
        *web_mode.lock().unwrap() = api_rest::Mode::Play(api_rest::PlayContext {
            app_state: app_state.clone(),
            audio_tx: audio_tx.clone(),
            tui_tx: tui_tx.clone(),
            exit_action: exit_action.clone(),
            reverb_files: reverb_files_for_play,
        });
        let _ = ws_broadcaster.send(app::WsMessage::Refetch);

        // --- Spawn the dedicated MIDI logic thread ---
        let logic_app_state = Arc::clone(&app_state);
        let logic_audio_tx = audio_tx.clone();
        // Create a stop signal
        let logic_stop_signal = Arc::new(AtomicBool::new(false));
        let logic_stop_clone = logic_stop_signal.clone();

        let gui_is_running = Arc::new(AtomicBool::new(true));
        let gui_running_clone = gui_is_running.clone();

        let console_is_moving = Arc::clone(&app_state.lock().unwrap().console_is_moving);
        let thread_handle = thread::spawn(move || {
            log::info!("MIDI logic thread started.");
            let mut egui_ctx: Option<egui::Context> = None;
            let mut close_requested = false;

            // This is a blocking loop, it waits for messages from either the MIDI callback or the file player.
            while !logic_stop_clone.load(Ordering::Relaxed) {
                if egui_ctx.is_none() {
                    if let Ok(ctx) = gui_ctx_rx.try_recv() {
                        egui_ctx = Some(ctx);
                    }
                }
                if close_requested {
                    // The window may not exist yet when the request arrives
                    if let Some(ctx) = &egui_ctx {
                        // This closes the window, causing run_gui_loop to return in the main thread
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        close_requested = false;
                    }
                }

                // Switches of the console that follow others after a delay
                let is_moving = console_is_moving.load(Ordering::Relaxed);
                if is_moving {
                    let mut app_state_locked = logic_app_state.lock().unwrap();
                    app_state_locked.advance_console(&logic_audio_tx);
                    if let Some(ctx) = &egui_ctx {
                        if gui_running_clone.load(Ordering::Relaxed) {
                            ctx.request_repaint_after(Duration::from_millis(4));
                        }
                    }
                }

                // Use recv_timeout instead of recv
                // This wakes up often enough to check the while-loop condition
                // (stop_signal) and to notice that the console has begun to move
                let wait = if is_moving { 4 } else { 20 };
                match tui_rx.recv_timeout(std::time::Duration::from_millis(wait)) {
                    Ok(msg) => {
                        if logic_stop_clone.load(Ordering::Relaxed) {
                            log::info!("MIDI logic thread stop signal received. Exiting.");
                            break;
                        }

                        if let TuiMessage::ForceClose = msg {
                            log::info!("Received ForceClose request. Closing the UI.");
                            // This alone ends the TUI
                            gui_running_clone.store(false, Ordering::SeqCst);
                            close_requested = true;
                            continue; // Skip passing this to app_state
                        }

                        let mut app_state_locked = logic_app_state.lock().unwrap();
                        if let Err(e) = app_state_locked.handle_tui_message(msg, &logic_audio_tx) {
                            let err_msg = format!("Error handling TUI message: {}", e);
                            log::error!("{}", err_msg);
                            app_state_locked.add_midi_log(err_msg);
                        }

                        if let Some(ctx) = &egui_ctx {
                            if gui_running_clone.load(Ordering::Relaxed) {
                                // A (tiny) non-zero delay makes egui paint a
                                // single frame per request instead of two, and
                                // folds bursts of messages into one repaint.
                                ctx.request_repaint_after(Duration::from_millis(4));
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        // No message arrived, just loop back and check logic_stop_clone again
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        // All senders dropped, we can exit safely
                        log::info!("All TUI senders dropped. Logic thread exiting.");
                        break;
                    }
                }
            }
            log::info!("MIDI logic thread shutting down.");
        });

        let _logic_thread_handle = LogicThreadHandle {
            stop_signal: logic_stop_signal,
            handle: Some(thread_handle),
        };

        // --- Start MIDI ---
        if let Some(path) = config.midi_file.clone() {
            if tui_mode {
                println!("{}", t!("main.starting_midi_file", path = path.display()));
            }

            let info = midi_file::read_midi_file(&path);
            let mut state = app_state.lock().unwrap();
            match info {
                Ok(info) => {
                    state.open_midi_file(path, info, &audio_tx);
                    state.play_midi_file(&tui_tx)?;
                }
                Err(e) => {
                    log::error!("Can't play {}: {:#}", path.display(), e);
                    state.error_msg = Some(format!("MIDI file: {:#}", e));
                }
            }
        }

        // Connects the enabled devices now or as soon as they are switched on
        if tui_mode {
            let mut enabled_devices = config.midi_devices.iter().filter(|d| d.enabled).peekable();
            if enabled_devices.peek().is_none() {
                println!("{}", t!("main.no_midi_devices"));
            }
            for device in enabled_devices {
                println!("{}", t!("main.connecting_midi", name = device.name));
            }
        }
        let midi_device_watcher = MidiDeviceWatcher::start(
            config.midi_devices.clone(),
            tui_tx.clone(),
            Arc::clone(&app_state),
            Arc::clone(&shared_midi_recorder),
        )
        .inspect_err(|e| log::error!("Failed to initialize MIDI: {}", e))
        .ok();

        // --- Run the TUI or GUI on the main thread ---
        let loop_action = if tui_mode {
            tui::run_tui_loop(
                audio_tx,
                Arc::clone(&app_state),
                gui_is_running.clone(),
                exit_action.clone(),
            )?
        } else {
            log::info!("Starting GUI...");
            gui::run_gui_loop(
                audio_tx,
                tui_tx,
                Arc::clone(&app_state),
                organ,
                gui_ctx_tx,
                reverb_files,
                gui_is_running.clone(),
                exit_action.clone(),
            )?
        };

        gui_is_running.store(false, Ordering::SeqCst);
        drop(midi_device_watcher);
        // May have been changed while this organ was loaded
        {
            let state = app_state.lock().unwrap();
            config.gain = state.gain;
            config.polyphony = state.polyphony;
            config.reverb_mix = state.reverb_mix;
            recording_format = state.recording_format;
            config.ir_file = state.reverb_choice.clone();
        }

        match loop_action {
            app::MainLoopAction::ReloadOrgan { file } => {
                log::info!("Reloading organ: {:?}", file);
                config.organ_file = file;
                // Move the server back to Idle while we tear down the play
                // context and load the next organ. The server itself stays
                // bound to the port; web clients keep their WebSocket open
                // and will see LoadingProgress events from the tee thread
                // in the next iteration.
                *web_mode.lock().unwrap() = api_rest::Mode::Idle;
                let _ = ws_broadcaster.send(app::WsMessage::Refetch);
                // Threads (audio, logic) and channels will be dropped here and recreated in next iteration
                drop(_logic_thread_handle);
                drop(audio_handle);
            }
            app::MainLoopAction::Exit => {
                *web_mode.lock().unwrap() = api_rest::Mode::Idle;
                break;
            }
            app::MainLoopAction::Continue => {
                // Just restart same organ
                *web_mode.lock().unwrap() = api_rest::Mode::Idle;
                let _ = ws_broadcaster.send(app::WsMessage::Refetch);
                drop(_logic_thread_handle);
                drop(audio_handle);
            }
        }
    }
    // Drop the server explicitly at shutdown.
    drop(api_server_handle);

    // --- Shutdown ---
    if tui_mode {
        println!("{}", t!("main.shutting_down"));
    }
    config::finish_saving_settings();
    audio_recorder::finish_writing();
    log::info!("Shutting down...");
    Ok(())
}
