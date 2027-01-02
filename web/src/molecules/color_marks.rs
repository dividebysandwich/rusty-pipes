use leptos::prelude::*;

/// The colors of the keyboards that something belongs to.
#[component]
pub fn ColorMarks(colors: Vec<&'static str>) -> impl IntoView {
    let mark =
        |color| view! { <span class="size-3 rounded-xs" style:background-color=color></span> };
    view! { <span class="mt-1.5 flex flex-none gap-1 self-start">{colors.into_iter().map(mark).collect_view()}</span> }
}
