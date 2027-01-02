use leptos::prelude::*;

/// The buttons at the end of a dialog, one below the other if `stacked`.
#[component]
pub fn DialogActions(#[prop(optional)] stacked: bool, children: Children) -> impl IntoView {
    let direction = if stacked {
        "flex-col"
    } else {
        "flex-wrap justify-end"
    };
    view! { <div class=format!("mt-1 flex gap-2 {direction}")>{children()}</div> }
}
