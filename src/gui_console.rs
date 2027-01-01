//! The organ-mode view of the desktop UI: the console grouped by manual.

use eframe::egui;
use rust_i18n::t;

use crate::console_state::{ConsoleAction, ConsoleView, ItemView};
use crate::midi_control::ConsoleTargetKind;

/// What the user did in the console view during one frame.
#[derive(Default)]
pub struct ConsoleResponse {
    pub actions: Vec<ConsoleAction>,
    pub reload: bool,
    /// Manual chosen for the computer keyboard.
    pub keyboard_manual: Option<usize>,
}

const MANUAL_WIDTH: f32 = 230.0;

fn toggle_button(ui: &mut egui::Ui, name: &str, active: bool, fill: egui::Color32) -> egui::Response {
    let text = if active {
        egui::RichText::new(name).strong().color(egui::Color32::BLACK)
    } else {
        egui::RichText::new(name)
    };
    let mut button = egui::Button::new(text).wrap_mode(egui::TextWrapMode::Truncate);
    if active {
        button = button.fill(fill);
    }
    ui.add_sized([ui.available_width(), 24.0], button)
}

/// Adds the MIDI-learn context menu (right click) and the binding tooltip
/// to a console button, and reports whether it was clicked.
fn with_learn_menu(
    button: egui::Response,
    item: &ItemView,
    kind: ConsoleTargetKind,
    actions: &mut Vec<ConsoleAction>,
) -> bool {
    let clicked = button.clicked();
    let button = match &item.binding {
        Some(binding) => button.on_hover_text(format!("MIDI: {}", binding)),
        None => button,
    };
    button.context_menu(|ui| {
        let mut learn = |ui: &mut egui::Ui, label: String, enable: bool| {
            if ui.button(label).clicked() {
                actions.push(ConsoleAction::Learn {
                    target: kind.clone(),
                    index: item.index,
                    enable,
                });
                ui.close();
            }
        };
        if kind == ConsoleTargetKind::Combination {
            learn(ui, t!("console.learn_trigger").to_string(), true);
        } else {
            learn(ui, t!("console.learn_on").to_string(), true);
            learn(ui, t!("console.learn_off").to_string(), false);
        }
        if item.binding.is_some() && ui.button(t!("console.learn_clear")).clicked() {
            actions.push(ConsoleAction::ClearBinding {
                target: kind.clone(),
                index: item.index,
            });
            ui.close();
        }
    });
    clicked
}

/// Name with a marker when a MIDI event is bound to the element.
fn label_of(item: &ItemView) -> String {
    if item.binding.is_some() {
        format!("{} ♪", item.name)
    } else {
        item.name.clone()
    }
}

fn group_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(text.to_uppercase()).small().weak());
}

