//! The page of a loaded organ, apart from its console.

use crate::api::{self, Preset, Stop, Tremulant};
use crate::connection::{Resource, refresh, start_learning};
use crate::console::ConsoleSection;
use crate::format::{division_name, group_stops, stop_name};
use crate::store::{
    Action, ActionKind, Dialog, attempt, attempt_spawn, channel_choices, open_dialog, store, t, tf,
    toast,
};
use crate::ui::{Card, SectionHead, SelectBox, Shell, Slider, Tile};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

const ORGAN_EXTENSIONS: &str = "organ,orgue,Organ_Hauptwerk_xml,xml";

#[component]
pub fn PlayPage() -> impl IntoView {
    let s = store();
    let tabs = vec![
        ("console", t("console_tab")),
        ("presets", t("tab_presets")),
        ("stops", t("tab_stops")),
        ("tremulants", t("tab_tremulants")),
        ("audio", t("tab_audio")),
        ("recording", t("tab_recording")),
        ("organs", t("tab_organs")),
    ];
    // The address may name a tab that doesn't exist.
    if !tabs
        .iter()
        .any(|(id, _)| s.play_tab.with_untracked(|tab| tab == id))
    {
        s.play_tab.set("console".to_string());
    }
    let title = Signal::derive(move || {
        let name = s.organ_name.get();
        if name.is_empty() {
            "Rusty Pipes".to_string()
        } else {
            name
        }
    });
    let panic = move |_| {
        attempt_spawn(
            api::post_empty("/panic"),
            "err_panic_fmt",
            Some(t("toast_panic")),
        )
    };
    let actions = view! {
        <button type="button" class="button destructive panic" on:click=panic>
            {t("topbar_panic")}
        </button>
    }
    .into_any();

    view! {
        <Shell title=title tabs=tabs tab=s.play_tab actions=actions>
            {move || match s.play_tab.get().as_str() {
                "presets" => view! { <PresetsSection /> }.into_any(),
                "stops" => view! { <StopsSection /> }.into_any(),
                "tremulants" => view! { <TremulantsSection /> }.into_any(),
                "audio" => view! { <AudioSection /> }.into_any(),
                "recording" => view! { <RecordingSection /> }.into_any(),
                "organs" => view! { <OrgansSection /> }.into_any(),
                _ => view! { <ConsoleSection /> }.into_any(),
            }}
        </Shell>
    }
}

// ---------- Presets ----------

fn load_preset(preset: &Preset) {
    let name = preset
        .name
        .clone()
        .unwrap_or_else(|| format!("F{}", preset.slot));
    let path = format!("/presets/{}/load", preset.slot);
    spawn_local(async move {
        let loaded = tf("toast_loaded_fmt", &[("name", &name)]);
        if attempt(api::post_empty(path), "err_load_fmt", Some(loaded))
            .await
            .is_some()
        {
            refresh(Resource::Stops);
        }
    });
}

fn open_preset_actions(preset: Preset) {
    let slot = preset.slot;
    let title = match &preset.name {
        Some(name) => tf(
            "modal_preset_title_named_fmt",
            &[("num", &slot), ("name", name)],
        ),
        None => tf("modal_preset_title_fmt", &[("num", &slot)]),
    };
    let (to_load, to_save) = (preset.clone(), preset.clone());
    let actions = vec![
        Action::new(t("preset_action_load"), move || load_preset(&to_load))
            .kind(ActionKind::Primary)
            .disabled(!preset.occupied),
        Action::new(t("preset_action_save"), move || {
            open_dialog(Dialog::SavePreset(to_save.clone()))
        }),
        Action::new(t("preset_action_learn"), move || {
            start_learning(json!({ "target": "preset", "preset_slot": slot }))
        }),
        Action::new(t("preset_action_clear"), move || {
            attempt_spawn(
                api::delete(format!("/midi-bindings/preset/{slot}")),
                "err_clear_fmt",
                Some(tf("toast_cleared_preset_fmt", &[("num", &slot)])),
            )
        })
        .kind(ActionKind::Destructive),
    ];
    open_dialog(Dialog::Actions {
        title,
        description: None,
        actions,
    });
}

