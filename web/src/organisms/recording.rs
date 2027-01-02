use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::molecules::section_head::SectionHead;
use crate::organisms::recording_list::RecordingList;
use crate::shared::api;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, store, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

/// Value and text. The rate of OGG files is an average.
const FORMATS: [(&str, &str); 3] = [
    ("wav", "WAV (32 bit)"),
    ("flac", "FLAC (24 bit)"),
    ("ogg", "OGG (190 kbit/s)"),
];

#[component]
fn FormatSelect() -> impl IntoView {
    let audio = store().audio;
    let format = Signal::derive(move || {
        audio.with(|audio| {
            audio
                .as_ref()
                .map(|a| a.recording_format.clone())
                .unwrap_or_default()
        })
    });
    let is_recording = Signal::derive(move || {
        audio.with(|audio| audio.as_ref().is_some_and(|a| a.is_recording_audio))
    });
    let choices = FORMATS.map(|(value, text)| (value.to_string(), text.to_string()));
    let choose = Callback::new(move |format: String| {
        audio.update(|audio| {
            if let Some(audio) = audio {
                audio.recording_format = format.clone();
            }
        });
        spawn_local(async move {
            let request = api::post("/record/format", json!({ "format": format }));
            if attempt(request, "err_update_fmt", None).await.is_none() {
                refresh(Resource::Audio);
            }
        });
    });
    view! {
        <label class="mt-3 flex items-center gap-3">
            <span>{t("rec_format")}</span>
            <SelectBox
                label=t("rec_format")
                class="flex-1"
                value=format
                choices=choices.to_vec()
                on_select=choose
                disabled=is_recording
            />
        </label>
        <p class="mt-2 text-sm text-muted-foreground">
            {move || tf("rec_audio_hint_fmt", &[("format", &format.get().to_uppercase())])}
        </p>
    }
}

#[component]
fn RecordButton(kind: &'static str, children: Children) -> impl IntoView {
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
        // The server tells when the file is complete
        let done = active.then(|| t(&format!("toast_rec_{kind}_started")));
        spawn_local(async move {
            let request = api::post(format!("/record/{kind}"), json!({ "active": active }));
            attempt(request, "err_recording_fmt", done).await;
            refresh(Resource::Audio);
        });
    };
    view! {
        <Card>
            <button
                type="button"
                class="min-h-16 w-full rounded-md border bg-secondary font-semibold tracking-wide transition hover:brightness-110 aria-pressed:border-destructive aria-pressed:bg-destructive aria-pressed:text-white"
                aria-pressed=move || is_recording.get().to_string()
                on:click=toggle
            >
                {move || t(&format!("rec_{kind}_{}", if is_recording.get() { "stop" } else { "start" }))}
            </button>
            {children()}
        </Card>
    }
}

#[component]
pub fn RecordingSection() -> impl IntoView {
    let is_known = Memo::new(move |_| store().audio.with(Option::is_some));
    view! {
        <SectionHead title=t("tab_recording") />
        <Show when=move || is_known.get()>
            <RecordButton kind="midi">
                <p class="mt-2 text-sm text-muted-foreground">{t("rec_midi_hint")}</p>
            </RecordButton>
            <RecordButton kind="audio">
                <FormatSelect />
            </RecordButton>
        </Show>
        <RecordingList />
    }
}