/// Draws the console. Nothing is changed here: what the user clicked is
/// returned, and the caller applies it to the application state.
pub fn draw_console(ui: &mut egui::Ui, view: &ConsoleView, keyboard_manual: usize) -> ConsoleResponse {
    let mut response = ConsoleResponse::default();
    let dark = ui.visuals().dark_mode;
    let stop_on = if dark {
        egui::Color32::from_rgb(100, 210, 110)
    } else {
        egui::Color32::from_rgb(120, 200, 130)
    };
    let coupler_on = egui::Color32::from_rgb(240, 170, 40);
    let set_on = egui::Color32::from_rgb(230, 90, 80);

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // --- Generals, Set, Cancel ---
            let has_combinations =
                !view.generals.is_empty() || view.manuals.iter().any(|m| !m.divisionals.is_empty());
            ui.horizontal_wrapped(|ui| {
                for general in &view.generals {
                    let button = ui.button(label_of(general));
                    if with_learn_menu(
                        button,
                        general,
                        ConsoleTargetKind::Combination,
                        &mut response.actions,
                    ) {
                        response.actions.push(ConsoleAction::Combination {
                            index: general.index,
                        });
                    }
                }
                if has_combinations {
                    let label = egui::RichText::new(t!("console.set"));
                    let mut set = egui::Button::new(label);
                    if view.capture_armed {
                        set = set.fill(set_on);
                    }
                    if ui.add(set).on_hover_text(t!("console.set_hint")).clicked() {
                        response.actions.push(ConsoleAction::SetCapture {
                            on: !view.capture_armed,
                        });
                    }
                }
                if ui.button(t!("console.cancel")).clicked() {
                    response.actions.push(ConsoleAction::Cancel);
                }
                ui.separator();
                ui.label(t!("console.keyboard_manual"));
                let current = view
                    .manuals
                    .get(keyboard_manual)
                    .map(|m| m.name.clone())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt("console_keyboard_manual")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for manual in &view.manuals {
                            if ui
                                .selectable_label(manual.index == keyboard_manual, &manual.name)
                                .clicked()
                            {
                                response.keyboard_manual = Some(manual.index);
                            }
                        }
                    });
            });
            if view.capture_armed {
                ui.label(egui::RichText::new(t!("console.set_hint")).weak());
            }
            if let Some(learning) = &view.learning {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new(t!("console.learn_waiting", name = learning.name))
                            .color(set_on)
                            .strong(),
                    );
                    if ui.button(t!("console.learn_cancel")).clicked() {
                        response.actions.push(ConsoleAction::CancelLearn);
                    }
                });
            }
            ui.add_space(6.0);

            // --- One column per manual ---
            ui.horizontal_top(|ui| {
                for manual in &view.manuals {
                    ui.allocate_ui_with_layout(
                        egui::vec2(MANUAL_WIDTH, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(MANUAL_WIDTH);
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.set_width(MANUAL_WIDTH - 14.0);
                                let mut title =
                                    egui::RichText::new(&manual.name).heading().strong();
                                if !manual.held_keys.is_empty() {
                                    title = title.color(coupler_on);
                                }
                                ui.label(title);

                                let channel_text = match manual.channel {
                                    Some(c) => format!("{} {}", t!("console.channel"), c + 1),
                                    None => format!(
                                        "{}: {}",
                                        t!("console.channel"),
                                        t!("console.channel_none")
                                    ),
                                };
                                egui::ComboBox::from_id_salt(("console_channel", manual.index))
                                    .selected_text(channel_text)
                                    .width(ui.available_width())
                                    .show_ui(ui, |ui| {
                                        let mut pick = |ui: &mut egui::Ui,
                                                        channel: Option<u8>,
                                                        text: String| {
                                            if ui
                                                .selectable_label(manual.channel == channel, text)
                                                .clicked()
                                            {
                                                response.actions.push(
                                                    ConsoleAction::SetManualChannel {
                                                        index: manual.index,
                                                        channel,
                                                    },
                                                );
                                            }
                                        };
                                        pick(ui, None, t!("console.channel_none").to_string());
                                        for c in 0..16u8 {
                                            pick(ui, Some(c), (c + 1).to_string());
                                        }
                                    });

                                group_label(ui, &t!("console.stops"));
                                for stop in &manual.stops {
                                    let button =
                                        toggle_button(ui, &label_of(stop), stop.active, stop_on);
                                    if with_learn_menu(
                                        button,
                                        stop,
                                        ConsoleTargetKind::Stop,
                                        &mut response.actions,
                                    ) {
                                        response
                                            .actions
                                            .push(ConsoleAction::ToggleStop { index: stop.index });
                                    }
                                }
                                if !manual.couplers.is_empty() {
                                    group_label(ui, &t!("console.couplers"));
                                    for coupler in &manual.couplers {
                                        let button = toggle_button(
                                            ui,
                                            &label_of(coupler),
                                            coupler.active,
                                            coupler_on,
                                        );
                                        if with_learn_menu(
                                            button,
                                            coupler,
                                            ConsoleTargetKind::Coupler,
                                            &mut response.actions,
                                        ) {
                                            response.actions.push(ConsoleAction::ToggleCoupler {
                                                index: coupler.index,
                                            });
                                        }
                                    }
                                }
                                if !manual.tremulants.is_empty() {
                                    group_label(ui, &t!("console.tremulants"));
                                    for tremulant in &manual.tremulants {
                                        if toggle_button(
                                            ui,
                                            &tremulant.name,
                                            tremulant.active,
                                            coupler_on,
                                        )
                                        .clicked()
                                        {
                                            response.actions.push(ConsoleAction::ToggleTremulant {
                                                id: tremulant.id.clone(),
                                            });
                                        }
                                    }
                                }
                                if !manual.divisionals.is_empty() {
                                    group_label(ui, &t!("console.combinations"));
                                    ui.horizontal_wrapped(|ui| {
                                        for divisional in &manual.divisionals {
                                            let button = ui.button(label_of(divisional));
                                            if with_learn_menu(
                                                button,
                                                divisional,
                                                ConsoleTargetKind::Combination,
                                                &mut response.actions,
                                            ) {
                                                response.actions.push(ConsoleAction::Combination {
                                                    index: divisional.index,
                                                });
                                            }
                                        }
                                    });
                                }
                            });
                        },
                    );
                }

                // --- Swell boxes and perspectives ---
                if !view.enclosures.is_empty() || !view.perspectives.is_empty() {
                    ui.allocate_ui_with_layout(
                        egui::vec2(MANUAL_WIDTH + 60.0, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(MANUAL_WIDTH + 60.0);
                            if !view.enclosures.is_empty() {
                                egui::Frame::group(ui.style()).show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(t!("console.enclosures"))
                                            .heading()
                                            .strong(),
                                    );
                                    for enclosure in &view.enclosures {
                                        ui.label(&enclosure.name);
                                        let mut position = enclosure.position;
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut position, 0.0..=1.0)
                                                    .show_value(true),
                                            )
                                            .changed()
                                        {
                                            response.actions.push(ConsoleAction::SetEnclosure {
                                                index: enclosure.index,
                                                position,
                                            });
                                        }
                                    }
                                });
                            }
                            if !view.perspectives.is_empty() {
                                egui::Frame::group(ui.style()).show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(t!("console.perspectives"))
                                            .heading()
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new(t!("console.perspective_hint"))
                                            .small()
                                            .weak(),
                                    );
                                    for perspective in &view.perspectives {
                                        let mut enabled = perspective.enabled;
                                        let label = if perspective.loaded {
                                            perspective.name.clone()
                                        } else {
                                            format!(
                                                "{} ({})",
                                                perspective.name,
                                                t!("console.not_loaded")
                                            )
                                        };
                                        if ui.checkbox(&mut enabled, label).changed() {
                                            response.actions.push(
                                                ConsoleAction::SetPerspectiveEnabled {
                                                    index: perspective.index,
                                                    on: enabled,
                                                },
                                            );
                                        }
                                        let mut level = perspective.level;
                                        if ui
                                            .add_enabled(
                                                perspective.loaded,
                                                egui::Slider::new(&mut level, 0.0..=2.0)
                                                    .show_value(true),
                                            )
                                            .changed()
                                        {
                                            response.actions.push(
                                                ConsoleAction::SetPerspectiveLevel {
                                                    index: perspective.index,
                                                    level,
                                                },
                                            );
                                        }
                                    }
                                    if view.needs_reload {
                                        ui.label(
                                            egui::RichText::new(t!("console.reload_hint")).weak(),
                                        );
                                        if ui.button(t!("console.reload")).clicked() {
                                            response.reload = true;
                                        }
                                    }
                                });
                            }
                        },
                    );
                }
            });
        });
    response
}
