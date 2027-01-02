use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::store::{Run, close_dialog, t};
use leptos::prelude::*;

pub fn confirm_dialog(
    question: String,
    details: Option<String>,
    confirm: String,
    on_confirm: Run,
) -> impl IntoView {
    let confirmed = move |_| {
        close_dialog();
        on_confirm(());
    };
    view! {
        <Modal title=question on_close=close()>
            {details.map(|details| view! { <p class="text-sm text-muted-foreground">{details}</p> })}
            <DialogActions>
                {cancel_button(t("modal_btn_cancel"))}
                <Button variant=Variant::Primary on:click=confirmed>
                    {confirm}
                </Button>
            </DialogActions>
        </Modal>
    }
}
