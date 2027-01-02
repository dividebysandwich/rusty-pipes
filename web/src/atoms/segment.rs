use leptos::prelude::*;

/// A choice between a few things, as buttons next to each other.
pub fn segment(
    text: String,
    is_chosen: Signal<bool>,
    is_disabled: Signal<bool>,
    choose: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="min-h-8 rounded-md bg-secondary px-3 text-sm font-medium disabled:opacity-50 aria-pressed:bg-primary aria-pressed:font-semibold aria-pressed:text-primary-foreground"
            aria-pressed=move || is_chosen.get().to_string()
            disabled=move || is_disabled.get()
            on:click=move |_| choose()
        >
            {text}
        </button>
    }
}
