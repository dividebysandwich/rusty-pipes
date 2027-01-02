use leptos::prelude::*;

/// A group of tiles under a small heading.
#[component]
pub fn TileGroup(#[prop(into)] title: String, children: Children) -> impl IntoView {
    view! {
        <div class="tile-group">
            <h4>{title}</h4>
            <div class="tiles">{children()}</div>
        </div>
    }
}