#[component]
fn PresetsSection() -> impl IntoView {
    let presets = store().presets;
    let count = Memo::new(move |_| presets.with(Vec::len));
    let tile = move |place: usize| {
        let preset = Memo::new(move |_| presets.with(|all| all.get(place).cloned()));
        let tap = move |_| {
            if let Some(preset) = preset.get_untracked() {
                if preset.occupied {
                    load_preset(&preset)
                } else {
                    open_preset_actions(preset)
                }
            }
        };
        let long = move |_| {
            if let Some(preset) = preset.get_untracked() {
                open_preset_actions(preset);
            }
        };
        let is_last =
            Signal::derive(move || preset.with(|p| p.as_ref().is_some_and(|p| p.is_last_loaded)));
        view! {
            <Tile class="tile preset" active=is_last on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
                <span class="slot">{move || preset.with(|p| p.as_ref().map(|p| format!("F{}", p.slot)))}</span>
                <span class="name" class:empty=move || preset.with(|p| p.as_ref().is_none_or(|p| !p.occupied))>
                    {move || preset.with(|p| p.as_ref().and_then(|p| p.name.clone())).unwrap_or_else(|| t("preset_empty"))}
                </span>
            </Tile>
        }
    };
    view! {
        <SectionHead title=t("tab_presets") hint=t("presets_hint") />
        <div class="grid presets">{move || (0..count.get()).map(tile).collect_view()}</div>
    }
}

// ---------- Stops ----------

fn set_stop(index: usize, channel: u8, active: bool) {
    store().stops.update(|stops| {
        if let Some(stop) = stops.iter_mut().find(|stop| stop.index == index) {
            stop.active_channels.retain(|other| *other != channel);
            if active {
                stop.active_channels.push(channel);
            }
        }
    });
    spawn_local(async move {
        let request = api::post(
            format!("/stops/{index}/channels/{channel}"),
            json!({ "active": active }),
        );
        if attempt(request, "err_stop_toggle_fmt", None)
            .await
            .is_none()
        {
            refresh(Resource::Stops);
        }
    });
}

fn open_stop_actions(stop: Stop, channel: u8) {
    let index = stop.index;
    let number = channel + 1;
    let learn = move |is_enable: bool| {
        start_learning(
            json!({ "target": "stop", "stop_index": index, "channel": channel, "is_enable": is_enable }),
        )
    };
    let cleared = tf(
        "toast_cleared_stop_fmt",
        &[("name", &stop.name), ("num", &number)],
    );
    let actions = vec![
        Action::new(t("stop_action_learn_enable"), move || learn(true)),
        Action::new(t("stop_action_learn_disable"), move || learn(false)),
        Action::new(t("stop_action_clear"), move || {
            attempt_spawn(
                api::delete(format!("/midi-bindings/stop/{index}/{channel}")),
                "err_clear_fmt",
                Some(cleared.clone()),
            )
        })
        .kind(ActionKind::Destructive),
    ];
    open_dialog(Dialog::Actions {
        title: stop.name,
        description: Some(tf("stop_actions_channel_fmt", &[("num", &number)])),
        actions,
    });
}

#[component]
fn StopsSection() -> impl IntoView {
    let s = store();
    // Only the names: switching a stop doesn't build the tiles again.
    let divisions = Memo::new(move |_| {
        s.stops.with(|stops| {
            group_stops(stops)
                .into_iter()
                .map(|(division, places)| {
                    let tiles: Vec<_> = places
                        .into_iter()
                        .map(|place| {
                            (
                                place,
                                stop_name(&stops[place]).to_string(),
                                stops[place].name.clone(),
                            )
                        })
                        .collect();
                    (
                        division_name(&division, &t("default_division_heading")),
                        tiles,
                    )
                })
                .collect::<Vec<_>>()
        })
    });
    let tile = move |(place, shown, name): (usize, String, String)| {
        let stop = move || s.stops.with_untracked(|stops| stops.get(place).cloned());
        let is_active = Signal::derive(move || {
            let channel = s.channel.get();
            s.stops.with(|stops| {
                stops
                    .get(place)
                    .is_some_and(|stop| stop.active_channels.contains(&channel))
            })
        });
        let tap = move |_| {
            if let Some(stop) = stop() {
                set_stop(
                    stop.index,
                    s.channel.get_untracked(),
                    !is_active.get_untracked(),
                );
            }
        };
        let long = move |_| {
            if let Some(stop) = stop() {
                open_stop_actions(stop, s.channel.get_untracked());
            }
        };
        view! {
            <Tile class="tile small" active=is_active title=name on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
                {shown}
            </Tile>
        }
    };
    view! {
        <SectionHead title=t("tab_stops") hint=t("stops_channel_hint")>
            <label class="field">
                <span>{t("stops_channel_label")}</span>
                <SelectBox
                    label=t("stops_channel_label")
                    value=Signal::derive(move || s.channel.get().to_string())
                    choices=channel_choices()
                    on_select=Callback::new(move |channel: String| s.channel.set(channel.parse().unwrap_or(0)))
                />
            </label>
        </SectionHead>
        <div class="divisions">
            {move || {
                divisions
                    .get()
                    .into_iter()
                    .map(|(division, tiles)| {
                        view! {
                            <section class="division">
                                <h3>{division}</h3>
                                <div class="grid stops">{tiles.into_iter().map(tile).collect_view()}</div>
                            </section>
                        }
                    })
                    .collect_view()
            }}
        </div>
    }
}

