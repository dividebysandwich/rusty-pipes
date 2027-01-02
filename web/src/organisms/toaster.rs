use crate::shared::store::store;
use leptos::prelude::*;

#[component]
pub fn Toaster() -> impl IntoView {
    let toasts = store().toasts;
    view! {
        <div class="pointer-events-none fixed bottom-[calc(1rem+env(safe-area-inset-bottom))] left-1/2 z-300 flex max-w-[90vw] -translate-x-1/2 flex-col items-center gap-1.5" aria-live="polite">
            <For each=move || toasts.get() key=|toast| toast.id let:toast>
                <div class="animate-rise rounded-md border bg-secondary px-3.5 py-2 text-sm shadow-lg" class=(["border-destructive", "text-destructive-text", "break-all"], toast.error)>
                    {toast.text}
                </div>
            </For>
        </div>
    }
}
