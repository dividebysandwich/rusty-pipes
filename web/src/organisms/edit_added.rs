//! What can be done with a manual or pedal that the player has added.

use crate::atoms::button::{Button, Size, Variant};
use crate::shared::api;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{
    Action, ActionKind, Dialog, Run, attempt, close_dialog, open_dialog, t,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::Pencil;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone)]
pub struct EditAdded {
    /// Where the server has it
    pub path: String,
    pub edit: String,
    /// What can be changed besides the name
    pub choose: String,
    pub on_choose: Run,
    pub remove: String,
    pub remove_hint: String,
}

/// Saves a change and closes the dialog that it was made in.
pub fn change_added(path: String, body: Value) {
    spawn_local(async move {
        let request = api::patch(path, body);
        if attempt(request, "err_save_fmt", None).await.is_some() {
            close_dialog();
        }
        refresh(Resource::Console);
    });
}

fn open_menu(added: EditAdded, name: String) {
    let EditAdded {
        path,
        choose,
        on_choose,
        remove,
        remove_hint,
        ..
    } = added;
    let choose = Action::new(choose, move || on_choose(()));
    let (renamed, old_name) = (path.clone(), name.clone());
    let rename = Action::new(t("recording_rename"), move || {
        let path = renamed.clone();
        open_dialog(Dialog::Name {
            title: t("recording_rename"),
            description: old_name.clone(),
            name: old_name.clone(),
            label: None,
            max_number: None,
            on_save: Arc::new(move |name: String| {
                change_added(path.clone(), json!({ "name": name }))
            }),
        })
    });
    let question = format!("{remove}: {name}");
    let confirm = remove.clone();
    let remove = Action::new(remove, move || {
        let path = path.clone();
        open_dialog(Dialog::Confirm {
            question: question.clone(),
            details: Some(remove_hint.clone()),
            confirm: confirm.clone(),
            on_confirm: Arc::new(move |()| {
                let path = path.clone();
                spawn_local(async move {
                    attempt(api::delete(path), "err_update_fmt", None).await;
                    refresh(Resource::Console);
                });
            }),
        })
    });
    open_dialog(Dialog::Menu {
        title: name,
        actions: vec![choose, rename, remove.kind(ActionKind::Destructive)],
    });
}

pub fn edit_button(label: String, on_press: impl Fn() + Send + Sync + 'static) -> impl IntoView {
    view! {
        <Button
            variant=Variant::Ghost
            size=Size::Icon
            attr:title=label.clone()
            attr:aria-label=label
            on:click=move |_| on_press()
        >
            <Pencil size=18 />
        </Button>
    }
}

pub fn edit_added_button(added: EditAdded, name: Signal<String>) -> impl IntoView {
    edit_button(added.edit.clone(), move || {
        open_menu(added.clone(), name.get_untracked())
    })
}
