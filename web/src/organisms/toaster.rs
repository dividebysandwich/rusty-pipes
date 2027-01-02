use crate::shared::store::store;
use leptos::prelude::*;

#[component]
pub fn Toaster() -> impl IntoView {
    let toasts = store().toasts;
    view! {
        <div class="toasts" aria-live="polite">
            <For each=move || toasts.get() key=|toast| toast.id let:toast>
                <div class="toast" class:error=toast.error>
                    {toast.text}
                </div>
            </For>
        </div>
    }
}
