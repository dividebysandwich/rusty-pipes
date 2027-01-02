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
        <div class="relative grid size-9 flex-none place-items-center rounded-md border border-input bg-input/30 focus-within:outline-2 focus-within:outline-primary/60 hover:border-primary" title=title>
            {children()}
            // The list itself lies invisibly above the icon and opens with a tap
            <SelectBox
                label=label
                class="absolute inset-0 w-full cursor-pointer opacity-0"
                value=value
                choices=choices
                on_select=on_select
            />
        </div>
    }
}
