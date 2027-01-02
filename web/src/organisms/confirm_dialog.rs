use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::{cancel_button, close};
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
        <Modal on_close=close()>
            <h3>{question}</h3>
            <div class="modal-actions">
                {cancel_button(t("modal_btn_cancel"))}
                <button type="button" class="button primary" on:click=confirmed>
                    {confirm}
                </button>
            </div>
        </Modal>
    }
}
