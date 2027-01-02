use leptos::prelude::*;

/// The heading of a tab, with something to operate on its right.
#[component]
pub fn SectionHead(
    #[prop(into)] title: String,
    #[prop(into, optional)] hint: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="section-head">
            <div>
                <h2>{title}</h2>
                {(!hint.is_empty()).then(|| view! { <p class="muted">{hint}</p> })}
            </div>
            {children.map(|children| children())}
        </div>
    }
}
