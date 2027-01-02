use crate::atoms::tile::{Look, Tile};
use crate::molecules::section_head::SectionHead;
use crate::shared::api;
use crate::shared::api::Preset;
use crate::shared::connection::{Resource, refresh, start_learning};
use crate::shared::store::{
    Action, ActionKind, Dialog, attempt, attempt_spawn, open_dialog, store, t, tf,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

fn load_preset(preset: &Preset) {
    let name = preset
        .name
        .clone()
        .unwrap_or_else(|| format!("F{}", preset.slot));
    let path = format!("/presets/{}/load", preset.slot);
    spawn_local(async move {
        let loaded = tf("toast_loaded_fmt", &[("name", &name)]);
        if attempt(api::post_empty(path), "err_load_fmt", Some(loaded))
            .await
            .is_some()
        {
            refresh(Resource::Stops);
        }
    });
}

fn open_preset_actions(preset: Preset) {
    let slot = preset.slot;
    let title = match &preset.name {
        Some(name) => tf(
            "modal_preset_title_named_fmt",
            &[("num", &slot), ("name", name)],
        ),
        None => tf("modal_preset_title_fmt", &[("num", &slot)]),
    };
    let (to_load, to_save) = (preset.clone(), preset.clone());
    let actions = vec![
        Action::new(t("preset_action_load"), move || load_preset(&to_load))
            .kind(ActionKind::Primary)
            .disabled(!preset.occupied),
        Action::new(t("preset_action_save"), move || {
            open_dialog(Dialog::SavePreset(to_save.clone()))
        }),
        Action::new(t("preset_action_learn"), move || {
            start_learning(json!({ "target": "preset", "preset_slot": slot }))
        }),
        Action::new(t("preset_action_clear"), move || {
            attempt_spawn(
                api::delete(format!("/midi-bindings/preset/{slot}")),
                "err_clear_fmt",
                Some(tf("toast_cleared_preset_fmt", &[("num", &slot)])),
            )
        })
        .kind(ActionKind::Destructive),
    ];
    open_dialog(Dialog::Actions {
        title,
        description: None,
        actions,
    });
}

#[component]
pub fn PresetsSection() -> impl IntoView {
    let presets = store().presets;
    let count = Memo::new(move |_| presets.with(Vec::len));
    let tile = move |place: usize| {
        let preset = Memo::new(move |_| presets.with(|all| all.get(place).cloned()));
        let tap = move |_| {
            if let Some(preset) = preset.get_untracked() {
                if preset.occupied {
                    load_preset(&preset)
                } else {
                    open_preset_actions(preset)
                }
            }
        };
        let long = move |_| {
            if let Some(preset) = preset.get_untracked() {
                open_preset_actions(preset);
            }
        };
        let is_last =
            Signal::derive(move || preset.with(|p| p.as_ref().is_some_and(|p| p.is_last_loaded)));
        view! {
            <Tile look=Look::Large class="min-h-20" active=is_last on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
                <span class="block text-xs font-semibold tracking-wide opacity-70">{move || preset.with(|p| p.as_ref().map(|p| format!("F{}", p.slot)))}</span>
                <span class="block truncate" class=(["italic", "opacity-60"], move || preset.with(|p| p.as_ref().is_none_or(|p| !p.occupied)))>
                    {move || preset.with(|p| p.as_ref().and_then(|p| p.name.clone())).unwrap_or_else(|| t("preset_empty"))}
                </span>
            </Tile>
        }
    };
    view! {
        <SectionHead title=t("tab_presets") hint=t("presets_hint") />
        <div class="grid grid-cols-2 gap-2.5 sm:grid-cols-[repeat(auto-fill,minmax(150px,1fr))]">{move || (0..count.get()).map(tile).collect_view()}</div>
    }
}
