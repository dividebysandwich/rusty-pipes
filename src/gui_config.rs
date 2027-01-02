
use crate::audio::get_supported_sample_rates;
use crate::config::{AppSettings, ConfigShared, ConfigState, RuntimeConfig};
use crate::gui_filepicker;
use crate::gui_midi::MidiMappingWindow;
use anyhow::Result;
use eframe::{App, Frame, egui};
use midir::MidiInput;
use rust_i18n::t;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[allow(dead_code)]
struct ConfigApp {
    shared: Arc<Mutex<ConfigShared>>,
    output: Arc<Mutex<Option<RuntimeConfig>>>,
    is_finished: Arc<Mutex<bool>>,
    /// Index into `available_audio_devices` for the current selection (None = system default).
    selected_audio_device_index: Option<usize>,
    /// Index into `available_ir_files` for the current selection (None = no reverb).
    selected_ir_index: Option<usize>,
    /// Last shared revision we synced from. When the web UI mutates shared
    /// state, we re-derive the combo indices on the next frame.
    last_seen_revision: u64,
    midi_mapping_window: MidiMappingWindow,
    show_lcd_config: bool,
}

impl ConfigApp {
    fn new(
        shared: Arc<Mutex<ConfigShared>>,
        output: Arc<Mutex<Option<RuntimeConfig>>>,
        is_finished: Arc<Mutex<bool>>,
    ) -> Self {
        let (selected_audio_device_index, selected_ir_index, revision) = {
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
                });
            let ir_idx = s
                .state
                .settings
                .ir_file
                .as_ref()
                .and_then(|path| s.state.available_ir_files.iter().position(|(_, p)| p == path));
            (audio_idx, ir_idx, s.revision)
        };

        Self {
            shared,
            output,
            is_finished,
            selected_audio_device_index,
            selected_ir_index,
            last_seen_revision: revision,
            midi_mapping_window: MidiMappingWindow::new(),
            show_lcd_config: false,
        }
    }

    /// Re-derive combo indices when the web UI mutates shared state.
    fn sync_from_shared(&mut self, state: &ConfigState) {
        self.selected_audio_device_index =
            state
                .selected_audio_device_name
                .as_ref()
                .and_then(|selected_name| {
                    state
                        .available_audio_devices
                        .iter()
                        .position(|name| name == selected_name)
                });
        self.selected_ir_index = state
            .settings
            .ir_file
            .as_ref()
            .and_then(|path| state.available_ir_files.iter().position(|(_, p)| p == path));
    }

    fn refresh_sample_rates(&mut self, state: &mut ConfigState) {
        let device_name = self
            .selected_audio_device_index
            .and_then(|idx| state.available_audio_devices.get(idx))
            .cloned();

        if let Ok(rates) = get_supported_sample_rates(device_name) {
            state.available_sample_rates = rates;
            if !state
                .available_sample_rates
                .contains(&state.settings.sample_rate)
            {
                if let Some(&first) = state.available_sample_rates.first() {
                    state.settings.sample_rate = first;
                }
            }
        }
        state.refresh_output_counts();
    }

    fn draw_lcd_config_modal(&mut self, ctx: &egui::Context, state: &mut ConfigState) {
        let mut open = self.show_lcd_config;
        egui::Window::new(t!("config.lcd_title"))
            .open(&mut open)
            .show(ctx, |ui| {
                let mut to_remove = None;

                if ui.button(t!("config.lcd_add")).clicked() {
                    let next_id = state.settings.lcd_displays.len() as u8 + 1;
                    use crate::config::{LcdColor, LcdDisplayConfig, LcdLineType};
                    state.settings.lcd_displays.push(LcdDisplayConfig {
                        id: next_id,
                        line1: LcdLineType::OrganName,
                        line2: LcdLineType::SystemStatus,
                        background_color: LcdColor::White,
                    });
                }

                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .show(ui, |ui| {
                        for (i, display) in state.settings.lcd_displays.iter_mut().enumerate() {
                            ui.group(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(t!("config.lcd_display_label", num = i + 1));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui.button("🗑").clicked() {
                                                to_remove = Some(i);
                                            }
                                        },
                                    );
                                });

                                use crate::config::{LcdColor, LcdLineType};

                                egui::Grid::new(format!("lcd_grid_{}", i))
                                    .num_columns(2)
                                    .show(ui, |ui| {
                                        ui.label(t!("config.lcd_id_label"));
                                        ui.add(
                                            egui::DragValue::new(&mut display.id).range(1..=127),
                                        );
                                        ui.end_row();

                                        ui.label(t!("config.lcd_background_label"));
                                        egui::ComboBox::from_id_salt(format!("lcd_color_{}", i))
                                            .selected_text(format!(
                                                "{:?}",
                                                display.background_color
                                            ))
                                            .show_ui(ui, |ui| {
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::Off,
                                                    "Off",
                                                );
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::White,
                                                    "White",
                                                );
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::Red,
                                                    "Red",
                                                );
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::Green,
                                                    "Green",
                                                );
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::Yellow,
                                                    "Yellow",
                                                );
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::Blue,
                                                    "Blue",
                                                );
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::Magenta,
                                                    "Magenta",
                                                );
                                                ui.selectable_value(
                                                    &mut display.background_color,
                                                    LcdColor::Cyan,
                                                    "Cyan",
                                                );
                                            });
                                        ui.end_row();

                                        let line_options = [
                                            (LcdLineType::Empty, "Empty"),
                                            (LcdLineType::OrganName, "Organ Name"),
                                            (LcdLineType::SystemStatus, "System Status"),
                                            (LcdLineType::LastPreset, "Last Preset"),
                                            (LcdLineType::LastStopChange, "Last Stop Change"),
                                            (LcdLineType::MidiLog, "MIDI Log"),
                                            (LcdLineType::Gain, "Gain"),
                                            (LcdLineType::ReverbMix, "Reverb Mix"),
                                            (LcdLineType::MidiPlayerStatus, "MIDI Player Status"),
                                        ];

                                        ui.label(t!("config.lcd_line1_label"));
                                        egui::ComboBox::from_id_salt(format!("lcd_line1_{}", i))
                                            .selected_text(format!("{}", display.line1))
                                            .show_ui(ui, |ui| {
                                                for (val, label) in &line_options {
                                                    ui.selectable_value(
                                                        &mut display.line1,
                                                        val.clone(),
                                                        *label,
                                                    );
                                                }
                                            });
                                        ui.end_row();

                                        ui.label(t!("config.lcd_line2_label"));
                                        egui::ComboBox::from_id_salt(format!("lcd_line2_{}", i))
                                            .selected_text(format!("{}", display.line2))
                                            .show_ui(ui, |ui| {
                                                for (val, label) in &line_options {
                                                    ui.selectable_value(
                                                        &mut display.line2,
                                                        val.clone(),
                                                        *label,
                                                    );
                                                }
                                            });
                                        ui.end_row();
                                    });
                            });
                            ui.add_space(5.0);
                        }
                    });

                if let Some(idx) = to_remove {
                    state.settings.lcd_displays.remove(idx);
                }
            });
        self.show_lcd_config = open;
    }
}

