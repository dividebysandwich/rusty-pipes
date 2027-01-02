use leptos::prelude::*;

/// The buttons at the end of a dialog.
#[component]
pub fn DialogActions(children: Children) -> impl IntoView {
    view! { <div class="mt-1 flex flex-wrap justify-end gap-2">{children()}</div> }
}
