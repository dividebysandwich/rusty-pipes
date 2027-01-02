use crate::atoms::FIELD;
use leptos::prelude::*;

/// A number that is taken over when the field is left or Enter is pressed.
#[component]
pub fn NumberField(
    #[prop(into)] label: String,
    value: Signal<f64>,
    min: f64,
    max: f64,
    step: f64,
    on_commit: Callback<f64>,
) -> impl IntoView {
    let typed = RwSignal::new(None::<String>);
    let commit = move || {
        let chosen = typed
            .get_untracked()
            .and_then(|typed| typed.parse::<f64>().ok());
        typed.set(None);
        if let Some(chosen) =
            chosen.filter(|chosen| *chosen != value.get_untracked() && (min..=max).contains(chosen))
        {
            on_commit.run(chosen);
        }
    };
    view! {
        <input
            type="number"
            class=format!("{FIELD} w-32")
            aria-label=label
            min=min
            max=max
            step=step
            prop:value=move || typed.get().unwrap_or_else(|| value.get().to_string())
            on:input=move |event| typed.set(Some(event_target_value(&event)))
            on:blur=move |_| commit()
            on:keydown=move |event| {
                if event.key() == "Enter" {
                    commit();
                }
            }
        />
    }
}