impl ConfigApp {
    /// The organ to load: the current choice, the library and a file browser.
    fn card_organ(&mut self, ui: &mut egui::Ui, state: &mut ConfigState) {
        use crate::gui_theme as theme;
        theme::card(ui, &t!("web.config_tab_organ"), |ui| {
            let palette = theme::current(ui);
            let name = path_to_str_truncated(state.settings.organ_file.as_deref());
            ui.label(
                egui::RichText::new(name)
                    .size(18.0)
                    .strong()
                    .color(palette.text_strong),
            )
            .on_hover_text(t!("config.tooltip_organ"));
            if state.settings.organ_file.is_some() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(path_to_str_full(state.settings.organ_file.as_deref()))
                            .small()
                            .color(palette.text_muted),
                    )
                    .truncate(),
                );
            }
            ui.add_space(8.0);

            // Organs used before, one click away.
            let library: Vec<(String, std::path::PathBuf)> = ui.ctx().data_mut(|data| {
                data.get_temp_mut_or_insert_with(egui::Id::unique("config_organ_library"), || {
                    crate::config::load_organ_library()
                        .map(|lib| {
                            lib.organs
                                .into_iter()
                                .map(|o| (o.name, o.path))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                })
                .clone()
            });
            if !library.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt("config_organ_list")
                    .max_height(150.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (organ_name, path) in &library {
                            let selected = state.settings.organ_file.as_ref() == Some(path);
                            if theme::tab_toggle(ui, organ_name, selected, theme::Tone::Sounding)
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                state.settings.organ_file = Some(path.clone());
                            }
                        }
                    });
                ui.add_space(8.0);
            }

            if ui.button(t!("config.btn_browse")).clicked() {
                if let Ok(Some(path)) = gui_filepicker::pick_file(
                    &t!("config.picker_organ"),
                    &[(
                        "Organ Files",
                        &["organ", "orgue", "Organ_Hauptwerk_xml", "xml"],
                    )],
                ) {
                    state.settings.organ_file = Some(path);
                }
            }
        });
    }

    /// Output device, sample rate, buffer and levels.
    fn card_audio(&mut self, ui: &mut egui::Ui, state: &mut ConfigState) {
        use crate::gui_theme as theme;
        theme::card(ui, &t!("web.config_tab_audio"), |ui| {
            let control_width = ui.available_width();
            ui.spacing_mut().slider_width = (control_width - 70.0).max(80.0);

            theme::field(
                ui,
                &t!("config.group_audio_device"),
                &t!("config.tooltip_audio_device"),
                |ui| {
                    let selected_audio_text = self
                        .selected_audio_device_index
                        .and_then(|idx| state.available_audio_devices.get(idx))
                        .map_or(t!("config.status_default"), |name| {
                            std::borrow::Cow::Borrowed(name.as_str())
                        })
                        .to_string();
                    egui::ComboBox::from_id_salt("audio_device_combo")
                        .selected_text(selected_audio_text)
                        .width(control_width)
                        .truncate()
                        .show_ui(ui, |ui| {
                            let mut selected_default = false;
                            let mut selected_index = None;
                            if ui
                                .selectable_label(
                                    self.selected_audio_device_index.is_none(),
                                    t!("config.status_default"),
                                )
                                .clicked()
                            {
                                selected_default = true;
                            }
                            for (i, name) in state.available_audio_devices.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        self.selected_audio_device_index == Some(i),
                                        name,
                                    )
                                    .clicked()
                                {
                                    selected_index = Some(i);
                                }
                            }
                            if selected_default {
                                self.selected_audio_device_index = None;
                                state.selected_audio_device_name = None;
                                self.refresh_sample_rates(state);
                            } else if let Some(i) = selected_index {
                                self.selected_audio_device_index = Some(i);
                                state.selected_audio_device_name =
                                    state.available_audio_devices.get(i).cloned();
                                self.refresh_sample_rates(state);
                            }
                        });
                },
            );

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    theme::field(
                        ui,
                        &t!("config.group_sample_rate"),
                        &t!("config.tooltip_sample_rate"),
                        |ui| {
                            egui::ComboBox::from_id_salt("sample_rate_combo")
                                .selected_text(format!("{} Hz", state.settings.sample_rate))
                                .show_ui(ui, |ui| {
                                    for rate in state.available_sample_rates.clone() {
                                        if ui
                                            .selectable_label(
                                                state.settings.sample_rate == rate,
                                                format!("{} Hz", rate),
                                            )
                                            .clicked()
                                        {
                                            state.settings.sample_rate = rate;
                                            state.refresh_output_counts();
                                        }
                                    }
                                });
                        },
                    );
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    theme::field(
                        ui,
                        &t!("config.group_outputs"),
                        &t!("config.tooltip_outputs"),
                        |ui| {
                            egui::ComboBox::from_id_salt("outputs_combo")
                                .selected_text(state.settings.output_channels.to_string())
                                .show_ui(ui, |ui| {
                                    for &count in &state.available_output_counts {
                                        ui.selectable_value(
                                            &mut state.settings.output_channels,
                                            count,
                                            count.to_string(),
                                        );
                                    }
                                });
                        },
                    );
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    theme::field(
                        ui,
                        &t!("config.group_buffer"),
                        &t!("config.tooltip_buffer"),
                        |ui| {
                            ui.add(
                                egui::DragValue::new(&mut state.settings.audio_buffer_frames)
                                    .speed(32.0)
                                    .range(32..=4096),
                            );
                        },
                    );
                });
            });

            theme::field(ui, &t!("config.group_gain"), &t!("config.tooltip_gain"), |ui| {
                ui.add(
                    egui::Slider::new(&mut state.settings.gain, 0.0..=1.0)
                        .show_value(true)
                        .min_decimals(2),
                );
            });
            theme::field(
                ui,
                &t!("config.group_polyphony"),
                &t!("config.tooltip_polyphony"),
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut state.settings.polyphony, 1..=1024 * 16)
                            .show_value(true)
                            .logarithmic(true),
                    );
                },
            );
        });
    }

    /// MIDI inputs with a switch each, plus the LCD displays.
    fn card_midi(&mut self, ui: &mut egui::Ui, state: &mut ConfigState) {
        use crate::gui_theme as theme;
        theme::card(ui, &t!("web.config_tab_midi"), |ui| {
            if state.system_midi_ports.is_empty() {
                ui.label(egui::RichText::new(t!("config.status_no_devices")).weak())
                    .on_hover_text(t!("config.tooltip_midi_inputs"));
            } else {
                let port_names: Vec<String> = state
                    .system_midi_ports
                    .iter()
                    .map(|(_, n)| n.clone())
                    .collect();
                for name in &port_names {
                    let Some(cfg_idx) = state
                        .settings
                        .midi_devices
                        .iter()
                        .position(|d| d.name == *name)
                    else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        theme::switch(ui, &mut state.settings.midi_devices[cfg_idx].enabled)
                            .on_hover_text(t!("config.tooltip_midi_inputs"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(t!("config.btn_map")).clicked() {
                                self.midi_mapping_window.device_index = cfg_idx;
                                self.midi_mapping_window.visible = true;
                            }
                            // The name takes what is left and is cut off if needed.
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(egui::Label::new(name.as_str()).truncate());
                                },
                            );
                        });
                    });
                    ui.add_space(2.0);
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t!("config.lcd_title")).color(theme::current(ui).text_muted),
                );
                if ui.button(t!("config.lcd_button")).clicked() {
                    self.show_lcd_config = true;
                }
            });
        });
    }

    /// Convolution reverb: impulse response and mix.
    fn card_reverb(&mut self, ui: &mut egui::Ui, state: &mut ConfigState) {
        use crate::gui_theme as theme;
        theme::card(ui, &t!("web.config_reverb_heading"), |ui| {
            let control_width = ui.available_width();
            ui.spacing_mut().slider_width = (control_width - 70.0).max(80.0);
            theme::field(
                ui,
                &t!("config.group_ir_file"),
                &t!("config.tooltip_ir_file"),
                |ui| {
                    let current_ir_name = self
                        .selected_ir_index
                        .and_then(|idx| state.available_ir_files.get(idx))
                        .map(|(name, _)| name.clone())
                        .unwrap_or_else(|| t!("config.status_no_reverb").to_string());
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("ir_combo")
                            .selected_text(current_ir_name)
                            .width((control_width - 44.0).max(80.0))
                            .truncate()
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        self.selected_ir_index.is_none(),
                                        t!("config.status_no_reverb"),
                                    )
                                    .clicked()
                                {
                                    self.selected_ir_index = None;
                                    state.settings.ir_file = None;
                                }
                                for (i, (name, path)) in state.available_ir_files.iter().enumerate()
                                {
                                    if ui
                                        .selectable_label(self.selected_ir_index == Some(i), name)
                                        .clicked()
                                    {
                                        self.selected_ir_index = Some(i);
                                        state.settings.ir_file = Some(path.clone());
                                    }
                                }
                            });
                        if ui
                            .button("📂")
                            .on_hover_text(t!("config.tooltip_ir_folder"))
                            .clicked()
                        {
                            if let Ok(dir) = crate::config::get_reverb_directory() {
                                let _ = open::that(dir);
                            }
                        }
                    });
                },
            );
            theme::field(
                ui,
                &t!("config.group_reverb_mix"),
                &t!("config.tooltip_reverb_mix"),
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut state.settings.reverb_mix, 0.0..=1.0)
                            .show_value(true)
                            .min_decimals(2),
                    );
                },
            );
        });
    }

    /// How samples are loaded: memory budget, pre-caching, conversion, tuning.
    fn card_samples(&mut self, ui: &mut egui::Ui, state: &mut ConfigState) {
        use crate::gui_theme as theme;
        theme::card(ui, &t!("web.config_options_heading"), |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(80.0);
            theme::labeled_switch(
                ui,
                &mut state.settings.precache,
                &t!("config.chk_precache"),
                &t!("config.tooltip_precache"),
            );
            ui.add_enabled_ui(state.settings.precache, |ui| {
                ui.indent("compress_precache", |ui| {
                    theme::labeled_switch(
                        ui,
                        &mut state.settings.compress_precache,
                        &t!("config.chk_compress"),
                        &t!("config.tooltip_compress"),
                    );
                });
            });
            theme::labeled_switch(
                ui,
                &mut state.settings.convert_to_16bit,
                &t!("config.chk_convert"),
                &t!("config.tooltip_convert"),
            );
            theme::labeled_switch(
                ui,
                &mut state.settings.original_tuning,
                &t!("config.chk_tuning"),
                &t!("config.tooltip_tuning"),
            );
            // Without the original tuning the organ is tuned to a temperament
            ui.add_enabled_ui(!state.settings.original_tuning, |ui| {
                ui.horizontal(|ui| {
                    ui.label(t!("config.temperament"));
                    let chosen = crate::temperament::title(&state.settings.temperament);
                    egui::ComboBox::from_id_salt("temperament")
                        .selected_text(chosen)
                        .show_ui(ui, |ui| {
                            for (name, title) in crate::temperament::TEMPERAMENTS {
                                let is_chosen = state.settings.temperament == name;
                                if ui.selectable_label(is_chosen, title).clicked() {
                                    state.settings.temperament = name.to_string();
                                }
                            }
                        });
                })
                .response
                .on_hover_text(t!("config.tooltip_temperament"));
            });
            ui.add_space(8.0);
            ui.add_enabled_ui(!state.settings.precache, |ui| {
                theme::field(
                    ui,
                    &t!("config.group_preload"),
                    &t!("config.tooltip_preload"),
                    |ui| {
                        ui.add(
                            egui::Slider::new(&mut state.settings.max_ram_gb, 0.0..=256.0)
                                .show_value(true)
                                .min_decimals(1)
                                .step_by(0.1)
                                .logarithmic(true),
                        );
                    },
                );
            });
        });
    }
}

