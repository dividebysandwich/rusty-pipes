use crate::atoms::button::{Button, Variant};
use crate::molecules::entry_list::{ENTRY_MAIN, entry_frame};
use crate::molecules::entry_text::EntryText;
use crate::molecules::section_head::SectionHead;
use crate::shared::api;
use crate::shared::format::mapping_changes;
use crate::shared::store::{Dialog, attempt_spawn, open_dialog, store, t, tf};
use leptos::prelude::*;
use serde_json::json;

#[component]
pub fn MidiSection() -> impl IntoView {
    let config = store().config;
    let ports = Memo::new(move |_| {
        config
            .with(|config| {
                config.as_ref().map(|c| {
                    // Equal devices have the same name.
                    let device = |name: &str| {
                        c.settings
                            .midi_devices
                            .iter()
                            .find(|d| d.name == name)
                            .cloned()
                    };
                    c.system_midi_ports
                        .iter()
                        .map(|port| (port.name.clone(), device(&port.name)))
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default()
    });
    let rescan = |_| {
        attempt_spawn(
            api::post_empty("/config/midi/rescan"),
            "err_rescan_fmt",
            Some(t("config_midi_rescan_done")),
        )
    };
    let row = |(name, device): (String, Option<api::MidiDevice>)| {
        let is_enabled = device.as_ref().is_some_and(|d| d.enabled);
        let summary = device.as_ref().map(|device| {
            if device.mapping_mode == "Simple" {
                return tf(
                    "config_midi_summary_simple_fmt",
                    &[("num", &(device.simple_target_channel + 1))],
                );
            }
            match mapping_changes(device) {
                changes if changes.is_empty() => t("config_midi_summary_complex_default"),
                changes => tf("config_midi_summary_complex_fmt", &[("notes", &changes)]),
            }
        });
        let (enabled_name, mapped_name) = (name.clone(), name.clone());
        let enable = move |event| {
            let body = json!({ "name": enabled_name, "enabled": event_target_checked(&event) });
            attempt_spawn(api::update_midi_device(body), "err_update_fmt", None);
        };
        view! {
            <li class=entry_frame(false)>
                <label class=format!("{ENTRY_MAIN} cursor-pointer")>
                    <input type="checkbox" prop:checked=is_enabled on:change=enable />
                    <EntryText name=name detail=summary.unwrap_or_default() dimmed=!is_enabled />
                </label>
                <Button
                    variant=Variant::Outline
                    class="mr-2"
                    disabled=device.is_none()
                    on:click=move |_| open_dialog(Dialog::Mapping(mapped_name.clone()))
                >
                    {t("config_midi_map_button")}
                </Button>
            </li>
        }
    };
    view! {
        <SectionHead title=t("config_midi_heading") hint=t("config_midi_hint")>
            <Button variant=Variant::Outline on:click=rescan>
                {t("config_btn_rescan")}
            </Button>
        </SectionHead>
        {move || {
            let ports = ports.get();
            if ports.is_empty() {
                view! { <p class="text-muted-foreground">{t("config_midi_none")}</p> }.into_any()
            } else {
                view! { <ul class="flex flex-col gap-2">{ports.into_iter().map(row).collect_view()}</ul> }.into_any()
            }
        }}
    }
}
