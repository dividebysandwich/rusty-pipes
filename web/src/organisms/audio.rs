use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::atoms::slider::Slider;
use crate::molecules::section_head::SectionHead;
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
                <label class="flex items-center gap-3">
                    <span>{t("audio_ir_label")}</span>
                    <SelectBox
                        label=t("audio_ir_label")
                        class="flex-1"
                        value=reverb
                        choices=reverb_choices
                        on_select=select_reverb
                    />
                </label>
                <div class="mt-3 flex items-center gap-3">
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
