use crate::atoms::modal::Modal;
use crate::shared::store::{store, t};
use leptos::prelude::*;

/// Shown while an organ loads.
#[component]
pub fn LoadingDialog() -> impl IntoView {
    let loading = store().loading;
    let is_loading = Memo::new(move |_| loading.with(Option::is_some));
    let percent =
        move || loading.with(|loading| loading.as_ref().map_or(0.0, |(percent, _)| *percent));
    let message = move || {
        loading
            .with(|loading| {
                loading
                    .as_ref()
                    .map(|(_, message)| message.clone())
                    .filter(|m| !m.is_empty())
            })
            .unwrap_or("…".into())
    };
    view! {
        <Show when=move || is_loading.get()>
            <Modal>
                <h3>{t("toast_loading_organ")}</h3>
                <progress class="loading-bar" max="1" prop:value=percent></progress>
                <p class="muted small loading-message">{message}</p>
            </Modal>
        </Show>
    }
}
