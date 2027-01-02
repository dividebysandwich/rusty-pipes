use crate::shared::store::{Status, store, t};
use leptos::prelude::*;

#[component]
pub fn StatusDot() -> impl IntoView {
    let status = store().status;
    let label = move || match status.get() {
        Status::Connected => t("status_connected"),
        Status::Connecting | Status::Reconnecting => t("status_connecting"),
    };
    let look = move || match status.get() {
        Status::Connected => "bg-success shadow-[0_0_6px] shadow-success/50",
        Status::Connecting => "animate-blink bg-warning",
        Status::Reconnecting => "animate-blink bg-destructive",
    };
    view! {
       <output
           class=move || format!("size-2.5 flex-none rounded-full {}", look())
           title=label
           aria-label=label
       ></output>
    }
}
