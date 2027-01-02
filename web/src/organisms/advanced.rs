use crate::atoms::card::Card;
use crate::atoms::checkbox::Checkbox;
use crate::atoms::number_field::NumberField;
use crate::atoms::select_box::SelectBox;
use crate::atoms::slider::Slider;
use crate::molecules::section_head::SectionHead;
use crate::shared::api::Settings;
use crate::shared::settings::{change_setting, setting};
use crate::shared::store::t;
use leptos::prelude::*;
use serde_json::json;

#[component]
pub fn AdvancedSection() -> impl IntoView {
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
            <div class="flex flex-wrap items-center gap-3">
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
                <span class="text-sm text-muted-foreground">{t("config_buffer_hint")}</span>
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
            <p class="mt-2 text-sm text-muted-foreground">{t("config_max_ram_hint")}</p>
        </Card>
        <Card title=t("config_options_heading")>
            <div class="flex flex-col gap-3">
                {option(t("config_chk_precache"), precache, "precache", |s, on| s.precache = on)}
                <Checkbox
                    label=t("config_chk_compress")
                    class="ml-7"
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
                    class="ml-7 flex w-fit items-center gap-3 has-disabled:opacity-50"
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
