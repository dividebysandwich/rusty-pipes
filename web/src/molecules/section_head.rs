use leptos::prelude::*;

/// The heading of a tab, with something to operate on its right.
#[component]
pub fn SectionHead(
    #[prop(into)] title: String,
    #[prop(into, optional)] hint: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="mt-1 mb-4 flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
            <div>
                <h2 class="text-xl font-semibold">{title}</h2>
                {(!hint.is_empty()).then(|| view! { <p class="text-sm text-muted-foreground">{hint}</p> })}
            </div>
            {children.map(|children| children())}
        </div>
    }
}
