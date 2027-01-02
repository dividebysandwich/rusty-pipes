use leptos::prelude::*;

#[component]
pub fn Card(#[prop(into, optional)] title: String, children: Children) -> impl IntoView {
    view! {
        <section class="card">
            {(!title.is_empty()).then(|| view! { <h3>{title}</h3> })}
            {children()}
        </section>
    }
}
