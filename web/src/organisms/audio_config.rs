use crate::atoms::button::{Button, Variant};
use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::atoms::slider::Slider;
use crate::molecules::section_head::SectionHead;
use crate::shared::api;
use crate::shared::format::file_name;
use crate::shared::settings::{change_setting, setting};
use crate::shared::store::{Dialog, attempt_spawn, open_dialog, t, tf};
use leptos::prelude::*;
use serde_json::json;

const REVERB_EXTENSIONS: &str = "wav,flac,mp3";

#[component]
pub fn AudioConfigSection() -> impl IntoView {
    let devices = setting(
        |c| {
            let mut choices = vec![(String::new(), t("config_audio_device_default"))];
            choices.extend(
                c.available_audio_devices
                    .iter()
                    .map(|name| (name.clone(), name.clone())),
            );
            choices
        },
        Vec::new(),
    );
    let rates = setting(
        |c| {
            c.available_sample_rates
                .iter()
                .map(|r| (r.to_string(), format!("{r} Hz")))
                .collect()
        },
        Vec::new(),
    );
    let output_counts = setting(
        |c| {
            let counts = c.available_output_counts.iter().map(u16::to_string);
            counts.map(|count| (count.clone(), count)).collect()
        },
        Vec::new(),
    );
    let reverbs = setting(
        |c| {
            let mut choices = vec![(String::new(), t("config_reverb_none"))];
            choices.extend(
                c.available_ir_files
                    .iter()
                    .map(|file| (file.path.clone(), file.name.clone())),
            );
            // A file from another folder isn't in the list.
            if let Some(chosen) = c
                .settings
                .ir_file
                .as_ref()
                .filter(|chosen| !choices.iter().any(|(path, _)| path == *chosen))
            {
                choices.push((chosen.clone(), file_name(chosen).to_string()));
            }
            choices
        },
        Vec::new(),
    );
    let set_device = Callback::new(|name: String| {
        let name = (!name.is_empty()).then_some(name);
        attempt_spawn(
            api::post("/config/audio-device", json!({ "name": name })),
            "err_audio_device_fmt",
            None,
        );
    });
    let set_rate = Callback::new(|rate: String| {
        let rate = rate.parse::<u32>().unwrap_or(0);
        attempt_spawn(
            api::post("/config/sample-rate", json!({ "rate": rate })),
            "err_sample_rate_fmt",
            None,
        );
    });
    let set_outputs = Callback::new(|count: String| {
        let count = count.parse::<u16>().unwrap_or(0);
        attempt_spawn(
            api::post("/config/outputs", json!({ "count": count })),
            "err_audio_device_fmt",
            None,
        );
    });
    let set_reverb = Callback::new(|path: String| {
        let path = (!path.is_empty()).then_some(path);
        attempt_spawn(
            api::post("/config/ir-file", json!({ "path": path })),
            "err_ir_file_fmt",
            None,
        );
    });
    let browse = move |_| {
        let pick = Callback::new(|path: String| {
            let selected = tf("config_ir_selected_fmt", &[("path", &path)]);
            attempt_spawn(
                api::post("/config/ir-file", json!({ "path": path })),
                "err_ir_file_fmt",
                Some(selected),
            );
        });
        open_dialog(Dialog::Files {
            title: t("file_browser_title_ir"),
            extensions: REVERB_EXTENSIONS,
            on_pick: pick,
        });
    };

    view! {
        <SectionHead title=t("config_tab_audio") />
        <Card title=t("config_audio_device_heading")>
            <SelectBox
                label=t("config_audio_device_heading")
                class="w-full"
                value=setting(|c| c.selected_audio_device_name.clone().unwrap_or_default(), String::new())
                choices=devices
                on_select=set_device
            />
        </Card>
        <Card title=t("config_sample_rate_heading")>
            <div class="flex flex-wrap items-center gap-3">
                <SelectBox
                    label=t("config_sample_rate_heading")
                    value=setting(|c| c.settings.sample_rate.to_string(), String::new())
                    choices=rates
                    on_select=set_rate
                />
                <span class="text-sm text-muted-foreground">{t("config_sample_rate_hint")}</span>
            </div>
        </Card>
        <Card title=t("config_outputs_heading")>
            <div class="flex flex-wrap items-center gap-3">
                <SelectBox
                    label=t("config_outputs_heading")
                    value=setting(|c| c.settings.output_channels.to_string(), String::new())
                    choices=output_counts
                    on_select=set_outputs
                />
                <span class="text-sm text-muted-foreground">{t("config_outputs_hint")}</span>
            </div>
        </Card>
        <Card title=t("config_reverb_heading")>
            <div class="flex items-center gap-3">
                <SelectBox
                    label=t("config_reverb_heading")
                    class="flex-1"
                    value=setting(|c| c.settings.ir_file.clone().unwrap_or_default(), String::new())
                    choices=reverbs
                    on_select=set_reverb
                />
                <Button variant=Variant::Outline on:click=browse>
                    {t("config_btn_browse")}
                </Button>
            </div>
            <div class="mt-3 flex items-center gap-3">
                <span>{t("audio_mix_label")}</span>
                <Slider
                    label=t("audio_mix_label")
                    value=setting(|c| c.settings.reverb_mix, 0.0)
                    min=0.0
                    max=1.0
                    step=0.01
                    decimals=2
                    on_commit=Callback::new(|mix: f64| {
                        change_setting(|s| s.reverb_mix = mix, "reverb_mix", json!(mix), "err_mix_fmt")
                    })
                />
            </div>
        </Card>
        <Card title=t("audio_master_gain")>
            <Slider
                label=t("audio_master_gain")
                value=setting(|c| c.settings.gain, 0.0)
                min=0.0
                max=1.0
                step=0.01
                decimals=2
                on_commit=Callback::new(|gain: f64| change_setting(|s| s.gain = gain, "gain", json!(gain), "err_gain_fmt"))
            />
        </Card>
        <Card title=t("audio_polyphony")>
            <Slider
                label=t("audio_polyphony")
                value=setting(|c| c.settings.polyphony as f64, 0.0)
                min=1.0
                max=2048.0
                step=1.0
                on_commit=Callback::new(|polyphony: f64| {
                    let polyphony = polyphony as u32;
                    change_setting(|s| s.polyphony = polyphony, "polyphony", json!(polyphony), "err_polyphony_fmt")
                })
            />
        </Card>
    }
}
