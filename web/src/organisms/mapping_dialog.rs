use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::atoms::select_box::SelectBox;
use crate::molecules::cancel_button::close;
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::api;
use crate::shared::store::{attempt, channel_choices, close_dialog, store, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

/// How the channels of a MIDI device are mapped.
#[component]
pub fn MappingDialog(name: String) -> impl IntoView {
    let config = store().config;
    let device = {
        let name = name.clone();
        Memo::new(move |_| {
            config.with(|config| {
                config.as_ref().and_then(|c| {
                    c.settings
                        .midi_devices
                        .iter()
                        .find(|d| d.name == name)
                        .cloned()
                })
            })
        })
    };
    let update = {
        let name = name.clone();
        move |field: &'static str, value: serde_json::Value| {
            let request = api::update_midi_device(json!({ "name": name, field: value }));
            spawn_local(async move {
                attempt(request, "err_update_fmt", None).await;
            });
        }
    };
    let is_simple =
        Memo::new(move |_| device.with(|d| d.as_ref().is_none_or(|d| d.mapping_mode == "Simple")));
    let mode = {
        let update = update.clone();
        move |value: &'static str, text: String| {
            let update = update.clone();
            view! {
                <label class="flex w-fit cursor-pointer items-center gap-2.5">
                    <input
                        type="radio"
                        name="midi-mapping-mode"
                        prop:checked=move || is_simple.get() == (value == "Simple")
                        on:change=move |_| update("mapping_mode", json!(value))
                    />
                    <span>{text}</span>
                </label>
            }
        }
    };
    let simple = {
        let update = update.clone();
        move || {
            let update = update.clone();
            view! {
                <label class="flex items-center gap-3">
                    <span>{t("midi_modal_target_label")}</span>
                    <SelectBox
                        label=t("midi_modal_target_label")
                        value=Signal::derive(move || {
                            device.with(|d| d.as_ref().map(|d| d.simple_target_channel.to_string())).unwrap_or_default()
                        })
                        choices=channel_choices()
                        on_select=Callback::new(move |channel: String| {
                            update("simple_target_channel", json!(channel.parse::<u8>().unwrap_or(0)))
                        })
                    />
                </label>
            }
        }
    };
    let complex = move || {
        let numbers: Vec<(String, String)> = (0..16)
            .map(|channel| (channel.to_string(), (channel + 1).to_string()))
            .collect();
        let row = |input: usize| {
            let label = tf("midi_modal_input_fmt", &[("num", &(input + 1))]);
            let update = update.clone();
            let select = Callback::new(move |channel: String| {
                let Some(mut mapping) =
                    device.with_untracked(|d| d.as_ref().map(|d| d.complex_mapping.clone()))
                else {
                    return;
                };
                if let Some(target) = mapping.get_mut(input) {
                    *target = channel.parse().unwrap_or(0);
                    update("complex_mapping", json!(mapping));
                }
            });
            view! {
                <div class="flex items-center justify-between gap-2 pr-2 text-sm">
                    <span class="text-muted-foreground">{label.clone()}</span>
                    <SelectBox
                        label=label
                        value=Signal::derive(move || {
                            device
                                .with(|d| d.as_ref().and_then(|d| d.complex_mapping.get(input).map(u8::to_string)))
                                .unwrap_or_default()
                        })
                        choices=numbers.clone()
                        on_select=select
                    />
                </div>
            }
        };
        view! {
            <p class="text-sm text-muted-foreground">{t("midi_modal_complex_hint")}</p>
            <div class="grid max-h-[50vh] gap-x-4 gap-y-2 overflow-y-auto sm:grid-cols-2">{(0..16).map(row).collect_view()}</div>
        }
    };
    view! {
        <Modal title=tf("midi_modal_title_fmt", &[("name", &name)]) width="max-w-140" on_close=close()>
            <div class="flex flex-wrap items-center gap-3">
                {mode("Simple", t("midi_modal_mode_simple"))} {mode("Complex", t("midi_modal_mode_complex"))}
            </div>
            {move || if is_simple.get() { simple().into_any() } else { complex().into_any() }}
            <DialogActions>
                <Button variant=Variant::Primary on:click=|_| close_dialog()>
                    {t("midi_modal_done")}
                </Button>
            </DialogActions>
        </Modal>
    }
}
