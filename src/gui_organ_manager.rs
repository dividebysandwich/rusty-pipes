use crate::app::MainLoopAction;
use crate::app_state::AppState;
use crate::config::{MidiEventSpec, OrganLibrary, load_organ_library};
use crate::organ_library::update_organ_library;
use eframe::egui;
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[allow(dead_code)]
pub struct OrganManagerUi {
    pub visible: bool,
    library: OrganLibrary,
    // Temporary fields for adding a new organ
    new_organ_path: Option<PathBuf>,

    // For MIDI learning
    learning_id: Option<String>,
    last_learn_interaction: Instant,
}

impl OrganManagerUi {
    pub fn new() -> Self {
        let library = load_organ_library().unwrap_or_default();
        Self {
            visible: false,
            library,
            new_organ_path: None,
            learning_id: None,
            last_learn_interaction: Instant::now(),
        }
    }

    pub fn open(&mut self) {
        // Organs may have been added in the web UI since
        if let Ok(library) = load_organ_library() {
            self.library = library;
        }
        self.visible = true;
    }

    /// Changes the saved library and shows the result.
    fn change_library(&mut self, change: impl FnOnce(&mut OrganLibrary)) {
        let result = update_organ_library(|library| {
            change(library);
            library.clone()
        });
        match result {
            Ok(library) => self.library = library,
            Err(e) => log::error!("Failed to update the organ library: {}", e),
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        exit_action: &Arc<Mutex<MainLoopAction>>,
        app_state: Arc<Mutex<AppState>>,
    ) {
        let mut open = self.visible;

        // Check if we learned something recently
        if self.learning_id.is_some() {
            let state = app_state.lock().unwrap();
            if let Some((event, time)) = &state.last_midi_event_received {
                if *time > self.last_learn_interaction {
                    // We found a trigger!
                    // We can't mutate self inside the lock, so we clone the event and drop lock
                    let event_clone = event.clone();
                    drop(state);
                    self.handle_learning(event_clone);
                }
            }
        }

        use crate::gui_theme as theme;
        let current_id = app_state.lock().unwrap().organ_id.clone();
        if self.learning_id.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        egui::Window::new(t!("organ_manager.title"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([640.0, 440.0])
            .min_width(420.0)
            .show(ctx, |ui| {
                let palette = theme::current(ui);
                ui.label(
                    egui::RichText::new(t!("organ_manager.description")).color(palette.text_muted),
                );
                ui.add_space(8.0);

                let mut remove_id = None;
                let mut clear_id = None;
                let mut load_path = None;
                let learn_text = t!("midi_learn.btn_learn").to_string();
                let listening_text = t!("midi_learn.status_listening").to_string();

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height((ui.available_height() - 48.0).max(120.0))
                    .show(ui, |ui| {
                        for organ in &self.library.organs {
                            let is_current = organ.id == current_id;
                            theme::card(ui, "", |ui| {
                                ui.horizontal(|ui| {
                                    // Actions sit on the right; the name takes the rest.
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if theme::icon_button(ui, "🗑", &t!("web.config_btn_remove_organ")).clicked() {
                                                remove_id = Some(organ.id.clone());
                                            }
                                            if is_current {
                                                theme::chip(
                                                    ui,
                                                    &t!("web.organ_badge_current"),
                                                    Some(theme::Tone::Sounding),
                                                );
                                            } else if theme::pill(
                                                ui,
                                                &t!("organ_manager.load"),
                                                false,
                                                theme::Tone::Sounding,
                                            )
                                            .clicked()
                                            {
                                                load_path = Some(organ.path.clone());
                                            }
                                            ui.with_layout(
                                                egui::Layout::top_down(egui::Align::Min),
                                                |ui| {
                                                    let mut name = egui::RichText::new(&organ.name)
                                                        .size(16.0)
                                                        .strong();
                                                    if is_current {
                                                        name = name.color(palette.accent_text);
                                                    }
                                                    ui.add(egui::Label::new(name).truncate());
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(
                                                                organ.path.display().to_string(),
                                                            )
                                                            .small()
                                                            .color(palette.text_muted),
                                                        )
                                                        .truncate(),
                                                    );
                                                },
                                            );
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                // MIDI trigger that switches to this organ.
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("MIDI").small().color(palette.text_muted),
                                    );
                                    let trigger =
                                        organ.activation_trigger.as_ref().map(|t| t.to_string());
                                    let listening =
                                        self.learning_id.as_deref() == Some(organ.id.as_str());
                                    let blocked = self.learning_id.is_some() && !listening;
                                    ui.add_enabled_ui(!blocked, |ui| {
                                        if theme::learn_slot(
                                            ui,
                                            trigger.as_deref(),
                                            listening,
                                            &learn_text,
                                            &listening_text,
                                            theme::Tone::Linking,
                                        )
                                        .clicked()
                                        {
                                            if listening {
                                                self.learning_id = None;
                                            } else {
                                                self.learning_id = Some(organ.id.clone());
                                                self.last_learn_interaction = Instant::now();
                                            }
                                        }
                                    });
                                    if trigger.is_some()
                                        && theme::icon_button(ui, "✖", &t!("midi_learn.btn_clear"))
                                            .clicked()
                                    {
                                        clear_id = Some(organ.id.clone());
                                    }
                                });
                            });
                            ui.add_space(6.0);
                        }
                    });

                if let Some(path) = load_path {
                    *exit_action.lock().unwrap() = MainLoopAction::ReloadOrgan { file: path };
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if let Some(id) = remove_id {
                    self.change_library(|library| library.remove(&id));
                }
                if let Some(id) = clear_id {
                    self.change_library(|library| library.set_trigger(&id, None));
                }

                ui.add_space(6.0);
                if theme::pill(
                    ui,
                    &format!("+  {}", t!("organ_manager.add_organ")),
                    true,
                    theme::Tone::Sounding,
                )
                .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            "Organ Definitions",
                            &["organ", "orgue", "json", "xml", "Organ_Hauptwerk_xml"],
                        )
                        .pick_file()
                    {
                        self.change_library(|library| {
                            library.register(&path);
                        });
                    }
                }
            });

        self.visible = open;
    }

    pub fn is_learning(&self) -> bool {
        self.learning_id.is_some()
    }

    pub fn handle_learning(&mut self, event: MidiEventSpec) {
        if let Some(id) = self.learning_id.take() {
            self.change_library(|library| library.set_trigger(&id, Some(event)));
        }
    }

    pub fn find_organ_by_trigger(
        &self,
        event: &crate::config::MidiEventSpec,
        ignore_id: &str,
    ) -> Option<PathBuf> {
        self.library
            .organs
            .iter()
            .find(|o| {
                o.id != ignore_id
                    && o.activation_trigger
                        .as_ref()
                        .map_or(false, |trig| trig == event)
            })
            .map(|o| o.path.clone())
    }
}
