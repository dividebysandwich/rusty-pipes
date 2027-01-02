//! The page shown before an organ is loaded: which organ, and the settings.

use crate::api::{self, Config, Settings};
use crate::connection::{Resource, change_language, refresh};
use crate::format::{file_name, find_language, mapping_changes};
use crate::play::{AddOrganButton, Entry, entry_list};
use crate::store::{Dialog, attempt, attempt_spawn, open_dialog, store, t, tf};
use crate::ui::{Card, Checkbox, SectionHead, SelectBox, Shell, Slider};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

const REVERB_EXTENSIONS: &str = "wav,flac,mp3";

/// Changes a setting: shown at once, and what the server has if it refuses.
fn change_setting(
    patch: impl FnOnce(&mut Settings),
    field: &'static str,
    value: Value,
    error_key: &'static str,
) {
    store().config.update(|config| {
        if let Some(config) = config {
            patch(&mut config.settings);
        }
    });
    spawn_local(async move {
        if attempt(
            api::set_audio_config(json!({ field: value })),
            error_key,
            None,
        )
        .await
        .is_none()
        {
            refresh(Resource::Config);
        }
    });
}

/// Something of the settings that follows them.
fn setting<T: Clone + Send + Sync + 'static>(pick: fn(&Config) -> T, default: T) -> Signal<T> {
    let config = store().config;
    Signal::derive(move || {
        config
            .with(|config| config.as_ref().map(pick))
            .unwrap_or_else(|| default.clone())
    })
}

#[component]
pub fn ConfigPage() -> impl IntoView {
    let s = store();
    let tabs = vec![
        ("organ", t("config_tab_organ")),
        ("audio", t("config_tab_audio")),
        ("midi", t("config_tab_midi")),
        ("advanced", t("config_tab_advanced")),
    ];
    let (language, languages) = s
        .i18n
        .with_untracked(|i18n| {
            i18n.as_ref().map(|i18n| {
                let chosen = find_language(&i18n.locale, &i18n.languages)
                    .unwrap_or_default()
                    .to_string();
                let choices: Vec<_> = i18n
                    .languages
                    .iter()
                    .map(|l| (l.code.clone(), format!("{} {}", l.flag, l.native_name)))
                    .collect();
                (chosen, choices)
            })
        })
        .unwrap_or_default();
    let actions = view! {
        <SelectBox
            label="Language"
            class="language"
            value=language
            choices=languages
            on_select=Callback::new(change_language)
        />
    }
    .into_any();
    let is_known = Memo::new(move |_| s.config.with(Option::is_some));

    view! {
        <Shell title=t("topbar_config") tabs=tabs tab=s.config_tab actions=actions>
            {move || match (s.config_tab.get().as_str(), is_known.get()) {
                ("audio", true) => view! { <AudioConfigSection /> }.into_any(),
                ("midi", true) => view! { <MidiSection /> }.into_any(),
                ("advanced", true) => view! { <AdvancedSection /> }.into_any(),
                (_, true) => view! { <SelectOrganSection /> }.into_any(),
                (_, false) => ().into_any(),
            }}
        </Shell>
    }
}

// ---------- Organ ----------

fn select_organ(path: String, name: String) {
    let selected = path.clone();
    store().config.update(|config| {
        if let Some(config) = config {
            config.settings.organ_file = Some(selected);
        }
    });
    spawn_local(async move {
        let done = tf("config_selected_fmt", &[("name", &name)]);
        let request = api::post("/config/organ", json!({ "path": path }));
        if attempt(request, "err_selection_fmt", Some(done))
            .await
            .is_none()
        {
            refresh(Resource::Config);
        }
    });
}

fn remove_organ(path: String, name: String) {
    open_dialog(Dialog::Confirm {
        question: tf("config_remove_organ_confirm_fmt", &[("name", &name)]),
        confirm: t("config_btn_remove_organ"),
        on_confirm: Callback::new(move |_| {
            let removed = tf("config_removed_organ_fmt", &[("name", &name)]);
            let request = api::post("/config/library/remove-organ", json!({ "path": path }));
            attempt_spawn(request, "err_update_fmt", Some(removed));
        }),
    });
}

