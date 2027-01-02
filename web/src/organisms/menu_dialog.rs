use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::close;
use crate::shared::store::{Action, ActionKind, close_dialog, t};
use leptos::prelude::*;

/// Lets the user choose what to do.
#[component]
pub fn MenuDialog(title: String, actions: Vec<Action>) -> impl IntoView {
    let choice = |action: Action| {
        let variant = match action.kind {
            ActionKind::Plain => Variant::Secondary,
            ActionKind::Destructive => Variant::Warning,
        };
        let run = move |_| {
            // It may open the next dialog
            close_dialog();
            (action.run)(());
        };
        view! {
            <Button variant=variant on:click=run>
                {action.label}
            </Button>
        }
    };
    view! {
        <Modal title=title on_close=close()>
            <div class="flex flex-col gap-2">
                {actions.into_iter().map(choice).collect_view()}
                <Button variant=Variant::Ghost on:click=|_| close_dialog()>
                    {t("modal_btn_cancel")}
                </Button>
            </div>
        </Modal>
    }
}