// ---------- Tremulants ----------

fn set_tremulant(id: String, active: bool) {
    store().tremulants.update(|tremulants| {
        if let Some(tremulant) = tremulants
            .iter_mut()
            .flatten()
            .find(|tremulant| tremulant.id == id)
        {
            tremulant.active = active;
        }
    });
    spawn_local(async move {
        let request = api::post(
            format!("/tremulants/{}", api::encode(&id)),
            json!({ "active": active }),
        );
        if attempt(request, "err_tremulant_fmt", None).await.is_none() {
            refresh(Resource::Tremulants);
        }
    });
}

fn tremulant_name(tremulant: &Tremulant) -> String {
    if tremulant.name.is_empty() {
        tremulant.id.clone()
    } else {
        tremulant.name.clone()
    }
}

fn open_tremulant_actions(tremulant: Tremulant) {
    let name = tremulant_name(&tremulant);
    let id = tremulant.id;
    let learn = {
        let id = id.clone();
        move |is_enable: bool| {
            start_learning(
                json!({ "target": "tremulant", "tremulant_id": id, "is_enable": is_enable }),
            )
        }
    };
    let learn_off = learn.clone();
    let cleared = tf("toast_cleared_tremulant_fmt", &[("name", &name)]);
    let actions = vec![
        Action::new(t("trem_action_learn_enable"), move || learn(true)),
        Action::new(t("trem_action_learn_disable"), move || learn_off(false)),
        Action::new(t("trem_action_clear"), move || {
            let path = format!("/midi-bindings/tremulant/{}", api::encode(&id));
            attempt_spawn(api::delete(path), "err_clear_fmt", Some(cleared.clone()))
        })
        .kind(ActionKind::Destructive),
    ];
    open_dialog(Dialog::Actions {
        title: name,
        description: None,
        actions,
    });
}

#[component]
fn TremulantsSection() -> impl IntoView {
    let tremulants = store().tremulants;
    // None until they are known.
    let count = Memo::new(move |_| tremulants.with(|all| all.as_ref().map(Vec::len)));
    let tile = move |place: usize| {
        let tremulant = Memo::new(move |_| {
            tremulants.with(|all| all.as_ref().and_then(|all| all.get(place).cloned()))
        });
        let tap = move |_| {
            if let Some(tremulant) = tremulant.get_untracked() {
                set_tremulant(tremulant.id, !tremulant.active);
            }
        };
        let long = move |_| {
            if let Some(tremulant) = tremulant.get_untracked() {
                open_tremulant_actions(tremulant);
            }
        };
        let is_active =
            Signal::derive(move || tremulant.with(|t| t.as_ref().is_some_and(|t| t.active)));
        view! {
            <Tile class="tile" active=is_active on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
                {move || tremulant.with(|t| t.as_ref().map(tremulant_name))}
            </Tile>
        }
    };
    view! {
        <SectionHead title=t("tab_tremulants") hint=t("tremulants_hint") />
        {move || match count.get() {
            Some(0) => view! { <p class="muted">{t("no_tremulants")}</p> }.into_any(),
            count => view! { <div class="grid tremulants">{(0..count.unwrap_or(0)).map(tile).collect_view()}</div> }
                .into_any(),
        }}
    }
}

// ---------- Audio ----------

