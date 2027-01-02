use crate::atoms::FIELD;
use leptos::prelude::*;

/// A selection list. `choices` are pairs of value and text.
#[component]
pub fn SelectBox(
    #[prop(into)] label: String,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] choices: Signal<Vec<(String, String)>>,
    on_select: Callback<String>,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <select
            aria-label=label
            class=format!("{FIELD} {class}")
            disabled=move || disabled.get()
            on:change=move |event| on_select.run(event_target_value(&event))
        >
            {move || {
                choices
                    .get()
                    .into_iter()
                    .map(|(choice, text)| {
                        let is_selected = {
                            let choice = choice.clone();
                            move || value.get() == choice
                        };
                        view! {
                            <option value=choice prop:selected=is_selected>
                                {text}
                            </option>
                        }
                    })
                    .collect_view()
            }}
        </select>
    }
}
