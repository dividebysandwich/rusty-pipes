use crate::atoms::button::{Button, Variant};
use crate::shared::store::close_dialog;
use leptos::prelude::*;

pub fn close() -> Callback<()> {
    Callback::new(|_| close_dialog())
}

pub fn cancel_button(text: String) -> impl IntoView {
    view! {
        <Button variant=Variant::Ghost on:click=|_| close_dialog()>
            {text}
        </Button>
    }
}
