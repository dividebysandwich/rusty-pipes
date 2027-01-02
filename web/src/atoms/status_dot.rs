use crate::shared::store::{Status, store, t};
use leptos::prelude::*;

#[component]
pub fn StatusDot() -> impl IntoView {
    let status = store().status;
    let label = move || match status.get() {
        Status::Connected => t("status_connected"),
        Status::Connecting | Status::Reconnecting => t("status_connecting"),
    };
    let class = move || match status.get() {
        Status::Connected => "status-dot connected",
        Status::Connecting => "status-dot connecting",
        Status::Reconnecting => "status-dot reconnecting",
    };
    view! { <output class=class title=label aria-label=label></output> }
}
