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
    let look = "flex w-fit cursor-pointer items-center gap-2.5 has-disabled:cursor-default has-disabled:opacity-50";
    view! {
        <label class=format!("{look} {class}") title=title>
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
