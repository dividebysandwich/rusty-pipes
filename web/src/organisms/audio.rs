use crate::atoms::card::Card;
use crate::atoms::slider::Slider;
use crate::molecules::section_head::SectionHead;
use crate::organisms::organ_settings::OrganSettings;
use crate::organisms::reverb_card::ReverbCard;
use crate::shared::api;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, store, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

#[component]
pub fn AudioSection() -> impl IntoView {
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
            <OrganSettings />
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
            <ReverbCard
                mix=value(|audio| audio.reverb_mix)
                set_mix=change(|audio, mix| audio.reverb_mix = mix, "/audio/reverbs/mix", "mix", "err_mix_fmt")
            />
        </Show>
    }
}
