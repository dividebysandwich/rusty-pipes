use leptos::prelude::*;

/// A checkbox with its text.
#[component]
pub fn Checkbox(
    #[prop(into)] label: String,
    #[prop(into)] checked: Signal<bool>,
    #[prop(into, optional)] disabled: Signal<bool>,
    #[prop(into, optional)] title: String,
    #[prop(into, optional)] class: String,
    on_change: Callback<bool>,
) -> impl IntoView {
    view! {
        <label class=format!("check {class}") title=title class:disabled=move || disabled.get()>
            <input
                type="checkbox"
                prop:checked=move || checked.get()
                disabled=move || disabled.get()
                on:change=move |event| on_change.run(event_target_checked(&event))
            />
            <span>{label}</span>
        </label>
    }
}
