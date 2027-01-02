use crate::combinations::function_key_button;
use crate::app_state::AppState;
use eframe::egui;
use rust_i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, PartialEq, Debug)]
pub enum LearnTarget {
    Tremulant(String),
    Preset(usize),
}

impl Default for LearnTarget {
    fn default() -> Self {
        LearnTarget::Preset(0)
    }
}

pub struct MidiLearnState {
    pub is_open: bool,
    pub target: LearnTarget,
    pub target_name: String,

    // If Some, we are waiting for a MIDI event, which switches the target on or off
    pub learning_slot: Option<bool>,
    pub last_interaction: Instant,
}

impl Default for MidiLearnState {
    fn default() -> Self {
        Self {
            is_open: false,
            target: LearnTarget::default(),
            target_name: String::new(),
            learning_slot: None,
            last_interaction: Instant::now(),
        }
    }
}

pub fn draw_midi_learn_modal(
    ctx: &egui::Context,
    app_state: Arc<Mutex<AppState>>,
    learn_state: &mut MidiLearnState,
) {
    if !learn_state.is_open {
        return;
    }

    let mut is_open = learn_state.is_open;

    // We check for new MIDI events if we are in learning mode
    if let Some(is_enable) = learn_state.learning_slot {
        let mut state = app_state.lock().unwrap();
        if let Some((event, time)) = &state.last_midi_event_received {
            if *time > learn_state.last_interaction {
                // We caught a midi event!
                let event_clone = event.clone();

                match &learn_state.target {
                    LearnTarget::Tremulant(id) => {
                        state.midi_control_map.learn_tremulant(
                            id.clone(),
                            event_clone.clone(),
                            is_enable,
                        );
                    }
                    LearnTarget::Preset(slot) => {
                        // Presets only activate
                        if is_enable {
                            state
                                .midi_control_map
                                .learn_button(function_key_button(*slot), event_clone.clone());
                        }
                    }
                }
                // Save immediately
                state.controls_changed();

                // Reset learning state
                learn_state.learning_slot = None;

                let action_text = if is_enable {
                    t!("midi_learn.action_enable")
                } else {
                    t!("midi_learn.action_disable")
                };
                state.add_midi_log(
                    t!(
                        "midi_learn.log_mapped_fmt",
                        event = event_clone,
                        action = action_text
                    )
                    .to_string(),
                );
            }
        }
    }

    use crate::gui_theme as theme;
    let window_title = t!(
        "midi_learn.window_title_fmt",
        name = learn_state.target_name
    );

    // Listening states pulse only because something repaints them.
    if learn_state.learning_slot.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    egui::Window::new(window_title)
        .open(&mut is_open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .default_height(420.0)
        .show(ctx, |ui| {
            let palette = theme::current(ui);
            ui.label(egui::RichText::new(t!("midi_learn.description_2")).color(palette.text_muted));
            ui.add_space(8.0);

            // Clone to avoid borrow conflict
            let target = learn_state.target.clone();

            match target {
                LearnTarget::Tremulant(id) => {
                    let control = {
                        let state = app_state.lock().unwrap();
                        state
                            .midi_control_map
                            .tremulants
                            .get(&id)
                            .cloned()
                            .unwrap_or_default()
                    };
                    draw_tremulant_row(ui, learn_state, &id, &control, app_state.clone());
                }
                LearnTarget::Preset(slot) => {
                    let trigger = {
                        let state = app_state.lock().unwrap();
                        let button = function_key_button(slot);
                        state.midi_control_map.find_button_event(&button).cloned()
                    };
                    draw_preset_row(ui, learn_state, slot, trigger, app_state.clone());
                }
            }
        });

    learn_state.is_open = is_open;
}

/// Draws the "on" and "off" slots of one row and starts learning when one
/// is clicked. Returns true when the row's clear button was clicked.
fn slot_row(
    ui: &mut egui::Ui,
    learn_state: &mut MidiLearnState,
    enable: Option<String>,
    disable: Option<Option<String>>,
) -> bool {
    use crate::gui_theme as theme;
    let learn = t!("midi_learn.btn_learn").to_string();
    let listening = t!("midi_learn.status_listening").to_string();
    let mut cleared = false;
    ui.horizontal(|ui| {
        if theme::learn_slot(
            ui,
            enable.as_deref(),
            learn_state.learning_slot == Some(true),
            &learn,
            &listening,
            theme::Tone::Sounding,
        )
        .clicked()
        {
            learn_state.last_interaction = Instant::now();
            learn_state.learning_slot = Some(true);
        }
        let mut has_binding = enable.is_some();
        if let Some(disable) = disable {
            has_binding |= disable.is_some();
            if theme::learn_slot(
                ui,
                disable.as_deref(),
                learn_state.learning_slot == Some(false),
                &learn,
                &listening,
                theme::Tone::Linking,
            )
            .clicked()
            {
                learn_state.last_interaction = Instant::now();
                learn_state.learning_slot = Some(false);
            }
        }
        if has_binding {
            cleared = theme::icon_button(ui, "✖", &t!("midi_learn.btn_clear")).clicked();
        }
    });
    cleared
}

fn slot_headers(ui: &mut egui::Ui, with_disable: bool) {
    let palette = crate::gui_theme::current(ui);
    let header = |ui: &mut egui::Ui, width: f32, text: String| {
        ui.add_sized(
            [width, 14.0],
            egui::Label::new(
                egui::RichText::new(text.to_uppercase())
                    .small()
                    .color(palette.text_muted),
            )
            .truncate(),
        );
    };
    ui.horizontal(|ui| {
        header(ui, 170.0, t!("midi_learn.col_enable_event").to_string());
        if with_disable {
            header(ui, 170.0, t!("midi_learn.col_disable_event").to_string());
        }
    });
}

fn draw_tremulant_row(
    ui: &mut egui::Ui,
    learn_state: &mut MidiLearnState,
    trem_id: &str,
    control: &crate::midi_control::SwitchEvents,
    app_state: Arc<Mutex<AppState>>,
) {
    slot_headers(ui, true);
    let cleared = slot_row(
        ui,
        learn_state,
        control.enable_event.as_ref().map(|e| e.to_string()),
        Some(control.disable_event.as_ref().map(|e| e.to_string())),
    );
    if cleared {
        let mut state = app_state.lock().unwrap();
        state.midi_control_map.clear_tremulant(trem_id);
        state.controls_changed();
    }
}

fn draw_preset_row(
    ui: &mut egui::Ui,
    learn_state: &mut MidiLearnState,
    slot: usize,
    trigger: Option<crate::config::MidiEventSpec>,
    app_state: Arc<Mutex<AppState>>,
) {
    slot_headers(ui, false);
    let cleared = slot_row(
        ui,
        learn_state,
        trigger.map(|e| e.to_string()),
        None,
    );
    if cleared {
        let mut state = app_state.lock().unwrap();
        state.midi_control_map.clear_button(&function_key_button(slot));
        state.controls_changed();
    }
}
