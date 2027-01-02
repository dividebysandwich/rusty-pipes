use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::molecules::section_head::SectionHead;
use crate::organisms::midi_file_card::MidiFileCard;
use crate::organisms::record_button::RecordButton;
use crate::organisms::recording_list::RecordingList;
use crate::shared::api;
use crate::shared::api::RecordingKind;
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
        <SelectBox
            label=t("rec_format")
            class="min-h-11"
            value=format
            choices=choices.to_vec()
            on_select=choose
            disabled=is_recording
        />
    }
}

#[component]
pub fn RecordingSection() -> impl IntoView {
    let is_known = Memo::new(move |_| store().audio.with(Option::is_some));
    let format = Memo::new(move |_| {
        store().audio.with(|audio| {
            let format = audio.as_ref().map(|a| a.recording_format.to_uppercase());
            format.unwrap_or_default()
        })
    });
    view! {
        <SectionHead title=t("tab_recording") />
        <MidiFileCard />
        <Card title=t("recordings_title")>
            <Show when=move || is_known.get()>
                <div class="mb-4 grid gap-4 border-b pb-4 sm:grid-cols-2">
                    <div>
                        <RecordButton kind=RecordingKind::Midi class="min-h-11 w-full" />
                        <p class="mt-2 text-sm text-muted-foreground">{t("rec_midi_hint")}</p>
                    </div>
                    <div>
                        <div class="flex flex-wrap items-center gap-2">
                            <RecordButton kind=RecordingKind::Audio class="min-h-11 flex-1" />
                            <FormatSelect />
                        </div>
                        <p class="mt-2 text-sm text-muted-foreground">
                            {move || tf("rec_audio_hint_fmt", &[("format", &format.get())])}
                        </p>
                    </div>
                </div>
            </Show>
            <RecordingList />
        </Card>
    }
}