#[component]
fn AudioSection() -> impl IntoView {
    let s = store();
    let is_known = Memo::new(move |_| s.audio.with(Option::is_some));
    let value = move |pick: fn(&api::AudioSettings) -> f64| {
        Signal::derive(move || {
            s.audio
                .with(|audio| audio.as_ref().map(pick).unwrap_or(0.0))
        })
    };
    // Shows the change at once, and what the server has if it refuses.
    let change = |patch: fn(&mut api::AudioSettings, f64),
                  path: &'static str,
                  field: &'static str,
                  key: &'static str| {
        Callback::new(move |chosen: f64| {
            store().audio.update(|audio| {
                if let Some(audio) = audio {
                    patch(audio, chosen);
                }
            });
            spawn_local(async move {
                if attempt(api::post(path, json!({ field: chosen })), key, None)
                    .await
                    .is_none()
                {
                    refresh(Resource::Audio);
                }
            });
        })
    };
    let reverb_choices = Signal::derive(move || {
        let mut choices = vec![("-1".to_string(), t("reverb_disabled"))];
        s.reverbs.with(|reverbs| {
            choices.extend(
                reverbs
                    .iter()
                    .map(|r| (r.index.to_string(), r.name.clone())),
            )
        });
        choices
    });
    let reverb = Signal::derive(move || {
        let index = s
            .audio
            .with(|audio| audio.as_ref().and_then(|audio| audio.active_reverb_index));
        index.map_or("-1".to_string(), |index| index.to_string())
    });
    let select_reverb = Callback::new(move |chosen: String| {
        let index: i64 = chosen.parse().unwrap_or(-1);
        s.audio.update(|audio| {
            if let Some(audio) = audio {
                audio.active_reverb_index = usize::try_from(index).ok();
            }
        });
        spawn_local(async move {
            let request = api::post("/audio/reverbs/select", json!({ "index": index }));
            if attempt(request, "err_reverb_fmt", None).await.is_none() {
                refresh(Resource::Audio);
            }
        });
    });

    view! {
        <SectionHead title=t("tab_audio") />
        <Show when=move || is_known.get()>
            <Card title=t("audio_master_gain")>
                <Slider
                    label=t("audio_master_gain")
                    value=value(|audio| audio.gain)
                    min=0.0
                    max=2.0
                    step=0.01
                    decimals=2
                    on_commit=change(|audio, gain| audio.gain = gain, "/audio/gain", "value", "err_gain_fmt")
                />
            </Card>
            <Card title=t("audio_polyphony")>
                <Slider
                    label=t("audio_polyphony")
                    value=value(|audio| audio.polyphony as f64)
                    min=16.0
                    max=512.0
                    step=16.0
                    on_commit=change(
                        |audio, polyphony| audio.polyphony = polyphony as u32,
                        "/audio/polyphony",
                        "value",
                        "err_polyphony_fmt",
                    )
                />
            </Card>
            <Card title=t("audio_reverb_heading")>
                <label class="field wide">
                    <span>{t("audio_ir_label")}</span>
                    <SelectBox
                        label=t("audio_ir_label")
                        class="grow"
                        value=reverb
                        choices=reverb_choices
                        on_select=select_reverb
                    />
                </label>
                <div class="field wide">
                    <span>{t("audio_mix_label")}</span>
                    <Slider
                        label=t("audio_mix_label")
                        value=value(|audio| audio.reverb_mix)
                        min=0.0
                        max=1.0
                        step=0.01
                        decimals=2
                        on_commit=change(|audio, mix| audio.reverb_mix = mix, "/audio/reverbs/mix", "mix", "err_mix_fmt")
                    />
                </div>
            </Card>
        </Show>
    }
}

// ---------- Recording ----------

#[component]
fn RecordButton(kind: &'static str) -> impl IntoView {
    let audio = store().audio;
    let is_recording = Memo::new(move |_| {
        audio.with(|audio| {
            audio.as_ref().is_some_and(|a| {
                if kind == "midi" {
                    a.is_recording_midi
                } else {
                    a.is_recording_audio
                }
            })
        })
    });
    let toggle = move |_| {
        let active = !is_recording.get_untracked();
        let done = t(&format!(
            "toast_rec_{kind}_{}",
            if active { "started" } else { "saved" }
        ));
        spawn_local(async move {
            let request = api::post(format!("/record/{kind}"), json!({ "active": active }));
            attempt(request, "err_recording_fmt", Some(done)).await;
            refresh(Resource::Audio);
        });
    };
    view! {
        <Card>
            <button
                type="button"
                class="button record"
                aria-pressed=move || is_recording.get().to_string()
                on:click=toggle
            >
                {move || t(&format!("rec_{kind}_{}", if is_recording.get() { "stop" } else { "start" }))}
            </button>
            <p class="muted small">{t(&format!("rec_{kind}_hint"))}</p>
        </Card>
    }
}

