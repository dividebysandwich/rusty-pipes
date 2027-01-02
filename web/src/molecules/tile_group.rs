use leptos::prelude::*;

/// A group of tiles under a small heading.
#[component]
pub fn TileGroup(#[prop(into)] title: String, children: Children) -> impl IntoView {
    view! {
        <div>
            <h4 class="mb-1.5 text-xs font-semibold tracking-wider text-muted-foreground uppercase">{title}</h4>
            <div class="flex flex-wrap gap-1.5">{children()}</div>
        </div>
    }
}
