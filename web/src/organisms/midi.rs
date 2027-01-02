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
            <li class="entry midi" class:off=!is_enabled>
                <label class="check entry-main">
                    <input type="checkbox" prop:checked=is_enabled on:change=enable />
                    <span class="entry-text">
                        <span class="name">{name}</span>
                        <span class="detail">{summary}</span>
                    </span>
                </label>
                <button
                    type="button"
                    class="button outline"
                    disabled=device.is_none()
                    on:click=move |_| open_dialog(Dialog::Mapping(mapped_name.clone()))
                >
                    {t("config_midi_map_button")}
                </button>
            </li>
        }
    };
    view! {
        <SectionHead title=t("config_midi_heading") hint=t("config_midi_hint")>
            <button type="button" class="button outline" on:click=rescan>
                {t("config_btn_rescan")}
            </button>
        </SectionHead>
        {move || {
            let ports = ports.get();
            if ports.is_empty() {
                view! { <p class="muted">{t("config_midi_none")}</p> }.into_any()
            } else {
                view! { <ul class="entries">{ports.into_iter().map(row).collect_view()}</ul> }.into_any()
            }
        }}
    }
}