#[component]
fn SelectOrganSection() -> impl IntoView {
    let config = store().config;
    let library = Memo::new(move |_| {
        config
            .with(|c| {
                c.as_ref()
                    .map(|c| (c.organ_library.clone(), c.settings.organ_file.clone()))
            })
            .unwrap_or_default()
    });
    let has_organ = Memo::new(move |_| library.with(|(_, selected)| selected.is_some()));
    let entries = move || {
        let (organs, selected) = library.get();
        organs
            .into_iter()
            .map(|organ| {
                let is_selected = selected.as_deref() == Some(organ.path.as_str());
                let (path, name) = (organ.path.clone(), organ.name.clone());
                let (removed_path, removed_name) = (organ.path.clone(), organ.name.clone());
                Entry {
                    name: organ.name,
                    detail: organ.path,
                    badge: is_selected.then(|| t("config_organ_badge_selected")),
                    on_select: Callback::new(move |_| select_organ(path.clone(), name.clone())),
                    removal: Some((
                        t("config_btn_remove_organ"),
                        Callback::new(move |_| {
                            remove_organ(removed_path.clone(), removed_name.clone())
                        }),
                    )),
                }
            })
            .collect::<Vec<_>>()
    };
    let quit = |_| {
        open_dialog(Dialog::Confirm {
            question: t("config_quit_confirm"),
            confirm: t("config_btn_quit"),
            on_confirm: Callback::new(|_| {
                attempt_spawn(api::post_empty("/config/quit"), "err_quit_fmt", None)
            }),
        })
    };
    view! {
        <SectionHead title=t("config_select_organ_heading") hint=t("config_select_organ_hint")>
            <AddOrganButton />
        </SectionHead>
        {move || {
            let entries = entries();
            if entries.is_empty() {
                view! { <p class="muted">{t("config_organs_empty")}</p> }.into_any()
            } else {
                entry_list(entries).into_any()
            }
        }}
        <div class="start card">
            <button
                type="button"
                class="button primary big"
                disabled=move || !has_organ.get()
                on:click=|_| attempt_spawn(api::post_empty("/config/start"), "err_start_fmt", None)
            >
                {t("config_btn_start")}
            </button>
            <button type="button" class="button outline big" on:click=quit>
                {t("config_btn_quit")}
            </button>
            <Show when=move || !has_organ.get()>
                <p class="muted small">{t("config_warn_no_organ")}</p>
            </Show>
        </div>
    }
}

// ---------- Audio ----------

#[component]
fn AudioConfigSection() -> impl IntoView {
    let devices = setting(
        |c| {
            let mut choices = vec![(String::new(), t("config_audio_device_default"))];
            choices.extend(
                c.available_audio_devices
                    .iter()
                    .map(|name| (name.clone(), name.clone())),
            );
            choices
        },
        Vec::new(),
    );
    let rates = setting(
        |c| {
            c.available_sample_rates
                .iter()
                .map(|r| (r.to_string(), format!("{r} Hz")))
                .collect()
        },
        Vec::new(),
    );
    let reverbs = setting(
        |c| {
            let mut choices = vec![(String::new(), t("config_reverb_none"))];
            choices.extend(
                c.available_ir_files
                    .iter()
                    .map(|file| (file.path.clone(), file.name.clone())),
            );
            // A file from another folder isn't in the list.
            if let Some(chosen) = c
                .settings
                .ir_file
                .as_ref()
                .filter(|chosen| !choices.iter().any(|(path, _)| path == *chosen))
            {
                choices.push((chosen.clone(), file_name(chosen).to_string()));
            }
            choices
        },
        Vec::new(),
    );
    let set_device = Callback::new(|name: String| {
        let name = (!name.is_empty()).then_some(name);
        attempt_spawn(
            api::post("/config/audio-device", json!({ "name": name })),
            "err_audio_device_fmt",
            None,
        );
    });
    let set_rate = Callback::new(|rate: String| {
        let rate = rate.parse::<u32>().unwrap_or(0);
        attempt_spawn(
            api::post("/config/sample-rate", json!({ "rate": rate })),
            "err_sample_rate_fmt",
            None,
        );
    });
    let set_reverb = Callback::new(|path: String| {
        let path = (!path.is_empty()).then_some(path);
        attempt_spawn(
            api::post("/config/ir-file", json!({ "path": path })),
            "err_ir_file_fmt",
            None,
        );
    });
    let browse = move |_| {
        let pick = Callback::new(|path: String| {
            let selected = tf("config_ir_selected_fmt", &[("path", &path)]);
            attempt_spawn(
                api::post("/config/ir-file", json!({ "path": path })),
                "err_ir_file_fmt",
                Some(selected),
            );
        });
        open_dialog(Dialog::Files {
            title: t("file_browser_title_ir"),
            extensions: REVERB_EXTENSIONS,
            on_pick: pick,
        });
    };

    view! {
        <SectionHead title=t("config_tab_audio") />
        <Card title=t("config_audio_device_heading")>
            <SelectBox
                label=t("config_audio_device_heading")
                class="full"
                value=setting(|c| c.selected_audio_device_name.clone().unwrap_or_default(), String::new())
                choices=devices
                on_select=set_device
            />
        </Card>
        <Card title=t("config_sample_rate_heading")>
            <div class="row">
                <SelectBox
                    label=t("config_sample_rate_heading")
                    value=setting(|c| c.settings.sample_rate.to_string(), String::new())
                    choices=rates
                    on_select=set_rate
                />
                <span class="muted small">{t("config_sample_rate_hint")}</span>
            </div>
        </Card>
        <Card title=t("config_reverb_heading")>
            <div class="field wide">
                <SelectBox
                    label=t("config_reverb_heading")
                    class="grow"
                    value=setting(|c| c.settings.ir_file.clone().unwrap_or_default(), String::new())
                    choices=reverbs
                    on_select=set_reverb
                />
                <button type="button" class="button outline" on:click=browse>
                    {t("config_btn_browse")}
                </button>
            </div>
            <div class="field wide">
                <span>{t("audio_mix_label")}</span>
                <Slider
                    label=t("audio_mix_label")
                    value=setting(|c| c.settings.reverb_mix, 0.0)
                    min=0.0
                    max=1.0
                    step=0.01
                    decimals=2
                    on_commit=Callback::new(|mix: f64| {
                        change_setting(|s| s.reverb_mix = mix, "reverb_mix", json!(mix), "err_mix_fmt")
                    })
                />
            </div>
        </Card>
        <Card title=t("audio_master_gain")>
            <Slider
                label=t("audio_master_gain")
                value=setting(|c| c.settings.gain, 0.0)
                min=0.0
                max=1.0
                step=0.01
                decimals=2
                on_commit=Callback::new(|gain: f64| change_setting(|s| s.gain = gain, "gain", json!(gain), "err_gain_fmt"))
            />
        </Card>
        <Card title=t("audio_polyphony")>
            <Slider
                label=t("audio_polyphony")
                value=setting(|c| c.settings.polyphony as f64, 0.0)
                min=1.0
                max=2048.0
                step=1.0
                on_commit=Callback::new(|polyphony: f64| {
                    let polyphony = polyphony as u32;
                    change_setting(|s| s.polyphony = polyphony, "polyphony", json!(polyphony), "err_polyphony_fmt")
                })
            />
        </Card>
    }
}

