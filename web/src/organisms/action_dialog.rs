use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::shared::store::{Action, ActionKind, close_dialog, t};
use leptos::prelude::*;

pub fn action_dialog(
    title: String,
    description: Option<String>,
    actions: Vec<Action>,
) -> impl IntoView {
    let button = |action: Action| {
        let class = match action.kind {
            ActionKind::Primary => "button primary",
            ActionKind::Plain => "button secondary",
            ActionKind::Destructive => "button warn",
        };
        let run = move |_| {
            // It may open the next dialog.
            close_dialog();
            action.run.run(());
        };
        view! {
            <button type="button" class=class disabled=action.disabled on:click=run>
                {action.label}
            </button>
        }
    };
    view! {
        <Modal on_close=close()>
            <h3>{title}</h3>
            {description.map(|description| view! { <p class="muted">{description}</p> })}
            <div class="modal-actions stack">
                {actions.into_iter().map(button).collect_view()} {cancel_button(t("modal_btn_cancel"))}
            </div>
        </Modal>
    }
}
