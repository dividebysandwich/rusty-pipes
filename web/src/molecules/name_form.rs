use crate::atoms::FIELD;
use crate::atoms::button::{Button, Variant};
use crate::molecules::cancel_button::cancel_button;
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::store::t;
use leptos::html;
use leptos::prelude::*;

/// The part of a dialog that asks for a name. `on_save` gets it without spaces around it.
#[component]
pub fn NameForm(
    name: String,
    #[prop(into)] label: String,
    #[prop(into)] placeholder: String,
    max_length: u32,
    #[prop(optional)] can_be_empty: bool,
    /// Asks for a whole number up to this one instead.
    #[prop(optional_no_strip)]
    max_number: Option<u8>,
    on_save: Callback<String>,
) -> impl IntoView {
    let name = RwSignal::new(name);
    let input = NodeRef::<html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = input.get() {
            let _ = input.focus();
        }
    });
    let is_refused = move || {
        name.with(|name| match max_number {
            Some(max) => !name.trim().parse().is_ok_and(|number: u8| number <= max),
            None => !can_be_empty && name.trim().is_empty(),
        })
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if !is_refused() {
            on_save.run(name.get_untracked().trim().to_string());
        }
    };
    view! {
        <form class="contents" on:submit=save>
            <input
                type=if max_number.is_some() { "number" } else { "text" }
                min=max_number.map(|_| 0)
                max=max_number
                class=format!("{FIELD} w-full")
                node_ref=input
                maxlength=max_length
                placeholder=placeholder
                aria-label=label
                prop:value=move || name.get()
                on:input=move |event| name.set(event_target_value(&event))
            />
            <DialogActions>
                {cancel_button(t("modal_btn_cancel"))}
                <Button variant=Variant::Primary submit=true disabled=Signal::derive(is_refused)>
                    {t("modal_btn_save")}
                </Button>
            </DialogActions>
        </form>
    }
}
