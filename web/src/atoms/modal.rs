use leptos::prelude::*;
use leptos::{ev, html};

/// A dialog above the page. Without `on_close` it can't be closed by the user.
#[component]
pub fn Modal(
    #[prop(optional)] wide: bool,
    #[prop(optional)] on_close: Option<Callback<()>>,
    children: Children,
) -> impl IntoView {
    let backdrop = NodeRef::<html::Div>::new();
    // A click only closes the dialog if it began next to it: the one that
    // ends the touch which opened the dialog doesn't.
    let began_outside = StoredValue::new(false);
    let is_backdrop = move |target: Option<web_sys::EventTarget>| {
        backdrop
            .get_untracked()
            .is_some_and(|backdrop| target.is_some_and(|target| target == ****backdrop))
    };
    if let Some(on_close) = on_close {
        let listener = window_event_listener(ev::keydown, move |event| {
            if event.key() == "Escape" {
                on_close.run(());
            }
        });
        on_cleanup(move || listener.remove());
    }
    view! {
        <div
            class="modal"
            node_ref=backdrop
            on:pointerdown=move |event| began_outside.set_value(is_backdrop(event.target()))
            on:click=move |event| {
                let closes = began_outside.get_value() && is_backdrop(event.target());
                began_outside.set_value(false);
                if let Some(on_close) = on_close.filter(|_| closes) {
                    on_close.run(());
                }
            }
        >
            <div class="modal-card" class:wide=wide role="dialog" aria-modal="true">
                {children()}
            </div>
        </div>
    }
}