impl App for ConfigApp {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut Frame) {
        let ctx = &root_ui.ctx().clone();
        // Wake up periodically so we can detect web-driven start/quit
        // requests and incoming shared-state mutations even when the user
        // isn't interacting with the GUI.
        ctx.request_repaint_after(Duration::from_millis(100));

        // --- Lock shared state for this frame ---
        // Clone the Arc so the guard's lifetime ties to a local, freeing
        // `self` for other field accesses inside this method.
        let shared = self.shared.clone();
        let mut shared_guard = shared.lock().unwrap();

        // --- Handle web-driven Start/Quit ---
        if let Some(rc) = shared_guard.web_start_request.take() {
            *self.output.lock().unwrap() = Some(rc);
            *self.is_finished.lock().unwrap() = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if shared_guard.web_quit_request {
            shared_guard.web_quit_request = false;
            *self.is_finished.lock().unwrap() = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        shared_guard.poll_midi_ports();

        // --- Detect external mutations and sync mirrored indices ---
        if shared_guard.revision != self.last_seen_revision {
            self.sync_from_shared(&shared_guard.state);
            self.last_seen_revision = shared_guard.revision;
        }

        let revision_at_start = shared_guard.revision;
        let state = &mut shared_guard.state;

        // Modal MIDI Mapping Window
        self.midi_mapping_window
            .show(ctx, &mut state.settings.midi_devices);

        // Modal LCD Configuration Window
        if self.show_lcd_config {
            self.draw_lcd_config_modal(ctx, state);
        }

        let mut start_clicked = false;
        let mut quit_clicked = false;

        use crate::gui_theme as theme;

        // --- Header ---
        egui::Panel::top("config_header").show(root_ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                theme::pipes_mark(ui, 34.0);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Rusty Pipes")
                            .size(22.0)
                            .strong()
                            .color(theme::current(ui).text_strong),
                    );
                    ui.label(
                        egui::RichText::new(t!("config.window_title"))
                            .small()
                            .color(theme::current(ui).text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .color(theme::current(ui).text_muted),
                    );
                });
            });
            ui.add_space(8.0);
        });

        // --- Action bar: always visible, whatever the scroll position ---
        egui::Panel::bottom("config_actions").show(root_ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let has_organ = state.settings.organ_file.is_some();
                if let Some(err) = &state.error_msg {
                    ui.label(egui::RichText::new(err).color(theme::current(ui).danger));
                } else if !has_organ {
                    ui.label(
                        egui::RichText::new(t!("config.warn_select_organ"))
                            .color(theme::current(ui).warn),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary_button(ui, &t!("config.btn_start"), has_organ).clicked() {
                        start_clicked = true;
                    }
                    if theme::secondary_button(ui, &t!("config.btn_quit")).clicked() {
                        quit_clicked = true;
                    }
                });
            });
            ui.add_space(8.0);
        });

        egui::CentralPanel::default().show(root_ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    // Two columns when there is room, one below the other otherwise.
                    let wide = ui.available_width() >= 860.0;
                    if wide {
                        ui.columns(2, |columns| {
                            self.card_organ(&mut columns[0], state);
                            columns[0].add_space(10.0);
                            self.card_midi(&mut columns[0], state);
                            columns[0].add_space(10.0);
                            self.card_reverb(&mut columns[0], state);
                            self.card_audio(&mut columns[1], state);
                            columns[1].add_space(10.0);
                            self.card_samples(&mut columns[1], state);
                        });
                    } else {
                        self.card_organ(ui, state);
                        ui.add_space(10.0);
                        self.card_audio(ui, state);
                        ui.add_space(10.0);
                        self.card_midi(ui, state);
                        ui.add_space(10.0);
                        self.card_reverb(ui, state);
                        ui.add_space(10.0);
                        self.card_samples(ui, state);
                    }
                    ui.add_space(10.0);
                });
        });

        // --- Resolve button clicks ---
        // We do this after the central panel closure so we can move the
        // shared state into a RuntimeConfig without borrow conflicts.
        if quit_clicked {
            *self.is_finished.lock().unwrap() = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if start_clicked {
            let runtime_config = build_runtime_config(state);
            *self.output.lock().unwrap() = Some(runtime_config);
            *self.is_finished.lock().unwrap() = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // Bump revision so the web UI sees fresh state. We unconditionally
        // bump on every frame the user interacted; cheap to do always.
        if shared_guard.revision == revision_at_start {
            shared_guard.revision = shared_guard.revision.wrapping_add(1);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        *self.is_finished.lock().unwrap() = true;
    }
}

/// Construct a RuntimeConfig from the current shared state. Used by both
/// the local Start button and the web /config/start endpoint (via main.rs).
pub fn build_runtime_config(state: &ConfigState) -> RuntimeConfig {
    RuntimeConfig {
        organ_file: state.settings.organ_file.clone().unwrap_or_default(),
        ir_file: state.settings.ir_file.clone(),
        reverb_mix: state.settings.reverb_mix,
        audio_buffer_frames: state.settings.audio_buffer_frames,
        max_ram_gb: state.settings.max_ram_gb,
        precache: state.settings.precache,
        compress_precache: state.settings.compress_precache,
        convert_to_16bit: state.settings.convert_to_16bit,
        original_tuning: state.settings.original_tuning,
        temperament: state.settings.temperament.clone(),
        midi_file: state.midi_file.clone(),
        midi_devices: state.settings.midi_devices.clone(),
        gain: state.settings.gain,
        polyphony: state.settings.polyphony,
        max_new_voices_per_block: state.settings.max_new_voices_per_block,
        audio_device_name: state.selected_audio_device_name.clone(),
        sample_rate: state.settings.sample_rate,
        output_channels: state.settings.output_channels,
        lcd_displays: state.settings.lcd_displays.clone(),
    }
}

/// Helper to get the full path as a string
fn path_to_str_full(path: Option<&std::path::Path>) -> String {
    path.map_or_else(
        || t!("config.status_none").to_string(),
        |p| p.display().to_string(),
    )
}

/// Helper to get just the filename as a string
fn path_to_str_truncated(path: Option<&std::path::Path>) -> String {
    path.and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map_or(t!("config.status_none").to_string(), |s| s.to_string())
}

/// Runs the GUI configuration loop.
pub fn run_config_ui(
    settings: AppSettings,
    midi_input_arc: Arc<Mutex<Option<MidiInput>>>,
    shared: Arc<Mutex<ConfigShared>>,
) -> Result<Option<RuntimeConfig>> {
    // Initialize ConfigState into shared if it hasn't been already (the
    // server may have populated it earlier; if not, do it now).
    {
        let mut s = shared.lock().unwrap();
        if s.state.available_audio_devices.is_empty()
            && s.state.system_midi_ports.is_empty()
            && s.state.available_ir_files.is_empty()
        {
            // Empty placeholder — populate now.
            s.state = ConfigState::new(settings, &midi_input_arc)?;
            s.revision = s.revision.wrapping_add(1);
        }
    }

    let output = Arc::new(Mutex::new(None));
    let is_finished = Arc::new(Mutex::new(false));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 720.0])
            .with_min_inner_size([460.0, 420.0])
            .with_resizable(true),
        ..Default::default()
    };

    let app = ConfigApp::new(
        Arc::clone(&shared),
        Arc::clone(&output),
        Arc::clone(&is_finished),
    );

    let win_title = t!("config.window_title").to_string();

    eframe::run_native(
        &win_title,
        native_options,
        Box::new(|cc| {
            crate::gui_theme::apply(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Eframe error: {}", e))?;

    let final_config = output.lock().unwrap().clone();
    Ok(final_config)
}
