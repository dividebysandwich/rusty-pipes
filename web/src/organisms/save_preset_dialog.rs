use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::close;
use crate::molecules::name_form::NameForm;
use crate::shared::api;
use crate::shared::api::Preset;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, close_dialog, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

#[component]
pub fn SavePresetDialog(preset: Preset) -> impl IntoView {
    let slot = preset.slot;
    let save = Callback::new(move |name: String| {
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
    });
    view! {
        <Modal title=t("modal_save_preset_title") on_close=close()>
            <p class="text-muted-foreground">{format!("{} F{slot}", t("modal_save_preset_slot_label"))}</p>
            <NameForm
                name=preset.name.unwrap_or_default()
                label=t("modal_save_preset_placeholder")
                placeholder=t("modal_save_preset_placeholder")
                max_length=60
                on_save=save
            />
        </Modal>
    }
}
