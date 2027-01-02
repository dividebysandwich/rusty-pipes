use crate::atoms::card::Card;
use crate::molecules::section_head::SectionHead;
use crate::shared::api;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, store, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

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
                class="min-h-16 w-full rounded-md border bg-secondary font-semibold tracking-wide transition hover:brightness-110 aria-pressed:border-destructive aria-pressed:bg-destructive aria-pressed:text-white"
                aria-pressed=move || is_recording.get().to_string()
                on:click=toggle
            >
                {move || t(&format!("rec_{kind}_{}", if is_recording.get() { "stop" } else { "start" }))}
            </button>
            <p class="mt-2 text-sm text-muted-foreground">{t(&format!("rec_{kind}_hint"))}</p>
        </Card>
    }
}

#[component]
pub fn RecordingSection() -> impl IntoView {
    let is_known = Memo::new(move |_| store().audio.with(Option::is_some));
    view! {
        <SectionHead title=t("tab_recording") />
        <Show when=move || is_known.get()>
            <RecordButton kind="midi" />
            <RecordButton kind="audio" />
        </Show>
    }
}
