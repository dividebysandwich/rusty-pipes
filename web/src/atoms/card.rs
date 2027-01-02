use leptos::prelude::*;

#[component]
pub fn Card(#[prop(into, optional)] title: String, children: Children) -> impl IntoView {
    view! {
        <section class="mb-4 rounded-lg border bg-card p-4">
            {(!title.is_empty()).then(|| view! { <h3 class="mb-3 text-base font-semibold">{title}</h3> })}
            {children()}
        </section>
    }
}
