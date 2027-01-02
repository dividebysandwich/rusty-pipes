use crate::atoms::select_box::SelectBox;
use leptos::prelude::*;

/// A selection list that only shows an icon.
#[component]
pub fn IconSelect(
    #[prop(into)] label: String,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] choices: Signal<Vec<(String, String)>>,
    on_select: Callback<String>,
    children: Children,
) -> impl IntoView {
    let title = label.clone();
    view! {
        <div class="icon-select" title=title>
            {children()}
            <SelectBox label=label value=value choices=choices on_select=on_select />
        </div>
    }
}
