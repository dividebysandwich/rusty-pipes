use anyhow::Result;
use eframe::{App, Frame, egui};
use egui::{Stroke, UiBuilder};
use rust_i18n::t;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc::Sender},
};

use crate::{
    app::MainLoopAction,
    app::{AppMessage, TuiMessage},
    app_state::AppState,
    combinations::{CombinationButton, FUNCTION_KEY_COUNT, function_key_button},
    control_learning::find_function_key,
    config::{MidiEventSpec, get_available_ir_files, get_reverb_directory},
    gui_console_graphic::GraphicalConsole,
    gui_midi_learn::{LearnTarget, MidiLearnState, draw_midi_learn_modal},
    gui_organ_manager::OrganManagerUi,
    input::MusicCommand,
    organ::Organ,
    recordings::RecordingFormat,
};

/// Frame-rate and timing counters, reported to the log at debug level.
/// Costs two `Instant::now()` calls per measured section.
struct FrameStats {
    enabled: bool,
    window_start: Instant,
    frames: u32,
    total: Duration,
    sections: [(&'static str, Duration); 4],
}

impl FrameStats {
    fn new() -> Self {
        Self {
            enabled: log::log_enabled!(log::Level::Debug),
            window_start: Instant::now(),
            frames: 0,
            total: Duration::ZERO,
            sections: [
                ("input", Duration::ZERO),
                ("side", Duration::ZERO),
                ("bottom", Duration::ZERO),
                ("stops", Duration::ZERO),
            ],
        }
    }

    fn start(&self) -> Option<Instant> {
        self.enabled.then(Instant::now)
    }

    fn section(&mut self, index: usize, started: Option<Instant>) {
        if let Some(t) = started {
            self.sections[index].1 += t.elapsed();
        }
    }

    fn end_frame(&mut self, started: Option<Instant>) {
        let Some(t) = started else { return };
        self.total += t.elapsed();
        self.frames += 1;
        let window = self.window_start.elapsed();
        if window >= Duration::from_secs(5) {
            let n = self.frames.max(1) as f64;
            let per_frame = |d: Duration| d.as_secs_f64() * 1e6 / n;
            let detail: Vec<String> = self
                .sections
                .iter()
                .map(|(name, d)| format!("{} {:.0}us", name, per_frame(*d)))
                .collect();
            log::debug!(
                "[GUI] {:.1} fps, ui {:.0}us/frame ({})",
                self.frames as f64 / window.as_secs_f64(),
                per_frame(self.total),
                detail.join(", ")
            );
            self.window_start = Instant::now();
            self.frames = 0;
            self.total = Duration::ZERO;
            for s in &mut self.sections {
                s.1 = Duration::ZERO;
            }
        }
    }
}

#[allow(dead_code)]
pub struct EguiApp {
    stats: FrameStats,
    app_state: Arc<Mutex<AppState>>,
    audio_tx: Sender<AppMessage>,
    tui_tx: Sender<TuiMessage>,

    // --- GUI-specific state ---
    selected_stop_index: Option<usize>,
    selection_changed_by_key: bool,

    show_preset_save_modal: bool,
    preset_save_slot: usize,
    preset_save_name: String,
    reverb_files: Vec<(String, PathBuf)>,
    reverb_files_read: Instant,
    midi_learn_state: MidiLearnState,
    /// The organ's own console, drawn from its definition.
    console_graphic: GraphicalConsole,

    // Organ Manager
    organ_manager: OrganManagerUi,
    exit_action: Arc<Mutex<MainLoopAction>>,
    gui_is_running: Arc<AtomicBool>,
}

/// Chooses the eframe rendering backend. `RUSTY_PIPES_RENDERER=glow|wgpu`
/// overrides the default, which is useful on machines where one of the two
/// performs noticeably worse.
pub fn renderer_from_env() -> eframe::Renderer {
    match std::env::var("RUSTY_PIPES_RENDERER").as_deref() {
        Ok("glow") => eframe::Renderer::Glow,
        Ok("wgpu") => eframe::Renderer::Wgpu,
        _ => eframe::Renderer::default(),
    }
}

/// Plays notes and shifts octaves from the computer keyboard of the window
/// `ctx` is currently drawing.
fn handle_music_keys(
    ctx: &egui::Context,
    app_state: &Arc<Mutex<AppState>>,
    audio_tx: &Sender<AppMessage>,
    only_releases: bool,
) {
    // Only copy what is needed out of the input state; cloning the
    // whole `InputState` every frame is surprisingly expensive.
    let key_events: Vec<egui::Event> = ctx.input(|i| {
        i.events
            .iter()
            .filter(|e| matches!(e, egui::Event::Key { .. }))
            .cloned()
            .collect()
    });
    for event in &key_events {
        let egui::Event::Key {
            key,
            pressed,
            repeat,
            ..
        } = event
        else {
            continue;
        };
        if *repeat || (*pressed && only_releases) {
            continue; // Ignore key repeats for music
        }
        let mut state = app_state.lock().unwrap();
        match state.keyboard_layout.map_egui(*key) {
            MusicCommand::OctaveUp if *pressed => state.octave_offset += 1,
            MusicCommand::OctaveDown if *pressed => state.octave_offset -= 1,
            MusicCommand::PlayNote(semitone) => {
                let note = state.get_keyboard_midi_note(semitone);
                let velocity = if *pressed { 100 } else { 0 };
                state.handle_keyboard_note(note, velocity, audio_tx);
            }
            _ => {} // Ignore None or non-music keys
        }
    }
}

/// The keys that went down in this frame.
fn list_pressed_keys(ctx: &egui::Context) -> Vec<(egui::Key, egui::Modifiers)> {
    let pressed = |event: &egui::Event| match event {
        egui::Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } => Some((*key, *modifiers)),
        _ => None,
    };
    ctx.input(|i| i.events.iter().filter_map(pressed).collect())
}

/// Gives the keys to the control that is being learned. Returns false if there is none.
fn learn_pressed_keys(ctx: &egui::Context, app_state: &Mutex<AppState>) -> bool {
    let mut state = app_state.lock().unwrap();
    state.expire_control_learning();
    let status = state.learning_status();
    // What is typed into a field isn't meant for it: the web page may have started it
    let Some(status) = status.filter(|_| !ctx.text_edit_focused()) else {
        return false;
    };
    for (key, modifiers) in list_pressed_keys(ctx) {
        if key == egui::Key::Escape {
            state.cancel_control_learning();
        } else if !status.has_conflict
            && modifiers.is_none()
            && state.is_learning_control()
            && let Err(e) = state.learn_control_key(key.name())
        {
            log::warn!("Could not learn the key {}: {}", key.name(), e);
        }
    }
    true
}

/// Shown while a control waits for a MIDI event or a key, also if the web page asked for it.
fn draw_control_learning(ctx: &egui::Context, app_state: &Mutex<AppState>) {
    let Some(status) = app_state.lock().unwrap().learning_status() else {
        return;
    };
    // It can end without anything happening in the window
    ctx.request_repaint_after(Duration::from_millis(250));
    egui::Window::new(status.name.as_str())
        .id(egui::Id::unique("control_learning"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_max_width(360.0);
            if let Some(notice) = &status.notice {
                ui.label(notice);
            }
            if !status.has_conflict {
                ui.label(t!("web.learn_control_waiting"));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(t!("gui.btn_cancel")).clicked() {
                    app_state.lock().unwrap().cancel_control_learning();
                }
                if status.has_conflict && ui.button(t!("web.learn_use_here")).clicked() {
                    let mut state = app_state.lock().unwrap();
                    if let Err(e) = state.confirm_control_learning() {
                        log::warn!("Could not learn the MIDI event or key: {}", e);
                    }
                }
            });
        });
}

/// How organ mode is shown on the desktop.
#[derive(Clone, Copy, PartialEq)]
enum ConsolePresentation {
    /// Lists of stops and couplers per manual.
    Controls,
    /// The graphical console in place of the lists.
    Graphical,
    /// The lists here and the graphical console in a window of its own.
    TwoWindows,
}

