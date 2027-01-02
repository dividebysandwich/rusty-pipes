use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::store::{close_dialog, t};
use leptos::prelude::*;

pub fn confirm_dialog(
    question: String,
    confirm: String,
    on_confirm: Callback<()>,
) -> impl IntoView {
    let confirmed = move |_| {
        close_dialog();
        on_confirm.run(());
    };
    view! {
        <Modal title=question on_close=close()>
            <DialogActions>
                {cancel_button(t("modal_btn_cancel"))}
                <Button variant=Variant::Primary on:click=confirmed>
                    {confirm}
                </Button>
            </DialogActions>
        </Modal>
    }
}
