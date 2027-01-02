use crate::organisms::record_button::RecordButton;
use crate::shared::api::RecordingKind;
use crate::shared::format::duration;
use crate::shared::store::{store, t};
use leptos::prelude::*;
use std::time::Duration;

/// For how long something is being recorded, with the buttons that stop it.
#[component]
pub fn RecordingBar() -> impl IntoView {
    let audio = store().audio;
    let since = store().recording_since;
    // By the clock, because timers stand still while the page isn't visible
    let now = RwSignal::new(js_sys::Date::now());
    let tick = move || now.set(js_sys::Date::now());
    if let Ok(timer) = set_interval_with_handle(tick, Duration::from_millis(500)) {
        on_cleanup(move || timer.clear());
    }
    let elapsed = move || {
        let since = since.get().unwrap_or(f64::MAX);
        duration(((now.get() - since) / 1000.0).max(0.0) as u32)
    };
    let running = Memo::new(move |_| {
        audio.with(|audio| {
            let audio = audio.as_ref();
            audio.map_or((false, false), |a| {
                (a.is_recording_midi, a.is_recording_audio)
            })
        })
    });
    view! {
        <div class="mx-auto flex w-full max-w-7xl flex-wrap items-center gap-x-4 gap-y-2">
            <span class="flex flex-1 items-center gap-2 text-sm">
                <span class="size-3 animate-blink rounded-full bg-destructive"></span>
                <span class="font-semibold tracking-wider">{t("recording_active")}</span>
                <span class="text-muted-foreground tabular-nums">{elapsed}</span>
            </span>
            <Show when=move || running.get().0>
                <RecordButton kind=RecordingKind::Midi class="min-h-9 text-sm" />
            </Show>
            <Show when=move || running.get().1>
                <RecordButton kind=RecordingKind::Audio class="min-h-9 text-sm" />
            </Show>
        </div>
    }
}
