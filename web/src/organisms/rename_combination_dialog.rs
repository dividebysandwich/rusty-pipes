use crate::atoms::modal::Modal;
use crate::molecules::cancel_button::close;
use crate::molecules::name_form::NameForm;
use crate::shared::api;
use crate::shared::api::CombinationItem;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, close_dialog, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

#[component]
pub fn RenameCombinationDialog(combination: CombinationItem) -> impl IntoView {
    let CombinationItem { number, name } = combination;
    let save = Callback::new(move |name: String| {
        spawn_local(async move {
            let request = api::put(format!("/combinations/{number}"), json!({ "name": name }));
            if attempt(request, "err_save_fmt", None).await.is_some() {
                close_dialog();
                refresh(Resource::Combinations);
            }
        });
    });
    view! {
        <Modal title=t("combination_name") on_close=close()>
            <p class="text-sm text-muted-foreground">{format!("{number:03}")}</p>
            <NameForm
                name=name
                label=t("combination_name")
                placeholder=t("combination_name")
                max_length=100
                can_be_empty=true
                on_save=save
            />
        </Modal>
    }
}
