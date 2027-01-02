//! The console in the desktop UI: the console grouped by manual.

use eframe::egui;
use rust_i18n::t;

use crate::console_state::{ConsoleAction, ConsoleView, ItemView};
use crate::gui_theme::{Tone, pill, tab_toggle};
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

/// Menu item that learns one MIDI event or key.
pub fn learn_toggle_item(
    ui: &mut egui::Ui,
    kind: &ConsoleTargetKind,
    index: usize,
    actions: &mut Vec<ConsoleAction>,
) {
    if ui.button(t!("midi_learn.btn_learn")).clicked() {
        actions.push(ConsoleAction::LearnToggle {
            target: kind.clone(),
            index,
        });
        ui.close();
    }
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
        Some(binding) => button.on_hover_text(binding),
        None => button,
    };
    button.context_menu(|ui| {
        learn_toggle_item(ui, &kind, item.index, actions);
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
        if kind != ConsoleTargetKind::Combination {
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

/// The real keyboard of a manual or pedal of a swell box, which is assigned by using it.
fn assign_row(
    ui: &mut egui::Ui,
    (target, index): (ConsoleTargetKind, usize),
    assigned: Option<&str>,
    (assign, hint): (&str, &str),
    actions: &mut Vec<ConsoleAction>,
) {
    ui.horizontal(|ui| {
        let text = match assigned {
            Some(name) => format!("{} ♪", name),
            None => assign.to_string(),
        };
        let clear_width = if assigned.is_some() { 30.0 } else { 0.0 };
        let size = egui::vec2(ui.available_width() - clear_width, 0.0);
        let button = egui::Button::new(text).truncate().min_size(size);
        let button = ui.add_sized([size.x, ui.spacing().interact_size.y], button);
        if button.on_hover_text(hint).clicked() {
            actions.push(ConsoleAction::Learn {
                target: target.clone(),
                index,
                enable: true,
            });
        }
        if assigned.is_some() {
            let button = ui.button("✖").on_hover_text(t!("console.learn_clear"));
            if button.clicked() {
                actions.push(ConsoleAction::ClearBinding { target, index });
            }
        }
    });
}

fn group_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(text.to_uppercase()).small().weak());
}

/// Draws the console. Nothing is changed here: what the user clicked is
/// returned, and the caller applies it to the application state.
pub fn draw_console(ui: &mut egui::Ui, view: &ConsoleView, keyboard_manual: usize) -> ConsoleResponse {
    let mut response = ConsoleResponse::default();
    let palette = crate::gui_theme::current(ui);
    let playing = palette.accent_text;
    let waiting = palette.danger;

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // --- Generals, Set, Cancel ---
            let has_combinations = !view.generals.is_empty()
                || view.manuals.iter().any(|m| !m.divisionals.is_empty());
            ui.horizontal_wrapped(|ui| {
                for general in &view.generals {
                    let button = pill(ui, &label_of(general), false, Tone::Sounding);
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
                    if pill(ui, &t!("console.set"), view.capture_armed, Tone::Alert)
                        .on_hover_text(t!("console.set_hint"))
                        .clicked()
                    {
                        response.actions.push(ConsoleAction::SetCapture {
                            on: !view.capture_armed,
                        });
                    }
                }
                if pill(ui, &t!("console.cancel"), false, Tone::Sounding).clicked() {
                    response.actions.push(ConsoleAction::Cancel);
                }
                for switch in &view.switches {
                    let button = pill(ui, &label_of(switch), switch.active, Tone::Sounding);
                    let kind = ConsoleTargetKind::Switch;
                    if with_learn_menu(button, switch, kind, &mut response.actions) {
                        response.actions.push(ConsoleAction::SetSwitch {
                            index: switch.index,
                            on: !switch.active,
                        });
                    }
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
                        egui::RichText::new(learning.instruction())
                            .color(waiting)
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
                                    title = title.color(playing);
                                }
                                ui.label(title);

                                assign_row(
                                    ui,
                                    (ConsoleTargetKind::Manual, manual.index),
                                    manual.keyboard.as_deref(),
                                    (&t!("console.keyboard_assign"), &t!("console.keyboard_hint")),
                                    &mut response.actions,
                                );
                                // An assigned keyboard plays its manual on any channel
                                if manual.keyboard.is_none() {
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
                                }

                                group_label(ui, &t!("console.stops"));
                                for stop in &manual.stops {
                                    let button =
                                        tab_toggle(ui, &label_of(stop), stop.active, Tone::Sounding);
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
                                        let button = tab_toggle(
                                            ui,
                                            &label_of(coupler),
                                            coupler.active,
                                            Tone::Linking,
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
                                        if tab_toggle(
                                            ui,
                                            &tremulant.name,
                                            tremulant.active,
                                            Tone::Linking,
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
                                            let button =
                                                pill(ui, &label_of(divisional), false, Tone::Sounding);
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
                let enclosures: Vec<_> = view.enclosures.iter().filter(|e| !e.unlisted).collect();
                if !enclosures.is_empty() || !view.perspectives.is_empty() {
                    ui.allocate_ui_with_layout(
                        egui::vec2(MANUAL_WIDTH + 60.0, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(MANUAL_WIDTH + 60.0);
                            if !enclosures.is_empty() {
                                egui::Frame::group(ui.style()).show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(t!("console.enclosures"))
                                            .heading()
                                            .strong(),
                                    );
                                    for enclosure in &enclosures {
                                        ui.label(&enclosure.name);
                                        let mut position = enclosure.position;
                                        let mut slider = egui::Slider::new(&mut position, 0.0..=1.0);
                                        if let Some(scale) = enclosure.scale() {
                                            slider = slider.custom_formatter(|position, _| {
                                                let step = scale.find_step(position as f32);
                                                format!("{} / {}", step, scale.step_count)
                                            });
                                        }
                                        if ui
                                            .add(slider.show_value(true))
                                            .changed()
                                        {
                                            response.actions.push(ConsoleAction::SetEnclosure {
                                                index: enclosure.index,
                                                position,
                                            });
                                        }
                                        assign_row(
                                            ui,
                                            (ConsoleTargetKind::Enclosure, enclosure.index),
                                            enclosure.pedal.as_deref(),
                                            (&t!("console.pedal_assign"), &t!("console.pedal_hint")),
                                            &mut response.actions,
                                        );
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
                                        if view.output_pairs.len() > 1 {
                                            let mut pair = perspective.pair;
                                            egui::ComboBox::from_id_salt((
                                                "perspective_pair",
                                                perspective.index,
                                            ))
                                            .show_index(
                                                ui,
                                                &mut pair,
                                                view.output_pairs.len(),
                                                |pair| view.output_pairs[pair].as_str(),
                                            );
                                            if pair != perspective.pair {
                                                response.actions.push(
                                                    ConsoleAction::SetPerspectivePair {
                                                        index: perspective.index,
                                                        pair,
                                                    },
                                                );
                                            }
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