// ---------- MIDI ----------

#[component]
fn MidiSection() -> impl IntoView {
    let config = store().config;
    let ports = Memo::new(move |_| {
        config
            .with(|config| {
                config.as_ref().map(|c| {
                    // Equal devices have the same name.
                    let device = |name: &str| {
                        c.settings
                            .midi_devices
                            .iter()
                            .find(|d| d.name == name)
                            .cloned()
                    };
                    c.system_midi_ports
                        .iter()
                        .map(|port| (port.name.clone(), device(&port.name)))
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default()
    });
    let rescan = |_| {
        attempt_spawn(
            api::post_empty("/config/midi/rescan"),
            "err_rescan_fmt",
            Some(t("config_midi_rescan_done")),
        )
    };
    let row = |(name, device): (String, Option<api::MidiDevice>)| {
        let is_enabled = device.as_ref().is_some_and(|d| d.enabled);
        let summary = device.as_ref().map(|device| {
            if device.mapping_mode == "Simple" {
                return tf(
                    "config_midi_summary_simple_fmt",
                    &[("num", &(device.simple_target_channel + 1))],
                );
            }
            match mapping_changes(device) {
                changes if changes.is_empty() => t("config_midi_summary_complex_default"),
                changes => tf("config_midi_summary_complex_fmt", &[("notes", &changes)]),
            }
        });
        let (enabled_name, mapped_name) = (name.clone(), name.clone());
        let enable = move |event| {
            let body = json!({ "name": enabled_name, "enabled": event_target_checked(&event) });
            attempt_spawn(api::update_midi_device(body), "err_update_fmt", None);
        };
        view! {
            <li class="entry midi" class:off=!is_enabled>
                <label class="check entry-main">
                    <input type="checkbox" prop:checked=is_enabled on:change=enable />
                    <span class="entry-text">
                        <span class="name">{name}</span>
                        <span class="detail">{summary}</span>
                    </span>
                </label>
                <button
                    type="button"
                    class="button outline"
                    disabled=device.is_none()
                    on:click=move |_| open_dialog(Dialog::Mapping(mapped_name.clone()))
                >
                    {t("config_midi_map_button")}
                </button>
            </li>
        }
    };
    view! {
        <SectionHead title=t("config_midi_heading") hint=t("config_midi_hint")>
            <button type="button" class="button outline" on:click=rescan>
                {t("config_btn_rescan")}
            </button>
        </SectionHead>
        {move || {
            let ports = ports.get();
            if ports.is_empty() {
                view! { <p class="muted">{t("config_midi_none")}</p> }.into_any()
            } else {
                view! { <ul class="entries">{ports.into_iter().map(row).collect_view()}</ul> }.into_any()
            }
        }}
    }
}

// ---------- Advanced ----------

/// A number that is taken over when the field is left or Enter is pressed.
#[component]
fn NumberField(
    #[prop(into)] label: String,
    value: Signal<f64>,
    min: f64,
    max: f64,
    step: f64,
    on_commit: Callback<f64>,
) -> impl IntoView {
    let typed = RwSignal::new(None::<String>);
    let commit = move || {
        let chosen = typed
            .get_untracked()
            .and_then(|typed| typed.parse::<f64>().ok());
        typed.set(None);
        if let Some(chosen) =
            chosen.filter(|chosen| *chosen != value.get_untracked() && (min..=max).contains(chosen))
        {
            on_commit.run(chosen);
        }
    };
    view! {
        <input
            type="number"
            aria-label=label
            min=min
            max=max
            step=step
            prop:value=move || typed.get().unwrap_or_else(|| value.get().to_string())
            on:input=move |event| typed.set(Some(event_target_value(&event)))
            on:blur=move |_| commit()
            on:keydown=move |event| {
                if event.key() == "Enter" {
                    commit();
                }
            }
        />
    }
}

#[component]
fn AdvancedSection() -> impl IntoView {
    let precache = setting(|c| c.settings.precache, false);
    let original_tuning = setting(|c| c.settings.original_tuning, false);
    let option = |label: String,
                  value: Signal<bool>,
                  field: &'static str,
                  patch: fn(&mut Settings, bool)| {
        let change = Callback::new(move |on: bool| {
            change_setting(|s| patch(s, on), field, json!(on), "err_update_fmt")
        });
        view! { <Checkbox label=label checked=value on_change=change /> }
    };
    view! {
        <SectionHead title=t("config_advanced_heading") />
        <Card title=t("config_buffer_heading")>
            <div class="row">
                <NumberField
                    label=t("config_buffer_heading")
                    value=setting(|c| c.settings.audio_buffer_frames as f64, 0.0)
                    min=32.0
                    max=4096.0
                    step=32.0
                    on_commit=Callback::new(|frames: f64| {
                        let frames = frames as u32;
                        change_setting(|s| s.audio_buffer_frames = frames, "audio_buffer_frames", json!(frames), "err_buffer_fmt")
                    })
                />
                <span class="muted small">{t("config_buffer_hint")}</span>
            </div>
        </Card>
        <Card title=t("config_max_ram_heading")>
            <Slider
                label=t("config_max_ram_heading")
                value=setting(|c| c.settings.max_ram_gb, 0.0)
                min=0.1
                max=64.0
                step=0.1
                decimals=1
                disabled=precache
                on_commit=Callback::new(|gb: f64| change_setting(|s| s.max_ram_gb = gb, "max_ram_gb", json!(gb), "err_ram_fmt"))
            />
            <p class="muted small">{t("config_max_ram_hint")}</p>
        </Card>
        <Card title=t("config_options_heading")>
            <div class="options">
                {option(t("config_chk_precache"), precache, "precache", |s, on| s.precache = on)}
                <Checkbox
                    label=t("config_chk_compress")
                    class="indented"
                    title=t("config_tooltip_compress")
                    checked=setting(|c| c.settings.compress_precache, false)
                    disabled=Signal::derive(move || !precache.get())
                    on_change=Callback::new(|on: bool| {
                        change_setting(|s| s.compress_precache = on, "compress_precache", json!(on), "err_update_fmt")
                    })
                />
                {option(
                    t("config_chk_convert"),
                    setting(|c| c.settings.convert_to_16bit, false),
                    "convert_to_16bit",
                    |s, on| s.convert_to_16bit = on,
                )}
                {option(
                    t("config_chk_tuning"),
                    original_tuning,
                    "original_tuning",
                    |s, on| s.original_tuning = on,
                )}
                // Without the original tuning the organ is tuned to a temperament.
                <label
                    class="field indented"
                    class:disabled=move || original_tuning.get()
                    title=t("config_tooltip_temperament")
                >
                    <span>{t("config_temperament")}</span>
                    <SelectBox
                        label=t("config_temperament")
                        value=setting(|c| c.settings.temperament.clone(), String::new())
                        choices=setting(
                            |c| c.temperaments.iter().map(|t| (t.name.clone(), t.title.clone())).collect(),
                            Vec::new(),
                        )
                        disabled=original_tuning
                        on_select=Callback::new(|name: String| {
                            let chosen = name.clone();
                            change_setting(|s| s.temperament = chosen, "temperament", json!(name), "err_update_fmt")
                        })
                    />
                </label>
            </div>
        </Card>
    }
}
