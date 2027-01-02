use crate::atoms::modal::Modal;
use crate::shared::connection::cancel_learning;
use crate::shared::store::{LearnPhase, store, t};
use leptos::prelude::*;

/// Shown while the server waits for a MIDI event for something of this page.
#[component]
pub fn LearnDialog() -> impl IntoView {
    let learning = store().learning;
    move || {
        learning.get().map(|learn| {
            let (class, status) = match learn.phase {
                LearnPhase::Waiting => ("pulse waiting", t("learn_waiting")),
                LearnPhase::Captured => ("pulse captured", t("learn_done")),
                LearnPhase::TimedOut => ("pulse timed-out", t("learn_timed_out")),
            };
            view! {
                <Modal on_close=Callback::new(|_| cancel_learning())>
                    <h3>{t("modal_learn_title")}</h3>
                    <p class="muted">{learn.target}</p>
                    <output class="learn-indicator">
                        <span class=class></span>
                        {status}
                    </output>
                    {(!learn.event.is_empty()).then(|| view! { <p class="muted small">{learn.event}</p> })}
                    <div class="modal-actions">
                        <button type="button" class="button ghost" on:click=|_| cancel_learning()>
                            {t("modal_btn_cancel")}
                        </button>
                    </div>
                </Modal>
            }
        })
    }
}
