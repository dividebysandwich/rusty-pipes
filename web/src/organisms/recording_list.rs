use crate::atoms::button::{Button, Size, Variant};
use crate::atoms::download_link::DownloadLink;
use crate::shared::api;
use crate::shared::api::{Recording, RecordingKind};
use crate::shared::connection::{Resource, refresh};
use crate::shared::format::{download_name, recording_details, recording_title};
use crate::shared::store::{Dialog, attempt, open_dialog, store, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::{Pencil, Play, Square, Trash};
use serde_json::json;
use std::sync::Arc;
use wasm_bindgen::{JsCast, JsValue};

fn title_of(recording: &Recording) -> String {
    recording_title(recording, &t("recording_untitled"))
}

/// Date and time as they are usual in the language of the page.
fn date_of(recording: &Recording) -> String {
    let date = js_sys::Date::new(&(recording.modified * 1000.0).into());
    let locale = store()
        .i18n
        .with(|i18n| i18n.as_ref().map(|i18n| i18n.locale.clone()));
    let options = js_sys::Object::new();
    for (key, value) in [("dateStyle", "medium"), ("timeStyle", "short")] {
        let _ = js_sys::Reflect::set(&options, &key.into(), &value.into());
    }
    let format = js_sys::Reflect::get(&date, &"toLocaleString".into());
    let text = format.and_then(|format| {
        let format: js_sys::Function = format.dyn_into()?;
        // It throws if it doesn't know the language, which can be "C" on a server
        let text = format.call2(&date, &locale.into(), &options);
        text.or_else(|_| format.call2(&date, &JsValue::UNDEFINED, &options))
    });
    text.ok()
        .and_then(|text| text.as_string())
        .unwrap_or_default()
}

fn ask_to_delete(recording: &Recording) {
    let url = api::recording_url(&recording.name);
    // Several can have the same title
    let name = format!("{}, {}", title_of(recording), date_of(recording));
    open_dialog(Dialog::Confirm {
        question: tf("recording_delete_confirm_fmt", &[("name", &name)]),
        details: None,
        confirm: t("recording_delete"),
        on_confirm: Arc::new(move |()| {
            let url = url.clone();
            spawn_local(async move {
                attempt(api::delete(url), "err_update_fmt", None).await;
                refresh(Resource::Recordings);
            });
        }),
    });
}

/// Plays a MIDI recording on the organ, or stops it.
fn play_on_organ(name: Option<String>) {
    spawn_local(async move {
        let request = match name {
            Some(name) => api::post("/midi-file", json!({ "recording": name, "play": true })),
            None => api::post("/midi-file/stop", json!({})),
        };
        attempt(request, "err_update_fmt", None).await;
        refresh(Resource::MidiFile);
    });
}

/// `heard` is the name of the recording that is played in the browser.
#[component]
fn RecordingRow(recording: Recording, heard: RwSignal<Option<String>>) -> impl IntoView {
    let name = StoredValue::new(recording.name.clone());
    let kind = recording.kind;
    // The row stays when its title changes, or it would stop playing
    let recording = Memo::new(move |old: Option<&Recording>| {
        let found = store().recordings.with(|recordings| {
            let mut recordings = recordings.iter().flatten();
            recordings
                .find(|r| name.with_value(|name| r.name == *name))
                .cloned()
        });
        found
            .or_else(|| old.cloned())
            .unwrap_or_else(|| recording.clone())
    });
    // The organ plays the keys, the browser plays the sound
    let is_heard = Memo::new(move |_| {
        name.with_value(|name| match kind {
            RecordingKind::Midi => store().midi_file.with(|file| {
                let file = file.as_ref();
                file.is_some_and(|file| file.is_playing && file.name == *name)
            }),
            RecordingKind::Audio => heard.with(|heard| heard.as_ref() == Some(name)),
        })
    });
    let toggle = move |_| {
        let is_heard = is_heard.get_untracked();
        match kind {
            RecordingKind::Midi => play_on_organ((!is_heard).then(|| name.get_value())),
            RecordingKind::Audio => heard.set((!is_heard).then(|| name.get_value())),
        }
    };
    let play_label = move || {
        t(if is_heard.get() {
            "player_stop"
        } else {
            "player_play"
        })
    };
    view! {
        <li class="flex flex-wrap items-center gap-x-3 gap-y-1 border-t py-3 first:border-t-0 first:pt-0 last:pb-0">
            <Button
                variant=Variant::Secondary
                size=Size::Icon
                attr:aria-label=play_label
                attr:title=play_label
                on:click=toggle
            >
                {move || if is_heard.get() { view! { <Square size=18 /> }.into_any() } else { view! { <Play size=18 /> }.into_any() }}
            </Button>
            <div class="min-w-44 flex-1">
                <p class="font-semibold wrap-anywhere">{move || recording.with(title_of)}</p>
                <p class="text-sm text-muted-foreground">{move || recording.with(date_of)}</p>
                <p class="text-sm wrap-anywhere text-muted-foreground">{move || recording.with(recording_details)}</p>
            </div>
            <div class="ml-auto flex gap-1">
                <Button
                    variant=Variant::Ghost
                    size=Size::Icon
                    attr:aria-label=t("recording_rename")
                    attr:title=t("recording_rename")
                    on:click=move |_| open_dialog(Dialog::RenameRecording(recording.get_untracked()))
                >
                    <Pencil size=18 />
                </Button>
                <DownloadLink
                    href=name.with_value(|name| api::recording_url(name))
                    file_name=Signal::derive(move || recording.with(download_name))
                    label=t("recording_download")
                />
                <Button
                    variant=Variant::Ghost
                    size=Size::Icon
                    class="hover:enabled:text-destructive-text"
                    attr:aria-label=t("recording_delete")
                    attr:title=t("recording_delete")
                    on:click=move |_| recording.with_untracked(ask_to_delete)
                >
                    <Trash size=18 />
                </Button>
            </div>
            <Show when=move || kind == RecordingKind::Audio && is_heard.get()>
                <audio
                    class="mt-2 w-full"
                    controls
                    autoplay
                    src=name.with_value(|name| api::recording_url(name))
                    on:ended=move |_| heard.set(None)
                />
            </Show>
        </li>
    }
}

#[component]
pub fn RecordingList() -> impl IntoView {
    let recordings = store().recordings;
    let heard = RwSignal::new(None::<String>);
    // Files can also be copied into the folder
    refresh(Resource::Recordings);
    let is_empty = Memo::new(move |_| recordings.with(|r| r.as_ref().map(Vec::is_empty)));
    view! {
        {move || {
            (is_empty.get() == Some(true)).then(|| view! { <p class="text-muted-foreground">{t("recordings_none")}</p> })
        }}
        <ul>
            <For each=move || recordings.get().unwrap_or_default() key=|r| r.name.clone() let:recording>
                <RecordingRow recording=recording heard=heard />
            </For>
        </ul>
    }
}
