use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::store::{Action, ActionKind, close_dialog, t};
use leptos::prelude::*;

pub fn action_dialog(
    title: String,
    description: Option<String>,
    actions: Vec<Action>,
) -> impl IntoView {
    let button = |action: Action| {
        let variant = match action.kind {
            ActionKind::Primary => Variant::Primary,
            ActionKind::Plain => Variant::Secondary,
            ActionKind::Destructive => Variant::Warning,
        };
        let run = move |_| {
            // It may open the next dialog.
            close_dialog();
            action.run.run(());
        };
        view! {
            <Button variant=variant disabled=action.disabled on:click=run>
                {action.label}
            </Button>
        }
    };
    view! {
        <Modal title=title on_close=close()>
            {description.map(|description| view! { <p class="text-muted-foreground">{description}</p> })}
            <DialogActions stacked=true>
                {actions.into_iter().map(button).collect_view()} {cancel_button(t("modal_btn_cancel"))}
            </DialogActions>
        </Modal>
    }
}
