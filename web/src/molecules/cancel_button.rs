use crate::shared::store::close_dialog;
use leptos::prelude::*;

pub fn close() -> Callback<()> {
    Callback::new(|_| close_dialog())
}

pub fn cancel_button(text: String) -> impl IntoView {
    view! {
        <button type="button" class="button ghost" on:click=|_| close_dialog()>
            {text}
        </button>
    }
}
