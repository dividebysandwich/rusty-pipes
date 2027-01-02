use crate::molecules::entry_list::{Entry, entry_list};
use crate::molecules::section_head::SectionHead;
use crate::organisms::add_organ_button::AddOrganButton;
use crate::shared::api;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{Dialog, attempt_spawn, open_dialog, store, t, tf, toast};
use leptos::prelude::*;
use serde_json::json;
use std::sync::Arc;

#[component]
pub fn OrgansSection() -> impl IntoView {
    let organs = store().organs;
    // The desktop window can change the list without telling.
    refresh(Resource::Organs);
    let entries = move |all: Vec<api::OrganEntry>| {
        all.into_iter()
            .map(|organ| {
                let api::OrganEntry {
                    name,
                    path,
                    is_current,
                } = organ;
                let select = {
                    let (name, path) = (name.clone(), path.clone());
                    move |_| {
                        if is_current {
                            toast(tf("organ_already_loaded_fmt", &[("name", &name)]));
                            return;
                        }
                        let (name, path) = (name.clone(), path.clone());
                        open_dialog(Dialog::Confirm {
                            question: tf("organ_load_confirm_fmt", &[("name", &name)]),
                            details: None,
                            confirm: t("preset_action_load"),
                            on_confirm: Arc::new(move |()| {
                                let loading = tf("organ_loading_fmt", &[("name", &name)]);
                                let request = api::post("/organs/load", json!({ "path": path }));
                                attempt_spawn(request, "err_load_fmt", Some(loading));
                            }),
                        });
                    }
                };
                Entry {
                    name,
                    detail: path,
                    badge: is_current.then(|| t("organ_badge_current")),
                    on_select: Callback::new(select),
                    removal: None,
                }
            })
            .collect::<Vec<_>>()
    };
    view! {
        <SectionHead title=t("tab_organs") hint=t("organs_hint")>
            <AddOrganButton />
        </SectionHead>
        {move || match organs.get() {
            None => ().into_any(),
            Some(all) if all.is_empty() => view! { <p class="text-muted-foreground">{t("organs_none")}</p> }.into_any(),
            Some(all) => entry_list(entries(all)).into_any(),
        }}
    }
}