#[component]
fn RecordingSection() -> impl IntoView {
    let is_known = Memo::new(move |_| store().audio.with(Option::is_some));
    view! {
        <SectionHead title=t("tab_recording") />
        <Show when=move || is_known.get()>
            <RecordButton kind="midi" />
            <RecordButton kind="audio" />
        </Show>
    }
}

// ---------- Organs ----------

/// A row of a list of organs.
pub struct Entry {
    pub name: String,
    pub detail: String,
    pub badge: Option<String>,
    pub on_select: Callback<()>,
    /// The text of the button that removes it, and what it does.
    pub removal: Option<(String, Callback<()>)>,
}

pub fn entry_list(entries: Vec<Entry>) -> impl IntoView {
    let row = |entry: Entry| {
        let Entry {
            name,
            detail,
            badge,
            on_select,
            removal,
        } = entry;
        let is_current = badge.is_some();
        view! {
            <li class="entry" class:current=is_current>
                <button type="button" class="entry-main" on:click=move |_| on_select.run(())>
                    <span class="entry-text">
                        <span class="name">{name}</span>
                        <span class="detail">{detail}</span>
                    </span>
                    {badge.map(|badge| view! { <span class="badge">{badge}</span> })}
                </button>
                {removal
                    .map(|(label, remove)| {
                        view! {
                            <button
                                type="button"
                                class="button ghost remove"
                                title=label.clone()
                                aria-label=label
                                on:click=move |_| remove.run(())
                            >
                                "×"
                            </button>
                        }
                    })}
            </li>
        }
    };
    view! { <ul class="entries">{entries.into_iter().map(row).collect_view()}</ul> }
}

/// Lets the user pick an organ definition for the library. The server tells
/// all clients to fetch the list again.
#[component]
pub fn AddOrganButton() -> impl IntoView {
    let add = Callback::new(|path: String| {
        let added = tf("config_added_organ_fmt", &[("path", &path)]);
        let request = api::post(
            "/config/library/add-organ",
            json!({ "path": path, "name": null }),
        );
        attempt_spawn(request, "err_update_fmt", Some(added));
    });
    let browse = move |_| {
        open_dialog(Dialog::Files {
            title: t("file_browser_title_organ"),
            extensions: ORGAN_EXTENSIONS,
            on_pick: add,
        })
    };
    view! {
        <button type="button" class="button outline" on:click=browse>
            {t("config_btn_add_organ")}
        </button>
    }
}

#[component]
fn OrgansSection() -> impl IntoView {
    let organs = store().organs;
    // The desktop window can change the list without telling.
    refresh(Resource::Organs);
    let entries = move |all: Vec<api::OrganEntry>| {
        all.into_iter()
            .map(|organ| {
                let api::OrganEntry {
                    name,
                    path,
                    is_current,
                } = organ;
                let select = {
                    let (name, path) = (name.clone(), path.clone());
                    move |_| {
                        if is_current {
                            toast(tf("organ_already_loaded_fmt", &[("name", &name)]));
                            return;
                        }
                        let (name, path) = (name.clone(), path.clone());
                        open_dialog(Dialog::Confirm {
                            question: tf("organ_load_confirm_fmt", &[("name", &name)]),
                            confirm: t("preset_action_load"),
                            on_confirm: Callback::new(move |_| {
                                let loading = tf("organ_loading_fmt", &[("name", &name)]);
                                let request = api::post("/organs/load", json!({ "path": path }));
                                attempt_spawn(request, "err_load_fmt", Some(loading));
                            }),
                        });
                    }
                };
                Entry {
                    name,
                    detail: path,
                    badge: is_current.then(|| t("organ_badge_current")),
                    on_select: Callback::new(select),
                    removal: None,
                }
            })
            .collect::<Vec<_>>()
    };
    view! {
        <SectionHead title=t("tab_organs") hint=t("organs_hint")>
            <AddOrganButton />
        </SectionHead>
        {move || match organs.get() {
            None => ().into_any(),
            Some(all) if all.is_empty() => view! { <p class="muted">{t("organs_none")}</p> }.into_any(),
            Some(all) => entry_list(entries(all)).into_any(),
        }}
    }
}
