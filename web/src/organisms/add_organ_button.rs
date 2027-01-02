use crate::atoms::button::{Button, Variant};
use crate::shared::api;
use crate::shared::store::{Dialog, attempt_spawn, open_dialog, t, tf};
use leptos::prelude::*;
use serde_json::json;

const ORGAN_EXTENSIONS: &str = "organ,orgue,Organ_Hauptwerk_xml,xml";

/// Lets the user pick an organ definition for the library. The server tells
/// all clients to fetch the list again.
#[component]
pub fn AddOrganButton() -> impl IntoView {
    let add = Callback::new(|path: String| {
        let added = tf("config_added_organ_fmt", &[("path", &path)]);
        let request = api::post(
            "/config/library/add-organ",
            json!({ "path": path, "name": null }),
        );
        attempt_spawn(request, "err_update_fmt", Some(added));
    });
    let browse = move |_| {
        open_dialog(Dialog::Files {
            title: t("file_browser_title_organ"),
            extensions: ORGAN_EXTENSIONS,
            on_pick: add,
        })
    };
    view! {
        <Button variant=Variant::Outline on:click=browse>
            {t("config_btn_add_organ")}
        </Button>
    }
}
