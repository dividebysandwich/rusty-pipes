use leptos::prelude::*;

/// Buttons to choose between a few things, with what they are about in front.
#[component]
pub fn Segments(#[prop(into, optional)] title: String, children: Children) -> impl IntoView {
    view! {
        <fieldset class="flex min-w-0 flex-wrap items-center gap-1">
            {(!title.is_empty())
                .then(|| view! { <legend class="float-left mr-1.5 text-sm text-muted-foreground">{title}</legend> })}
            {children()}
        </fieldset>
    }
}
