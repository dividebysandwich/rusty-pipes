use crate::shared::api;
use crate::shared::api::{CombinationButton, CombinationItem, Control};
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{Action, ActionKind, Dialog, attempt, open_dialog, t};
use leptos::task::spawn_local;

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
    let mut actions = Vec::new();
    if let Some(saved) = saved {
        let number = saved.number;
        actions.push(Action::new(t("recording_rename"), move || {
            open_dialog(Dialog::RenameCombination(saved.clone()))
        }));
        let delete = move || change(api::delete(format!("/combinations/{number}")));
        actions.push(Action::new(t("combination_delete"), delete).kind(ActionKind::Destructive));
    }
    open_dialog(Dialog::Control {
        control: Control::Button { button },
        title: label,
        description: None,
        actions,
    });
}
