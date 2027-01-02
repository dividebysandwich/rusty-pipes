use crate::shared::api;
use crate::shared::api::{CombinationButton, CombinationItem};
use crate::shared::connection::{Resource, refresh, start_learning};
use crate::shared::store::{Action, ActionKind, Dialog, attempt, open_dialog, store, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

/// Sends a change and shows the combinations as they are afterwards.
pub fn change(request: impl Future<Output = Result<(), String>> + 'static) {
    spawn_local(async move {
        attempt(request, "err_update_fmt", None).await;
        refresh(Resource::Combinations);
    });
}

/// What can be done with a button apart from pressing it. `saved` is the combination on it.
pub fn open_combination_menu(
    button: CombinationButton,
    label: String,
    saved: Option<CombinationItem>,
) {
    let combinations = store().combinations;
    let event = combinations.with_untracked(|all| all.as_ref()?.find_event(button));
    let mut actions = Vec::new();
    if let Some(saved) = saved.clone() {
        actions.push(Action::new(t("recording_rename"), move || {
            open_dialog(Dialog::RenameCombination(saved.clone()))
        }));
    }
    actions.push(Action::new(t("console_learn_trigger"), move || {
        start_learning(json!({ "target": "combination", "button": button }))
    }));
    if event.is_some() {
        let clear = move || change(api::post("/midi-bindings/combination/clear", json!(button)));
        actions.push(Action::new(t("console_learn_clear"), clear).kind(ActionKind::Destructive));
    }
    if let Some(CombinationItem { number, .. }) = saved {
        let delete = move || change(api::delete(format!("/combinations/{number}")));
        actions.push(Action::new(t("combination_delete"), delete).kind(ActionKind::Destructive));
    }
    open_dialog(Dialog::Actions {
        title: label,
        description: event.map(|event| format!("MIDI: {event}")),
        actions,
    });
}
