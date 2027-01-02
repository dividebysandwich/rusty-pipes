use leptos::prelude::*;

/// The name of an entry of a list, with more about it below.
#[component]
pub fn EntryText(name: String, detail: String, #[prop(optional)] dimmed: bool) -> impl IntoView {
    view! {
        <span class="min-w-0 flex-1" class:opacity-60=dimmed>
            <span class="block truncate font-semibold">{name}</span>
            <span class="block truncate text-sm text-muted-foreground">{detail}</span>
        </span>
    }
}
