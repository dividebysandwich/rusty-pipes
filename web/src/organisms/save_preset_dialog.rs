use crate::atoms::FIELD;
use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::api;
use crate::shared::api::Preset;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, close_dialog, t, tf};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

#[component]
pub fn SavePresetDialog(preset: Preset) -> impl IntoView {
    let slot = preset.slot;
    let name = RwSignal::new(preset.name.unwrap_or_default());
    let input = NodeRef::<html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = input.get() {
            let _ = input.focus();
        }
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let name = name.get_untracked().trim().to_string();
        if name.is_empty() {
            return;
        }
        spawn_local(async move {
            let saved = tf("toast_saved_fmt", &[("name", &name)]);
            let request = api::post(format!("/presets/{slot}/save"), json!({ "name": name }));
            if attempt(request, "err_save_fmt", Some(saved))
                .await
                .is_some()
            {
                close_dialog();
                refresh(Resource::Presets);
            }
        });
    };
    view! {
        <Modal title=t("modal_save_preset_title") on_close=close()>
            <p class="text-muted-foreground">{format!("{} F{slot}", t("modal_save_preset_slot_label"))}</p>
            <form class="contents" on:submit=save>
                <input
                    type="text"
                    class=format!("{FIELD} w-full")
                    node_ref=input
                    maxlength="60"
                    placeholder=t("modal_save_preset_placeholder")
                    aria-label=t("modal_save_preset_placeholder")
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
                <DialogActions>
                    {cancel_button(t("modal_btn_cancel"))}
                    <Button variant=Variant::Primary submit=true disabled=move || name.with(|name| name.trim().is_empty())>
                        {t("modal_btn_save")}
                    </Button>
                </DialogActions>
            </form>
        </Modal>
    }
}