/// Runs the main GUI loop.
pub fn run_gui_loop(
    audio_tx: Sender<AppMessage>,
    tui_tx: Sender<TuiMessage>,
    app_state: Arc<Mutex<AppState>>,
    organ: Arc<Organ>,
    gui_ctx_tx: Sender<egui::Context>,
    reverb_files: Vec<(String, PathBuf)>,
    gui_is_running: Arc<AtomicBool>,
    exit_action: Arc<Mutex<MainLoopAction>>,
) -> Result<MainLoopAction> {
    let selected_stop_index = if !organ.stops.is_empty() {
        Some(0)
    } else {
        None
    };

    let egui_app = EguiApp {
        stats: FrameStats::new(),
        app_state,
        audio_tx,
        tui_tx,
        selected_stop_index,
        selection_changed_by_key: false,
        show_preset_save_modal: false,
        preset_save_slot: 0,
        preset_save_name: String::new(),
        reverb_files,
        reverb_files_read: Instant::now(),
        midi_learn_state: MidiLearnState::default(),
        console_graphic: GraphicalConsole::default(),
        organ_manager: OrganManagerUi::new(),
        exit_action: exit_action.clone(),
        gui_is_running,
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 600.0]),
        renderer: renderer_from_env(),
        ..Default::default()
    };

    let window_title = t!("gui.app_title_fmt", name = organ.name);

    eframe::run_native(
        &window_title,
        native_options,
        Box::new(move |cc| {
            // Extract the Context and send it back to main logic thread
            let _ = gui_ctx_tx.send(cc.egui_ctx.clone());
            crate::gui_theme::apply(&cc.egui_ctx);

            Ok::<Box<dyn App>, Box<dyn std::error::Error + Send + Sync>>(Box::new(egui_app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Eframe error: {}", e))?;

    let action = exit_action.lock().unwrap().clone();
    Ok(action)
}

impl App for EguiApp {
    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut Frame) {
        let ctx = &root_ui.ctx().clone();
        let frame_started = self.stats.start();
        let (organ, stop_channels, midi_log, presets, active_notes) = {
            let app_state = self.app_state.lock().unwrap();
            (
                app_state.organ.clone(),
                app_state.stop_channels.clone(),
                app_state.midi_log.clone(),
                app_state.list_function_keys(),
                app_state.active_midi_notes.clone(),
            )
        };

        let mut active_notes_display: HashMap<u8, Vec<u8>> = HashMap::new();

        // The key is now a tuple: (_key_channel, note)
        // We ignore the key_channel here because we can get it from played_note.channel,
        // or just use the one from the tuple.
        for ((_key_channel, note), played_note) in &active_notes {
            active_notes_display
                .entry(*note)
                .or_default()
                .push(played_note.channel);
        }

        // Sort channels to ensure consistent color stacking (e.g. Channel 1 always above Channel 3)
        for channels in active_notes_display.values_mut() {
            channels.sort();
        }

        if !self.show_preset_save_modal && learn_pressed_keys(ctx, &self.app_state) {
            // Nothing else may use them, but keys that were held are let go
            handle_music_keys(ctx, &self.app_state, &self.audio_tx, true);
        } else if !self.show_preset_save_modal {
            let key_pressed = |key: egui::Key| ctx.input(|i| i.key_pressed(key));

            // --- Keyboard Music Input---
            handle_music_keys(ctx, &self.app_state, &self.audio_tx, false);

            // --- Learned keys, and the function keys for the first combinations ---
            let is_typing = ctx.memory(|m| m.focused().is_some());
            for (key, modifiers) in list_pressed_keys(ctx) {
                let slot = find_function_key(key);
                if let Some(slot) = slot.filter(|_| modifiers.shift) {
                    self.preset_save_slot = slot;
                    self.preset_save_name = presets[slot].as_ref().map_or_else(
                        || t!("gui.default_preset_name_fmt", num = slot + 1).to_string(),
                        |name| name.clone(),
                    );
                    self.show_preset_save_modal = true;
                } else if modifiers.is_none() && (slot.is_some() || !is_typing) {
                    let mut app_state = self.app_state.lock().unwrap();
                    app_state.press_key_or_log(key, &self.audio_tx);
                }
            }
            // Gain: + / -
            if key_pressed(egui::Key::Plus) || key_pressed(egui::Key::Equals) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_gain(0.05, &self.audio_tx);
            }
            if key_pressed(egui::Key::Minus) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_gain(-0.05, &self.audio_tx);
            }

            // Polyphony: [ / ]
            if key_pressed(egui::Key::OpenBracket) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_polyphony(-16, &self.audio_tx);
            }
            if key_pressed(egui::Key::CloseBracket) {
                self.app_state
                    .lock()
                    .unwrap()
                    .modify_polyphony(16, &self.audio_tx);
            }
            // Panic key: P
            if key_pressed(egui::Key::P) {
                self.audio_tx
                    .send(AppMessage::AllNotesOff)
                    .unwrap_or_else(|e| {
                        log::error!("ERROR sending AllNotesOff: {}", e);
                    });
            }

            // Arrow key navigation
            if !organ.stops.is_empty() {
                let num_stops = organ.stops.len();
                // Default to 0 if nothing is selected, to allow keys to "start" selection
                let mut current_idx = self.selected_stop_index.unwrap_or(0);
                let mut changed = false;

                let num_cols = 3;
                let items_per_column = (num_stops + num_cols - 1) / num_cols;

                if key_pressed(egui::Key::ArrowDown) {
                    current_idx = (current_idx + 1) % num_stops;
                    changed = true;
                } else if key_pressed(egui::Key::ArrowUp) {
                    current_idx = (current_idx + num_stops - 1) % num_stops;
                    changed = true;
                } else if key_pressed(egui::Key::ArrowLeft) {
                    current_idx = current_idx.saturating_sub(items_per_column);
                    changed = true;
                } else if key_pressed(egui::Key::ArrowRight) {
                    // Move to the next column (clamps to last item)
                    let new_idx = current_idx + items_per_column;
                    current_idx = new_idx.min(num_stops - 1);
                    changed = true;
                }

                if changed {
                    self.selected_stop_index = Some(current_idx);
                    self.selection_changed_by_key = true; // Flag for scroll view
                }
            }

            // Number key toggling (for selected stop; direct mode only)
            let organ_mode_now = self.app_state.lock().unwrap().organ_mode;
            if let (false, Some(stop_idx)) = (organ_mode_now, self.selected_stop_index) {
                let mut channel_to_toggle: Option<u8> = None;

                if key_pressed(egui::Key::Num1) {
                    channel_to_toggle = Some(0);
                }
                if key_pressed(egui::Key::Num2) {
                    channel_to_toggle = Some(1);
                }
                if key_pressed(egui::Key::Num3) {
                    channel_to_toggle = Some(2);
                }
                if key_pressed(egui::Key::Num4) {
                    channel_to_toggle = Some(3);
                }
                if key_pressed(egui::Key::Num5) {
                    channel_to_toggle = Some(4);
                }
                if key_pressed(egui::Key::Num6) {
                    channel_to_toggle = Some(5);
                }
                if key_pressed(egui::Key::Num7) {
                    channel_to_toggle = Some(6);
                }
                if key_pressed(egui::Key::Num8) {
                    channel_to_toggle = Some(7);
                }
                if key_pressed(egui::Key::Num9) {
                    channel_to_toggle = Some(8);
                }
                if key_pressed(egui::Key::Num0) {
                    channel_to_toggle = Some(9);
                }
                if let Some(channel) = channel_to_toggle {
                    // Replicate the toggle logic from the button click
                    let mut app_state = self.app_state.lock().unwrap();
                    if let Err(e) = app_state.toggle_stop_channel(stop_idx, channel, &self.audio_tx)
                    {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }
            }
        }

        self.stats.section(0, frame_started);

        // Draw the UI (no more mode switching)
        self.draw_main_app_ui(
            root_ui,
            &midi_log,
            &active_notes_display,
            organ.clone(),
            stop_channels.clone(),
            &presets,
        );

        // Draw modals if needed
        self.draw_preset_save_modal(ctx);
        draw_midi_learn_modal(ctx, self.app_state.clone(), &mut self.midi_learn_state);
        draw_control_learning(ctx, &self.app_state);

        self.organ_manager
            .show(ctx, &self.exit_action, self.app_state.clone());

        // Organ Switching via Trigger
        if !self.organ_manager.visible && !self.midi_learn_state.is_open {
            // Check for any recent MIDI event (SysEx or Note) that matches a known organ trigger
            let event_opt = {
                let mut state = self.app_state.lock().unwrap();
                let evt = state.last_midi_event_received.take();
                // Also check for legacy SysEx field just in case
                let legacy_sysex = state.last_sysex.take();
                (evt, legacy_sysex)
            };

            let current_id = &self.app_state.lock().unwrap().organ_id;

            if let (Some((event, _time)), _) = event_opt {
                if self.organ_manager.is_learning() {
                    // We are learning inside the organ manager UI
                } else {
                    // Not learning, check if this triggers an organ load
                    if let Some(path) = self.organ_manager.find_organ_by_trigger(&event, current_id)
                    {
                        *self.exit_action.lock().unwrap() =
                            MainLoopAction::ReloadOrgan { file: path };
                        self.gui_is_running.store(false, Ordering::SeqCst);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            } else if let (_, Some(sysex)) = event_opt {
                // Fallback for SysEx if it came through the old path (unlikely with new code, but safe)
                let event = MidiEventSpec::SysEx(sysex);
                if let Some(path) = self.organ_manager.find_organ_by_trigger(&event, current_id) {
                    *self.exit_action.lock().unwrap() = MainLoopAction::ReloadOrgan { file: path };
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.stats.end_frame(frame_started);
    }

    // Handle quit request
    fn on_exit(&mut self, _glow_ctx: Option<&eframe::glow::Context>) {
        self.gui_is_running.store(false, Ordering::SeqCst);
        if let Err(e) = self.audio_tx.send(AppMessage::Quit) {
            eprintln!("Failed to send Quit message on close: {}", e);
        }
    }
}

// --- UI Drawing Implementations ---

impl EguiApp {
    /// The presentation of organ mode that applies right now.
    fn console_presentation(&self, organ: &Organ) -> ConsolePresentation {
        let state = self.app_state.lock().unwrap();
        let available = state.organ_mode && organ.has_console() && organ.console_graphics.is_some();
        match (available && state.console_graphical, state.console_window) {
            (false, _) => ConsolePresentation::Controls,
            (true, false) => ConsolePresentation::Graphical,
            (true, true) => ConsolePresentation::TwoWindows,
        }
    }

    fn set_console_presentation(&self, presentation: ConsolePresentation) {
        self.app_state.lock().unwrap().set_console_presentation(
            presentation != ConsolePresentation::Controls,
            presentation == ConsolePresentation::TwoWindows,
        );
    }

    /// Draws the graphical console into `ui` and applies what the user did
    /// on it. Used by the main window and by the console window.
    fn draw_graphical_console(
        console: &mut GraphicalConsole,
        ui: &mut egui::Ui,
        organ: &Organ,
        app_state: &Arc<Mutex<AppState>>,
        audio_tx: &Sender<AppMessage>,
    ) {
        let Some(graphics) = &organ.console_graphics else {
            return;
        };
        let panel_state = app_state.lock().unwrap().panel_state();
        let response = console.show(ui, graphics, &panel_state);
        if response.actions.is_empty() && response.keys.is_empty() {
            return;
        }
        let mut state = app_state.lock().unwrap();
        for action in response.actions {
            state.console_action(action, audio_tx);
        }
        for (manual, note, down) in response.keys {
            state.play_manual_key(manual, note, if down { 100 } else { 0 }, audio_tx);
        }
    }

    /// Shows the graphical console in a window of its own, next to the
    /// main window.
    fn draw_console_window(&mut self, ctx: &egui::Context, organ: &Organ) {
        let Some(graphics) = &organ.console_graphics else {
            return;
        };
        // Start at the size of the default panel, but not larger than a
        // common screen.
        let size = graphics
            .panels
            .get(graphics.default_panel)
            .map(|p| egui::vec2(p.width as f32, p.height as f32))
            .unwrap_or(egui::vec2(1024.0, 640.0));
        let fit = (1280.0 / size.x).min(760.0 / size.y).min(1.0);
        let builder = egui::ViewportBuilder::default()
            .with_title(t!("console.window_title", name = organ.name))
            .with_inner_size([size.x * fit, size.y * fit + 40.0])
            .with_min_inner_size([320.0, 240.0]);

        let console = &mut self.console_graphic;
        let app_state = &self.app_state;
        let audio_tx = &self.audio_tx;
        let closed = ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("console_window"),
            builder,
            |ui, _class| {
                let ctx = ui.ctx().clone();
                // The computer keyboard plays in this window as well.
                let is_learning = learn_pressed_keys(&ctx, app_state);
                handle_music_keys(&ctx, app_state, audio_tx, is_learning);
                if !is_learning {
                    for (key, modifiers) in list_pressed_keys(&ctx) {
                        if modifiers.is_none() {
                            app_state.lock().unwrap().press_key_or_log(key, audio_tx);
                        }
                    }
                }
                draw_control_learning(&ctx, app_state);
                let frame = egui::Frame {
                    fill: ctx.global_style().visuals.panel_fill,
                    inner_margin: egui::Margin::same(6),
                    ..Default::default()
                };
                egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                    Self::draw_graphical_console(console, ui, organ, app_state, audio_tx);
                });
                ctx.input(|i| i.viewport().close_requested())
            },
        );
        if closed {
            // Closing the console window goes back to the plain controls.
            self.set_console_presentation(ConsolePresentation::Controls);
        }
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_main_app_ui(
        &mut self,
        root_ui: &mut egui::Ui,
        midi_log: &VecDeque<std::string::String>,
        active_notes: &HashMap<u8, Vec<u8>>,
        organ: Arc<Organ>,
        stop_channels: HashMap<usize, BTreeSet<u8>>,
        presets: &[Option<String>; FUNCTION_KEY_COUNT],
    ) {
        let ctx = &root_ui.ctx().clone();
        let presentation = self.console_presentation(&organ);
        self.draw_footer(root_ui);
        self.draw_error(root_ui);
        // The console in place of the controls gets the whole window.
        if presentation != ConsolePresentation::Graphical {
            let t = self.stats.start();
            self.draw_preset_panel(root_ui, presets, organ.clone());
            self.stats.section(1, t);
            let t = self.stats.start();
            self.draw_log_and_midi_indicator_panel(root_ui, midi_log, active_notes);
            self.stats.section(2, t);
        }
        let t = self.stats.start();

        // Determine background based on theme
        let panel_fill = ctx.global_style().visuals.panel_fill;

        let panel_frame = egui::Frame {
            fill: panel_fill,
            inner_margin: egui::Margin::same(10),
            ..Default::default()
        };

        egui::CentralPanel::default()
            .frame(panel_frame)
            .show(root_ui, |ui| {
                // One short lock for everything the console view needs.
                let (organ_mode, console_view, keyboard_manual) = {
                    let state = self.app_state.lock().unwrap();
                    let has_console = organ.has_console();
                    let lists = has_console
                        && state.organ_mode
                        && presentation != ConsolePresentation::Graphical;
                    (
                        state.organ_mode,
                        lists.then(|| state.console_view()),
                        state.keyboard_manual,
                    )
                };

                ui.horizontal_wrapped(|ui| {
                    ui.heading(egui::RichText::new(organ.name.clone()).heading().strong());
                    ui.add_space(16.0);
                    // Mode switch: direct (stops mapped to MIDI channels) or
                    // organ (played through the organ's own console).
                    let mut wanted = organ_mode;
                    use crate::gui_theme::{Tone, pill};
                    ui.add_enabled_ui(organ.has_console(), |ui| {
                        if pill(ui, &t!("console.mode_organ"), organ_mode, Tone::Sounding)
                            .on_hover_text(t!("console.mode_hint"))
                            .on_disabled_hover_text(t!("console.unavailable"))
                            .clicked()
                        {
                            wanted = true;
                        }
                    });
                    if pill(ui, &t!("console.mode_direct"), !organ_mode, Tone::Sounding).clicked() {
                        wanted = false;
                    }
                    if wanted != organ_mode {
                        self.app_state
                            .lock()
                            .unwrap()
                            .set_organ_mode(wanted, &self.audio_tx);
                    }

                    // How organ mode is shown, if the organ draws its console.
                    if organ_mode && organ.has_console() && organ.console_graphics.is_some() {
                        ui.add_space(16.0);
                        ui.label(t!("console.view_label"));
                        let choices = [
                            (ConsolePresentation::Controls, t!("console.view_controls"), None),
                            (
                                ConsolePresentation::Graphical,
                                t!("console.view_console"),
                                Some(t!("console.view_console_hint")),
                            ),
                            (
                                ConsolePresentation::TwoWindows,
                                t!("console.view_both"),
                                Some(t!("console.view_both_hint")),
                            ),
                        ];
                        for (choice, label, hint) in choices {
                            let mut button =
                                pill(ui, &label, presentation == choice, Tone::Linking);
                            if let Some(hint) = hint {
                                button = button.on_hover_text(hint);
                            }
                            if button.clicked() && presentation != choice {
                                self.set_console_presentation(choice);
                            }
                        }
                    }
                });
                ui.separator();

                if presentation == ConsolePresentation::Graphical {
                    Self::draw_graphical_console(
                        &mut self.console_graphic,
                        ui,
                        &organ,
                        &self.app_state,
                        &self.audio_tx,
                    );
                    return;
                }

                if let Some(view) = console_view {
                    let response = crate::gui_console::draw_console(ui, &view, keyboard_manual);
                    if !response.actions.is_empty() || response.keyboard_manual.is_some() {
                        let mut state = self.app_state.lock().unwrap();
                        for action in response.actions {
                            state.console_action(action, &self.audio_tx);
                        }
                        if let Some(manual) = response.keyboard_manual {
                            state.keyboard_manual = manual;
                        }
                    }
                    if response.reload {
                        let file = self.app_state.lock().unwrap().organ_file.clone();
                        *self.exit_action.lock().unwrap() = MainLoopAction::ReloadOrgan { file };
                        self.gui_is_running.store(false, Ordering::SeqCst);
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    return;
                }

                self.draw_stop_controls(ui, organ.clone());

                ui.separator();

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_viewport(ui, |ui, viewport| {
                        self.draw_stop_list_columns(ui, &organ, &stop_channels, viewport);
                    });
            });
        self.stats.section(3, t);

        if presentation == ConsolePresentation::TwoWindows {
            self.draw_console_window(ctx, &organ);
        }
    }

    /// Lets the user choose which manual plays each channel of the MIDI file.
    fn draw_file_channels(&self, ui: &mut egui::Ui) {
        let mut state = self.app_state.lock().unwrap();
        let organ = Arc::clone(&state.organ);
        let mut change = None;
        for (channel, manual) in state.list_file_channels() {
            let label = if channel.name.is_empty() {
                let (num, count) = (channel.channel + 1, channel.note_count);
                t!("web.file_channel_fmt", num = num, count = count).to_string()
            } else {
                channel.name
            };
            ui.add(egui::Label::new(label).truncate())
                .on_hover_text(t!("web.file_hint"));
            let manuals = organ.manuals.iter().enumerate();
            let choices = manuals.map(|(index, m)| (Some(index), m.name.clone()));
            let off = (None, t!("web.file_off").to_string());
            let choices: Vec<_> = choices.chain([off]).collect();
            let chosen = choices.iter().find(|(choice, _)| *choice == manual);
            egui::ComboBox::from_id_salt(("midi_file_channel", channel.channel))
                .width(ui.available_width())
                .selected_text(chosen.map_or("", |(_, name)| name))
                .show_ui(ui, |ui| {
                    for (choice, name) in &choices {
                        if ui.selectable_label(*choice == manual, name).clicked() {
                            change = Some((channel.channel, *choice));
                        }
                    }
                });
        }
        if let Some((channel, manual)) = change {
            if let Err(e) = state.set_file_manual(channel, manual, &self.audio_tx) {
                state.add_midi_log(format!("ERROR: {}", e));
            }
        }
    }

    /// The last error, until it is closed.
    fn draw_error(&mut self, root_ui: &mut egui::Ui) {
        let error = self.app_state.lock().unwrap().error_msg.clone();
        if let Some(error) = error {
            egui::Panel::bottom("error").show(root_ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("✖").clicked() {
                        self.app_state.lock().unwrap().error_msg = None;
                    }
                    ui.colored_label(crate::gui_theme::current(ui).danger, error);
                });
            });
        }
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_footer(&mut self, root_ui: &mut egui::Ui) {
        egui::Panel::bottom("footer").show(root_ui, |ui| {
            ui.horizontal(|ui| {
                crate::gui_theme::draw_theme_button(ui);

                ui.separator();
                ui.separator();
                ui.label(t!("gui.footer_tip"));

                ui.separator();
                if ui.button(t!("organ_manager.button")).clicked() {
                    self.organ_manager.open();
                }

                // Right-aligned controls
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(5.0);
                    ui.separator();
                    ui.add_space(5.0);

                    let (is_rec_midi, is_rec_audio, format) = {
                        let state = self.app_state.lock().unwrap();
                        (
                            state.is_recording_midi,
                            state.is_recording_audio,
                            state.recording_format,
                        )
                    };

                    // The kind of file for audio recordings
                    ui.add_enabled_ui(!is_rec_audio, |ui| {
                        ui.menu_button("⏷", |ui| {
                            for choice in RecordingFormat::ALL {
                                let name = choice.name();
                                if ui.selectable_label(choice == format, name).clicked() {
                                    let mut state = self.app_state.lock().unwrap();
                                    // Only refused while a recording runs
                                    let _ = state.set_recording_format(choice);
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text(t!("web.rec_format"));
                    });

                    // Use theme's default widget background instead of fixed gray(60)
                    let default_btn_color = ui.visuals().widgets.inactive.bg_fill;

                    // Audio Record Button
                    let audio_btn_text = if is_rec_audio {
                        t!("gui.rec_wav_stop", format = format.name())
                    } else {
                        t!("gui.rec_wav_start", format = format.name())
                    };
                    let audio_btn = egui::Button::new(audio_btn_text).fill(if is_rec_audio {
                        crate::gui_theme::current(ui).danger
                    } else {
                        default_btn_color
                    });

                    if ui.add(audio_btn).clicked() {
                        let mut state = self.app_state.lock().unwrap();
                        state.set_audio_recording(!is_rec_audio, &self.audio_tx);
                    }

                    ui.add_space(5.0);

                    // MIDI Record Button
                    let midi_btn_text = if is_rec_midi {
                        t!("gui.rec_midi_stop")
                    } else {
                        t!("gui.rec_midi_start")
                    };
                    let midi_btn = egui::Button::new(midi_btn_text).fill(if is_rec_midi {
                        crate::gui_theme::current(ui).danger
                    } else {
                        default_btn_color
                    });

                    if ui.add(midi_btn).clicked() {
                        let mut state = self.app_state.lock().unwrap();
                        state.set_midi_recording(!is_rec_midi, &self.audio_tx);
                    }

                    if is_rec_midi || is_rec_audio {
                        ui.add_space(5.0);
                        let text = egui::RichText::new(t!("gui.recording_active"))
                            .color(crate::gui_theme::current(ui).danger)
                            .strong();
                        let text = egui::WidgetText::from(text).into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Body,
                        );
                        // In a narrow window it would cover the buttons on the left
                        if text.size().x <= ui.available_width() {
                            ui.label(text);
                        }
                    }
                });
            });
        });
    }

    /// "Set", the number that was called last, and the buttons to step through all numbers.
    fn draw_combination_buttons(&self, ui: &mut egui::Ui) {
        let mut state = self.app_state.lock().unwrap();
        let view = state.combinations_view();
        let mut pressed = None;
        ui.horizontal(|ui| {
            if ui
                .selectable_label(view.is_setting, t!("console.set"))
                .clicked()
            {
                pressed = Some(CombinationButton::Set);
            }
            if ui
                .button("⏴")
                .on_hover_text(t!("combinations.previous"))
                .clicked()
            {
                pressed = Some(CombinationButton::Previous);
            }
            let current = view
                .numbered
                .iter()
                .find(|c| Some(c.number) == view.current);
            let number = match view.current {
                _ if !view.typed.is_empty() => format!("{:_<3}", view.typed),
                Some(number) => format!("{:03}", number),
                None => "---".to_string(),
            };
            let number = egui::RichText::new(number).monospace().strong();
            let color = match view.is_changed {
                true => ui.visuals().weak_text_color(),
                false => ui.visuals().strong_text_color(),
            };
            let label = ui.label(number.color(color));
            if let Some(name) = current.map(|c| &c.name).filter(|name| !name.is_empty()) {
                label.on_hover_text(name);
            }
            if ui
                .button("⏵")
                .on_hover_text(t!("combinations.next"))
                .clicked()
            {
                pressed = Some(CombinationButton::Next);
            }
        });
        if let Some(button) = pressed {
            state.press_button_or_log(button, &self.audio_tx);
        }
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_preset_panel(
        &mut self,
        root_ui: &mut egui::Ui,
        presets: &[Option<String>; FUNCTION_KEY_COUNT],
        organ: Arc<Organ>,
    ) {
        egui::Panel::right("preset_panel")
            .default_size(250.0)
            .show(root_ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("sidebar_main_scroll") // Unique ID helps egui track scroll position
                    .show(ui, |ui| {
                        ui.heading(t!("combinations.title"));
                        ui.add_space(5.0);

                        let spacing = ui.spacing().item_spacing.x;
                        let btn_size = egui::vec2(
                            (ui.available_width() - spacing) / 2.0, 
                            20.0
                        );

                        self.draw_combination_buttons(ui);
                        ui.add_space(5.0);
                        // "Set" may have been pressed on another device
                        let is_setting = self.app_state.lock().unwrap().console.capture_armed;
                        if is_setting {
                            let hint = t!("combinations.set_hint");
                            ui.colored_label(egui::Color32::ORANGE, hint);
                        } else {
                            ui.label(t!("gui.recall_label"));
                        }

                        egui::Grid::new("preset_recall_grid")
                            .num_columns(2)
                            .spacing([spacing, 5.0])
                            .show(ui, |ui| {
                                for i in 0..12 {
                                    let (text, is_loaded) = presets[i].as_ref().map_or_else(
                                        || (format!("F{}", i + 1), false),
                                        |name| (format!("F{}: {}", i + 1, name), true),
                                    );

                                    let btn = ui.add_sized(btn_size, egui::Button::new(text));
                                    
                                    // Left Click: Recall
                                    if btn.clicked() {
                                        if is_loaded || is_setting {
                                            let mut app_state = self.app_state.lock().unwrap();
                                            let button = function_key_button(i);
                                            app_state.press_button_or_log(button, &self.audio_tx);
                                        }
                                    }
                                    
                                    // Right Click: Learn
                                    if btn.secondary_clicked() {
                                        self.midi_learn_state.is_open = true;
                                        self.midi_learn_state.target = LearnTarget::Preset(i);
                                        self.midi_learn_state.target_name = format!("Preset F{}", i + 1);
                                        self.midi_learn_state.learning_slot = None;
                                    }
                                    
                                    if (i + 1) % 2 == 0 {
                                        ui.end_row();
                                    }
                                }
                            });
                
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(10.0);

                        ui.label(t!("gui.save_label"));
                        egui::Grid::new("preset_save_grid")
                            .num_columns(2)
                            .spacing([spacing, 5.0])
                            .show(ui, |ui| {
                                for i in 0..12 {
                                    let text = format!("F{}", i + 1);
                                    if ui.add_sized(btn_size, egui::Button::new(text)).clicked() {
                                        self.preset_save_slot = i;
                                        self.preset_save_name = presets[i].as_ref().map_or_else(
                                            || t!("gui.default_preset_name_fmt", num = i + 1).to_string(),
                                            |name| name.clone(),
                                        );
                                        self.show_preset_save_modal = true;
                                    }
                                    if (i + 1) % 2 == 0 {
                                        ui.end_row();
                                    }
                                }
                            });

                        ui.separator();
                        ui.heading(t!("gui.tremulants_heading"));
                        ui.add_space(5.0);

                        let mut trem_ids: Vec<_> = organ.tremulants.keys().collect();
                        trem_ids.sort();

                        if trem_ids.is_empty() {
                            ui.label(egui::RichText::new(t!("gui.no_tremulants")).weak());
                        } else {
                            egui::Grid::new("tremulant_grid")
                                .num_columns(2)
                                .spacing([spacing, 5.0])
                                .show(ui, |ui| {
                                    for (i, trem_id) in trem_ids.iter().enumerate() {
                                        let trem = &organ.tremulants[*trem_id];
                                        let is_active = self
                                            .app_state
                                            .lock()
                                            .unwrap()
                                            .is_tremulant_shown(trem_id);

                                        let button_text = if is_active {
                                            // Blue: a tremulant modifies the sound.
                                            egui::RichText::new(&trem.name)
                                                .strong()
                                                .color(crate::gui_theme::current(ui).blue)
                                        } else {
                                            egui::RichText::new(&trem.name)
                                        };

                                        let btn = ui.add_sized(btn_size, egui::Button::new(button_text));
                                        
                                        // Left Click: Toggle
                                        if btn.clicked() {
                                            let mut state = self.app_state.lock().unwrap();
                                            state.set_tremulant_active(
                                                trem_id.to_string(),
                                                !is_active,
                                                &self.audio_tx,
                                            );
                                        }
                                        
                                        // Right Click: Learn
                                        if btn.secondary_clicked() {
                                            self.midi_learn_state.is_open = true;
                                            self.midi_learn_state.target = LearnTarget::Tremulant(trem_id.to_string());
                                            self.midi_learn_state.target_name = trem.name.clone();
                                            self.midi_learn_state.learning_slot = None;
                                        }
                                        
                                        if (i + 1) % 2 == 0 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        }
                    
                        ui.separator();
                        ui.heading(t!("gui.audio_settings_heading"));
                        ui.add_space(5.0);

                        // Get current values
                        let (mut gain, polyphony, reverb_file, mut reverb_mix) = {
                            let state = self.app_state.lock().unwrap();
                        (state.gain, state.polyphony, state.reverb_file.clone(), state.reverb_mix)
                        };

                        ui.label(t!("gui.reverb_label"));
                        if self.reverb_files.is_empty() && self.reverb_files_read.elapsed() > Duration::from_secs(2) {
                            self.reverb_files = get_available_ir_files();
                            self.reverb_files_read = Instant::now();
                        }
                        let has_reverbs = !self.reverb_files.is_empty() || reverb_file.is_some();
                        if !has_reverbs {
                            ui.label(egui::RichText::new(t!("gui.reverb_empty")).small().weak());
                            if let Ok(dir) = get_reverb_directory() {
                                ui.label(egui::RichText::new(dir.display().to_string()).small());
                            }
                        }
                        let chosen = self.reverb_files.iter().find(|(_, path)| Some(path) == reverb_file.as_ref());
                        let chosen_path = reverb_file.as_ref().and_then(|path| path.file_stem());
                        let current_name: String = chosen
                            .map(|(n, _)| n.clone())
                            .or_else(|| Some(chosen_path?.to_string_lossy().into_owned()))
                            .unwrap_or_else(|| t!("gui.no_reverb").to_string());

                        if has_reverbs {
                            egui::ComboBox::from_id_salt("runtime_reverb_combo")
                                .width(ui.available_width())
                                .selected_text(current_name)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(reverb_file.is_none(), t!("gui.no_reverb")).clicked() {
                                        self.app_state.lock().unwrap().choose_reverb(None, &self.audio_tx);
                                    }

                                    for (name, path) in &self.reverb_files {
                                        if ui.selectable_label(reverb_file.as_ref() == Some(path), name).clicked() {
                                            self.app_state.lock().unwrap().choose_reverb(Some(path.clone()), &self.audio_tx);
                                        }
                                    }
                                });
                        }

                        ui.add_space(10.0);

                        // Update the style locally for this frame.
                        // Subtract ~50px to leave room for the value text (e.g. "1.00").
                        ui.spacing_mut().slider_width = ui.available_width() - 80.0;

                        if has_reverbs {
                            ui.label(t!("gui.reverb_mix_label"));
                        }
                        if has_reverbs && ui.add(egui::Slider::new(&mut reverb_mix, 0.0..=1.0).show_value(true)).changed() {
                            let mut state = self.app_state.lock().unwrap();
                            state.reverb_mix = reverb_mix;
                            let _ = self.audio_tx.send(AppMessage::SetReverbWetDry(reverb_mix));
                            state.persist_settings();
                        }

                        ui.add_space(10.0);

                        ui.label(t!("gui.master_gain_label"));
                        if ui.add(egui::Slider::new(&mut gain, 0.0..=2.0).show_value(true)).changed() {
                            let mut state = self.app_state.lock().unwrap();
                            state.gain = gain;
                            let _ = self.audio_tx.send(AppMessage::SetGain(gain));
                            state.persist_settings();
                        }

                        ui.label(egui::RichText::new(t!("gui.gain_keys_hint")).small().weak());

                        ui.add_space(10.0);

                        // --- Polyphony Control ---
                        ui.horizontal(|ui| {
                            // Label on the left, with toolip
                            ui.label(t!("gui.polyphony_label"))
                                .on_hover_text(t!("gui.polyphony_keys_hint"));

                            // Push everything else to the right
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let poly_btn_size = egui::vec2(25.0, 20.0);
                                if ui.add_sized(poly_btn_size, egui::Button::new("+")).clicked() {
                                    self.app_state.lock().unwrap().modify_polyphony(16, &self.audio_tx);
                                }
                                ui.label(egui::RichText::new(format!("{}", polyphony)).strong());
                                if ui.add_sized(poly_btn_size, egui::Button::new("-")).clicked() {
                                    self.app_state.lock().unwrap().modify_polyphony(-16, &self.audio_tx);
                                }
                            });
                        });

                        ui.separator();
                
                        // --- MIDI File Player Section ---
                        ui.heading(t!("gui.midi_player_label"));
                        ui.add_space(5.0);

                        let (is_playing, has_file, filename_display, curr_sec, total_sec) = {
                            let state = self.app_state.lock().unwrap();
                            let raw_name = state.midi_file_path.as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| t!("gui.midi_player_nofile").to_string());
                            
                            let letters: Vec<char> = raw_name.chars().collect();
                            let display = if letters.len() > 38 {
                                let (start, end) = (&letters[..12], &letters[letters.len() - 14..]);
                                format!("{}...{}", String::from_iter(start), String::from_iter(end))
                            } else {
                                raw_name
                            };
                            
                            (state.is_midi_file_playing(), state.midi_file_path.is_some(), display, state.midi_current_time_secs, state.midi_total_time_secs)
                        };

                        // Button row
                        ui.horizontal(|ui| {
                            let spacing = ui.spacing().item_spacing.x;
                            let num_buttons = 4.0;
                            // Calculate precise width for even buttons
                            let btn_width = (ui.available_width() - ((num_buttons - 1.0) * spacing)) / num_buttons; 
                            let ctrl_btn_size = egui::vec2(btn_width, 25.0); 

                            // Open file browser
                            if ui.add_sized(ctrl_btn_size, egui::Button::new("📂")).on_hover_text(t!("config.picker_midi")).clicked() {
                                if let Some(path) = rfd::FileDialog::new().add_filter("MIDI", &["mid", "midi"]).pick_file() {
                                    let info = crate::midi_file::read_midi_file(&path);
                                    let mut state = self.app_state.lock().unwrap();
                                    match info {
                                        Ok(info) => {
                                            state.open_midi_file(path, info, &self.audio_tx)
                                        }
                                        Err(e) => state.add_midi_log(format!("ERROR: {:#}", e)),
                                    }
                                }
                            }

                            // Rewind button
                            if ui.add_enabled_ui(is_playing, |ui| {
                                ui.add_sized(ctrl_btn_size, egui::Button::new("⏪"))
                            }).inner.on_hover_text(t!("gui.midi_player_rewind")).clicked() {
                                let _ = self.app_state.lock().unwrap().skip_midi_file(-15, &self.audio_tx);
                            }

                            // Play / Stop button
                            if is_playing {
                                if ui.add_sized(ctrl_btn_size, egui::Button::new("⏹").fill(crate::gui_theme::current(ui).danger)).on_hover_text(t!("gui.midi_player_stop")).clicked() {
                                    self.app_state.lock().unwrap().stop_midi_file(&self.audio_tx);
                                }
                            } else {
                                // We use add_enabled so the button looks disabled if no file is selected
                                ui.add_enabled_ui(has_file, |ui| {
                                    if ui.add_sized(ctrl_btn_size, egui::Button::new("▶")).on_hover_text(t!("gui.midi_player_play")).clicked() {
                                        let mut state = self.app_state.lock().unwrap();
                                        if let Err(e) = state.play_midi_file(&self.tui_tx) {
                                            state
                                                .add_midi_log(format!("Error playing MIDI: {}", e));
                                        }
                                    }
                                });
                            }

                            // Seek foward button
                            if ui.add_enabled_ui(is_playing, |ui| {
                                ui.add_sized(ctrl_btn_size, egui::Button::new("⏩"))
                            }).inner.on_hover_text(t!("gui.midi_player_fastforward")).clicked() {
                                let _ = self.app_state.lock().unwrap().skip_midi_file(15, &self.audio_tx);
                            }
                        });

                        ui.add_space(5.0);
                        
                        // Progress bar
                        let progress = curr_sec as f32 / total_sec.max(1) as f32;
                        let progress_bar = egui::ProgressBar::new(progress)
                            .animate(false) // Animate if playing
                            .corner_radius(0.0)
                            .desired_height(15.0); // Slightly taller target

                        let response = ui.add(progress_bar);
                        
                        // Add interaction to the progress bar rect
                        let interact = ui.interact(response.rect, response.id, egui::Sense::click());
                        
                        // Change cursor to pointer to indicate clickability
                        if interact.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }

                        if interact.clicked() {
                            // Calculate click percentage
                            if let Some(hover_pos) = interact.hover_pos() {
                                let rect = response.rect;
                                // Clamp ensure we don't go out of bounds if clicked on the very edge
                                let ratio = ((hover_pos.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
                                
                                let target = (ratio * total_sec as f32) as u32;
                                let _ = self
                                    .app_state
                                    .lock()
                                    .unwrap()
                                    .seek_midi_file(target, &self.audio_tx);
                            }
                        }

                        // Time & Filename Display
                        let format_time = |s: u32| format!("{:02}:{:02}", s / 60, s % 60);
                        ui.add_space(2.0);
                        ui.vertical_centered(|ui| {
                            // Time
                            ui.label(egui::RichText::new(format!("{} / {}", format_time(curr_sec), format_time(total_sec)))
                            .small().strong());
                            // Filename
                            ui.label(egui::RichText::new(filename_display).weak().italics());
                        });
                        self.draw_file_channels(ui);

                        ui.separator();


                        // --- Underrun Indicator ---
                        let is_underrun = {
                            let state = self.app_state.lock().unwrap();
                            if let Some(last) = state.last_underrun {
                            // Light up if underrun happened in the last 200ms
                                last.elapsed() < Duration::from_millis(200)
                            } else {
                                false
                            }
                        };

                        let (active_voice_count, polyphony, cpu_load) = {
                            let state = self.app_state.lock().unwrap();
                            (state.active_voice_count, state.polyphony, state.cpu_load)
                        };

                        let status_btn_size = egui::vec2(ui.available_width(), 30.0);

                        if is_underrun {
                            ui.add_sized(status_btn_size, egui::Button::new(
                            egui::RichText::new(t!("gui.underrun_alert")).color(egui::Color32::WHITE).strong(),
                            ).fill(crate::gui_theme::current(ui).danger));
                        } else {
                            // Use the theme's faint background or noninteractive fill
                            let bg = ui.visuals().widgets.noninteractive.bg_fill;
                            ui.add_sized(status_btn_size, egui::Button::new(
                                egui::RichText::new(t!("gui.voices_fmt", voices = active_voice_count, poly = polyphony)).strong(),
                            ).fill(bg).frame(true)); 
                        }

                        ui.add_space(5.0);
                        ui.separator();

                        // --- CPU Load Bar ---
                        ui.label(t!("gui.cpu_load_fmt", load = format!("{:.1}", cpu_load * 100.0)));

                        let palette = crate::gui_theme::current(ui);
                        let load_color = if cpu_load < 0.5 {
                            palette.blue
                        } else if cpu_load < 0.9 {
                            palette.accent
                        } else {
                            palette.danger
                        };

                        ui.add(egui::ProgressBar::new(cpu_load).fill(load_color).animate(false));
                    }
                );
            });
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_stop_controls(&mut self, ui: &mut egui::Ui, organ: Arc<Organ>) {
        ui.horizontal(|ui| {
            ui.label(t!("gui.selected_stop_label"));
            if let Some(idx) = self.selected_stop_index {
                let stop = &organ.stops[idx];
                ui.label(egui::RichText::new(&stop.name).strong());

                if ui.button(t!("gui.btn_all_channels")).clicked() {
                    let mut app_state = self.app_state.lock().unwrap();
                    if let Err(e) = app_state.select_all_channels_for_stop(idx, &self.audio_tx) {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }
                if ui.button(t!("gui.btn_no_channels")).clicked() {
                    let mut app_state = self.app_state.lock().unwrap();
                    if let Err(e) = app_state.select_none_channels_for_stop(idx, &self.audio_tx) {
                        app_state.add_midi_log(format!("ERROR: {}", e));
                    }
                }
            } else {
                ui.label(egui::RichText::new(t!("gui.no_selection")).italics());
            }

            ui.separator();

            if ui
                .button(t!("gui.btn_panic"))
                .on_hover_text(t!("gui.panic_tooltip"))
                .clicked()
            {
                let mut app_state = self.app_state.lock().unwrap();
                if let Err(e) = self.audio_tx.send(AppMessage::AllNotesOff) {
                    app_state.add_midi_log(format!("ERROR: {}", e));
                }
            }
        });
    }

    /// Draws the stop grid: three columns of stops, each with a strip of
    /// 16 channel toggles.
    ///
    /// The grid is painted directly instead of being built from widgets, and
    /// only the rows inside `viewport` (the visible part of the scroll area,
    /// in content coordinates) are touched. A stop cell costs two interaction
    /// rects and a handful of shapes, independent of how many stops the organ
    /// has.
    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_stop_list_columns(
        &mut self,
        ui: &mut egui::Ui,
        organ: &Organ,
        stop_channels: &HashMap<usize, BTreeSet<u8>>,
        viewport: egui::Rect,
    ) {
        const NUM_COLS: usize = 3;
        const CHANNELS: usize = 16;
        const NAME_HEIGHT: f32 = 26.0;
        const NAME_GAP: f32 = 2.0;
        const BTN_HEIGHT: f32 = 20.0;
        const BTN_MIN_WIDTH: f32 = 20.0;
        const ROW_GAP: f32 = 4.0;
        const PAD: f32 = 6.0;
        const CELL_GAP: f32 = 8.0;
        const CHANNEL_LABELS: [&str; CHANNELS] = [
            "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
        ];

        let stops = &organ.stops;
        let stops_count = stops.len();
        if stops_count == 0 {
            ui.label(t!("gui.no_stops_loaded"));
            return;
        }

        // Copper marks a stop that sounds on at least one channel.
        let palette = crate::gui_theme::current(ui);
        let active_text_color = palette.accent_text;
        let name_font = egui::FontId::new(
            18.0,
            egui::TextStyle::Heading.resolve(ui.style()).family.clone(),
        );
        let channel_font = egui::TextStyle::Button.resolve(ui.style());

        // --- Geometry (identical for every cell) ---
        let spacing = ui.spacing().item_spacing.x;
        let full_width = ui.available_width();
        let col_width = ((full_width - spacing * (NUM_COLS as f32 - 1.0)) / NUM_COLS as f32).max(1.0);
        let inner_width = col_width - 2.0 * PAD;
        // 16 buttons in one row if they fit comfortably, otherwise two rows of 8.
        let is_wide = inner_width > CHANNELS as f32 * BTN_MIN_WIDTH + 18.0 * spacing + 10.0;
        let per_row = if is_wide { CHANNELS } else { CHANNELS / 2 };
        let btn_rows = CHANNELS / per_row;
        let btn_width = ((inner_width - (per_row as f32 - 1.0) * spacing) / per_row as f32).max(1.0);
        let strip_height =
            btn_rows as f32 * BTN_HEIGHT + (btn_rows as f32 - 1.0) * ROW_GAP + 2.0 * PAD;
        let cell_height = NAME_HEIGHT + NAME_GAP + strip_height + CELL_GAP;

        let items_per_column = stops_count.div_ceil(NUM_COLS);
        let total_height = items_per_column as f32 * cell_height;
        let (grid_rect, _) = ui.allocate_exact_size(
            egui::vec2(full_width, total_height),
            egui::Sense::hover(),
        );
        let origin = grid_rect.min;
        let cell_min = |index: usize| {
            let col = index / items_per_column;
            let row = index % items_per_column;
            origin
                + egui::vec2(
                    col as f32 * (col_width + spacing),
                    row as f32 * cell_height,
                )
        };

        // Keyboard navigation may have moved the selection off screen.
        if self.selection_changed_by_key {
            if let Some(selected) = self.selected_stop_index.filter(|&i| i < stops_count) {
                let rect = egui::Rect::from_min_size(
                    cell_min(selected),
                    egui::vec2(col_width, cell_height),
                );
                ui.scroll_to_rect(rect, Some(egui::Align::Center));
            }
        }

        let first_row = (viewport.min.y / cell_height).floor().max(0.0) as usize;
        let last_row = ((viewport.max.y / cell_height).ceil().max(0.0) as usize).min(items_per_column);
        let painter = ui.painter().clone();
        let grid_id = ui.scope_id().with("stop_grid");
        let no_channels = BTreeSet::new();

        for col in 0..NUM_COLS {
            for row in first_row..last_row {
                let i = col * items_per_column + row;
                if i >= stops_count {
                    break;
                }
                let stop = &stops[i];
                let active_channels = stop_channels.get(&i).unwrap_or(&no_channels);
                let is_selected = self.selected_stop_index == Some(i);
                let is_active = !active_channels.is_empty();
                let min = cell_min(i);

                // --- Stop name (click selects the stop and opens MIDI learn) ---
                let name_color = if is_selected {
                    palette.on_accent
                } else if is_active {
                    active_text_color
                } else {
                    palette.text_strong
                };
                let galley = painter.layout_no_wrap(stop.name.clone(), name_font.clone(), name_color);
                let name_rect = egui::Rect::from_min_size(
                    min,
                    egui::vec2((galley.size().x + 2.0 * PAD).min(col_width), NAME_HEIGHT),
                );
                let name_response =
                    ui.interact(name_rect, grid_id.with(("name", i)), egui::Sense::click());
                if is_selected {
                    painter.rect_filled(name_rect, crate::gui_theme::TAB_SHAPE, palette.accent);
                } else if name_response.hovered() {
                    painter.rect_filled(name_rect, crate::gui_theme::TAB_SHAPE, palette.surface_hover);
                }
                painter.galley(
                    egui::pos2(
                        name_rect.min.x + PAD,
                        name_rect.center().y - galley.size().y / 2.0,
                    ),
                    galley,
                    name_color,
                );
                if name_response.clicked() {
                    self.selected_stop_index = Some(i);
                    self.midi_learn_state.is_open = true;
                    self.midi_learn_state.target = LearnTarget::Stop(i);
                    self.midi_learn_state.target_name = stop.name.clone();
                    self.midi_learn_state.learning_slot = None;
                }

                // --- Channel strip ---
                let strip_rect = egui::Rect::from_min_size(
                    min + egui::vec2(0.0, NAME_HEIGHT + NAME_GAP),
                    egui::vec2(col_width, strip_height),
                );
                painter.rect_filled(
                    strip_rect,
                    crate::gui_theme::RADIUS_LARGE,
                    crate::gui_theme::blend(palette.background, palette.surface, 0.35),
                );
                let strip_response =
                    ui.interact(strip_rect, grid_id.with(("strip", i)), egui::Sense::click());
                let hover_pos = strip_response.hover_pos();
                let click_pos = strip_response
                    .clicked()
                    .then(|| strip_response.interact_pointer_pos())
                    .flatten();

                for chan in 0..CHANNELS {
                    let btn_rect = egui::Rect::from_min_size(
                        strip_rect.min
                            + egui::vec2(
                                PAD + (chan % per_row) as f32 * (btn_width + spacing),
                                PAD + (chan / per_row) as f32 * (BTN_HEIGHT + ROW_GAP),
                            ),
                        egui::vec2(btn_width, BTN_HEIGHT),
                    );
                    let is_on = active_channels.contains(&(chan as u8));
                    let hovered = hover_pos.is_some_and(|p| btn_rect.contains(p));
                    let (fill, text_color) = if is_on {
                        (
                            if hovered { palette.accent_hover } else { palette.accent },
                            palette.on_accent,
                        )
                    } else if hovered {
                        (palette.surface_hover, palette.text_strong)
                    } else {
                        (palette.surface, palette.text_muted)
                    };
                    // Pills: fully rounded ends.
                    painter.rect_filled(btn_rect, BTN_HEIGHT / 2.0, fill);
                    painter.text(
                        btn_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        CHANNEL_LABELS[chan],
                        channel_font.clone(),
                        text_color,
                    );

                    if click_pos.is_some_and(|p| btn_rect.contains(p)) {
                        let mut app_state = self.app_state.lock().unwrap();
                        if let Err(e) =
                            app_state.toggle_stop_channel(i, chan as u8, &self.audio_tx)
                        {
                            app_state.add_midi_log(format!("ERROR: {}", e));
                        }
                    }
                }
            }
        }

        // Reset the key-scroll flag after drawing
        self.selection_changed_by_key = false;
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_log_and_midi_indicator_panel(
        &mut self,
        root_ui: &mut egui::Ui,
        midi_log: &std::collections::VecDeque<String>,
        active_notes: &HashMap<u8, Vec<u8>>,
    ) {
        let ctx = &root_ui.ctx().clone();
        const LOG_WIDTH: f32 = 300.0;
        let visuals = ctx.global_style().visuals.clone();

        egui::Panel::bottom("bottom_panel")
            .resizable(true)
            .default_size(100.0)
            .show(root_ui, |ui| {
                let full_rect = ui.available_rect_before_wrap();
                let split_x = (full_rect.left() + LOG_WIDTH).min(full_rect.right());
                let (log_rect, indicator_rect) = full_rect.split_left_right_at_x(split_x);

                // Column 0: Log
                ui.scope_builder(
                    UiBuilder {
                        max_rect: Some(log_rect),
                        ..Default::default()
                    },
                    |ui| {
                        // Use the theme's 'extreme' background for the log area to make it look like a terminal/text box
                        egui::Frame::canvas(ui.style())
                            .fill(visuals.panel_fill)
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .stick_to_bottom(true)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        for msg in midi_log {
                                            ui.label(egui::RichText::new(msg));
                                        }
                                    });
                            });
                    },
                );

                // MIDI Activity Indicator Area
                ui.scope_builder(
                    UiBuilder {
                        max_rect: Some(indicator_rect),
                        ..Default::default()
                    },
                    |ui| {
                        ui.vertical(|ui| {
                            ui.heading(t!("gui.midi_activity_heading"));
                            self.draw_midi_indicator(ui, active_notes);
                        });
                    },
                );
            });
    }

    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    fn draw_midi_indicator(&self, ui: &mut egui::Ui, active_notes: &HashMap<u8, Vec<u8>>) {
        const PIANO_LOW_NOTE: u8 = 21; // A0
        const PIANO_HIGH_NOTE: u8 = 108; // C8
        const BLACK_KEY_MODS: [u8; 5] = [1, 3, 6, 8, 10]; // C#, D#, F#, G#, A#

        let desired_size = egui::vec2(ui.available_width(), 65.0);
        let (response, painter) = ui.allocate_painter(desired_size, egui::Sense::hover());
        let rect = response.rect;

        // Define the area strictly for keys (top 50px)
        let keys_area = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), 50.0));

        let note_range = (PIANO_HIGH_NOTE - PIANO_LOW_NOTE + 1) as f32;
        let key_width = keys_area.width() / note_range;

        for note in PIANO_LOW_NOTE..=PIANO_HIGH_NOTE {
            let note_mod = note % 12;
            let is_black_key = BLACK_KEY_MODS.contains(&note_mod);

            let x_start = egui::remap(
                note as f64,
                PIANO_LOW_NOTE as f64..=(PIANO_HIGH_NOTE + 1) as f64,
                keys_area.left() as f64..=keys_area.right() as f64,
            ) as f32;

            let key_rect =
                egui::Rect::from_x_y_ranges(x_start..=(x_start + key_width), keys_area.y_range());

            // Draw Background
            let palette = crate::gui_theme::current(ui);
            // Dark keys stay dark and light keys light in both themes.
            let dark = ui.visuals().dark_mode;
            let base_color = match (is_black_key, dark) {
                (true, true) => palette.sunken,
                (true, false) => palette.text_strong,
                (false, true) => palette.surface_hover,
                (false, false) => palette.sunken,
            };

            painter.add(egui::Shape::Rect(egui::epaint::RectShape::new(
                key_rect,
                egui::CornerRadius::ZERO,
                base_color,
                Stroke::new(1.0_f32, egui::Color32::BLACK),
                egui::StrokeKind::Middle,
            )));

            // Draw Active Slices & Channel Numbers
            if let Some(channels) = active_notes.get(&note) {
                let count = channels.len();
                if count > 0 {
                    let slice_height = key_rect.height() / count as f32;

                    for (i, &channel) in channels.iter().enumerate() {
                        let active_color = Self::get_channel_color(channel);

                        let y_start = key_rect.top() + (i as f32 * slice_height);
                        let slice_rect = egui::Rect::from_min_size(
                            egui::pos2(key_rect.left(), y_start),
                            egui::vec2(key_rect.width(), slice_height),
                        );

                        // Draw Color Slice
                        painter.add(egui::Shape::Rect(egui::epaint::RectShape::new(
                            slice_rect,
                            egui::CornerRadius::ZERO,
                            active_color,
                            Stroke::new(0.5_f32, egui::Color32::BLACK),
                            egui::StrokeKind::Middle,
                        )));

                        // Only draw channel number if the slice is tall enough to be readable (> 10px)
                        if slice_height > 10.0 {
                            // Calculate contrast color: if background is bright, use black text
                            let brightness = (active_color.r() as u32
                                + active_color.g() as u32
                                + active_color.b() as u32)
                                / 3;
                            let text_color = if brightness > 128 {
                                egui::Color32::BLACK
                            } else {
                                egui::Color32::WHITE
                            };

                            painter.text(
                                slice_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                (channel + 1).to_string(),
                                egui::FontId::proportional(10.0), // Small font to fit key width
                                text_color,
                            );
                        }
                    }
                }
            }

            // Draw Octave Labels below the keys
            if !is_black_key && note_mod == 0 {
                let octave = (note / 12) - 1;
                let note_label = format!("C{}", octave);

                // Position text below the key rect
                let pos = egui::pos2(key_rect.center().x, keys_area.bottom() + 8.0);

                painter.text(
                    pos,
                    egui::Align2::CENTER_CENTER,
                    note_label,
                    egui::FontId::proportional(10.0),
                    crate::gui_theme::current(ui).text_muted,
                );
            }
        }
    }

    /// Renders a modal window for saving a preset.
    fn draw_preset_save_modal(&mut self, ctx: &egui::Context) {
        if !self.show_preset_save_modal {
            return;
        }

        let mut is_open = self.show_preset_save_modal;
        let slot_display = self.preset_save_slot + 1;

        egui::Window::new(t!("gui.save_preset_title_fmt", num = slot_display))
            .open(&mut is_open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(t!("gui.enter_name_prompt"));

                    let text_edit =
                        egui::TextEdit::singleline(&mut self.preset_save_name).desired_width(250.0);
                    let response = ui.add(text_edit);

                    // Only request focus if the name is empty (fresh open)
                    // (Prevents focus stealing that makes buttons unclickable)
                    if self.preset_save_name.is_empty() && !response.has_focus() {
                        response.request_focus();
                    }

                    // Handle Keys
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.show_preset_save_modal = false;
                    }

                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        if ui.button(t!("gui.btn_cancel")).clicked() {
                            self.show_preset_save_modal = false;
                        }

                        // Check for 'Enter' key OR 'Save' click
                        let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let save_clicked = ui.button(t!("gui.btn_save")).clicked();

                        if save_clicked || enter_pressed {
                            if !self.preset_save_name.is_empty() {
                                self.app_state.lock().unwrap().save_combination(
                                    self.preset_save_slot as u16 + 1,
                                    Some(self.preset_save_name.clone()),
                                );
                                self.show_preset_save_modal = false;
                            }
                        }
                    });
                });
            });

        // Sync the internal state if the user clicked the window's 'X' button
        if !is_open {
            self.show_preset_save_modal = false;
        }
    }

    /// helper function inside impl EguiApp or as a standalone function
    fn get_channel_color(channel: u8) -> egui::Color32 {
        match channel {
            0 => egui::Color32::from_rgb(255, 0, 0),     // Red
            1 => egui::Color32::from_rgb(255, 165, 0),   // Orange
            2 => egui::Color32::from_rgb(255, 255, 0),   // Yellow
            3 => egui::Color32::from_rgb(0, 255, 0),     // Lime Green
            4 => egui::Color32::from_rgb(0, 255, 255),   // Cyan
            5 => egui::Color32::from_rgb(0, 0, 255),     // Blue
            6 => egui::Color32::from_rgb(128, 0, 128),   // Purple
            7 => egui::Color32::from_rgb(255, 0, 255),   // Magenta
            8 => egui::Color32::from_rgb(255, 192, 203), // Pink
            9 => egui::Color32::from_rgb(139, 69, 19),   // Brown
            10..=15 => egui::Color32::from_gray(180),    // Light Gray for higher channels
            _ => egui::Color32::WHITE,                   // Fallback
        }
    }
}
