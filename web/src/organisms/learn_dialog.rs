use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::connection::cancel_learning;
use crate::shared::store::{LearnPhase, store, t};
use leptos::prelude::*;

/// Shown while the server waits for a MIDI event for something of this page.
#[component]
pub fn LearnDialog() -> impl IntoView {
    let learning = store().learning;
    move || {
        learning.get().map(|learn| {
            let (look, status) = match learn.phase {
                LearnPhase::Waiting => ("animate-ring bg-primary", t("learn_waiting")),
                LearnPhase::Captured => ("bg-success", t("learn_done")),
                LearnPhase::TimedOut => ("bg-destructive", t("learn_timed_out")),
            };
            view! {
                <Modal title=t("modal_learn_title") on_close=Callback::new(|_| cancel_learning())>
                    <p class="text-muted-foreground">{learn.target}</p>
                    <output class="flex items-center gap-3">
                        <span class=format!("size-3 rounded-full {look}")></span>
                        {status}
                    </output>
                    {(!learn.event.is_empty()).then(|| view! { <p class="text-sm text-muted-foreground">{learn.event}</p> })}
                    <DialogActions>
                        <Button variant=Variant::Ghost on:click=|_| cancel_learning()>
                            {t("modal_btn_cancel")}
                        </Button>
                    </DialogActions>
                </Modal>
            }
        })
    }
}
