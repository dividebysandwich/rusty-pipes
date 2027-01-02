use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::close;
use crate::molecules::name_form::NameForm;
use crate::shared::store::Run;
use leptos::prelude::*;

/// Asks for a name, or for a number from 0 to `max_number`. `on_save` closes the dialog.
#[component]
pub fn NameDialog(
    title: String,
    description: String,
    name: String,
    max_number: Option<u8>,
    on_save: Run<String>,
) -> impl IntoView {
    view! {
        <Modal title=title.clone() on_close=close()>
            <p class="text-sm text-muted-foreground">{description}</p>
            <NameForm name=name label=title.clone() placeholder=title max_length=100 max_number=max_number on_save=Callback::new(move |name| on_save(name)) />
        </Modal>
    }
}
