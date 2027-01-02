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
    on_save: Callback<String>,
) -> impl IntoView {
    let name = RwSignal::new(name);
    let input = NodeRef::<html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = input.get() {
            let _ = input.focus();
        }
    });
    let is_refused = move || !can_be_empty && name.with(|name| name.trim().is_empty());
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if !is_refused() {
            on_save.run(name.get_untracked().trim().to_string());
        }
    };
    view! {
        <form class="contents" on:submit=save>
            <input
                type="text"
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
