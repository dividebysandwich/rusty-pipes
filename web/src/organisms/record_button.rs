use crate::shared::api;
use crate::shared::api::RecordingKind;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, store, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::Square;
use serde_json::json;

/// Starts or stops a recording.
#[component]
pub fn RecordButton(kind: RecordingKind, #[prop(optional)] class: &'static str) -> impl IntoView {
    let audio = store().audio;
    let word = match kind {
        RecordingKind::Midi => "midi",
        RecordingKind::Audio => "audio",
    };
    let is_recording = Memo::new(move |_| {
        audio.with(|audio| {
            audio.as_ref().is_some_and(|audio| match kind {
                RecordingKind::Midi => audio.is_recording_midi,
                RecordingKind::Audio => audio.is_recording_audio,
            })
        })
    });
    let toggle = move |_| {
        let active = !is_recording.get_untracked();
        // The server tells when the file is complete
        let done = active.then(|| t(&format!("toast_rec_{word}_started")));
        spawn_local(async move {
            let request = api::post(format!("/record/{word}"), json!({ "active": active }));
            attempt(request, "err_recording_fmt", done).await;
            refresh(Resource::Audio);
        });
    };
    view! {
        <button
            type="button"
            class=format!(
                "inline-flex items-center justify-center gap-2 rounded-md border bg-secondary px-4 font-semibold transition hover:brightness-110 aria-pressed:border-destructive aria-pressed:bg-destructive aria-pressed:text-white {class}",
            )
            aria-pressed=move || is_recording.get().to_string()
            on:click=toggle
        >
            {move || {
                if is_recording.get() {
                    view! { <Square size=14 fill="currentColor" /> }.into_any()
                } else {
                    view! { <span class="size-3 flex-none rounded-full bg-destructive"></span> }.into_any()
                }
            }}
            {move || t(&format!("rec_{word}_{}", if is_recording.get() { "stop" } else { "start" }))}
        </button>
    }
}
