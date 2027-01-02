use crate::atoms::button::{Button, Size, Variant};
use crate::molecules::entry_list::{Entry, entry_list};
use crate::molecules::section_head::SectionHead;
use crate::organisms::add_organ_button::AddOrganButton;
use crate::shared::api;
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{Dialog, attempt, attempt_spawn, open_dialog, store, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use std::sync::Arc;

fn select_organ(path: String, name: String) {
    let selected = path.clone();
    store().config.update(|config| {
        if let Some(config) = config {
            config.settings.organ_file = Some(selected);
        }
    });
    spawn_local(async move {
        let done = tf("config_selected_fmt", &[("name", &name)]);
        let request = api::post("/config/organ", json!({ "path": path }));
        if attempt(request, "err_selection_fmt", Some(done))
            .await
            .is_none()
        {
            refresh(Resource::Config);
        }
    });
}

fn remove_organ(path: String, name: String) {
    open_dialog(Dialog::Confirm {
        question: tf("config_remove_organ_confirm_fmt", &[("name", &name)]),
        details: None,
        confirm: t("config_btn_remove_organ"),
        on_confirm: Arc::new(move |()| {
            let removed = tf("config_removed_organ_fmt", &[("name", &name)]);
            let request = api::post("/config/library/remove-organ", json!({ "path": path }));
            attempt_spawn(request, "err_update_fmt", Some(removed));
        }),
    });
}

#[component]
pub fn SelectOrganSection() -> impl IntoView {
    let config = store().config;
    let library = Memo::new(move |_| {
        config
            .with(|c| {
                c.as_ref()
                    .map(|c| (c.organ_library.clone(), c.settings.organ_file.clone()))
            })
            .unwrap_or_default()
    });
    let has_organ = Memo::new(move |_| library.with(|(_, selected)| selected.is_some()));
    let entries = move || {
        let (organs, selected) = library.get();
        organs
            .into_iter()
            .map(|organ| {
                let is_selected = selected.as_deref() == Some(organ.path.as_str());
                let (path, name) = (organ.path.clone(), organ.name.clone());
                let (removed_path, removed_name) = (organ.path.clone(), organ.name.clone());
                Entry {
                    name: organ.name,
                    detail: organ.path,
                    badge: is_selected.then(|| t("config_organ_badge_selected")),
                    on_select: Callback::new(move |_| select_organ(path.clone(), name.clone())),
                    removal: Some((
                        t("config_btn_remove_organ"),
                        Callback::new(move |_| {
                            remove_organ(removed_path.clone(), removed_name.clone())
                        }),
                    )),
                }
            })
            .collect::<Vec<_>>()
    };
    let quit = |_| {
        open_dialog(Dialog::Confirm {
            question: t("config_quit_confirm"),
            details: None,
            confirm: t("config_btn_quit"),
            on_confirm: Arc::new(|()| {
                attempt_spawn(api::post_empty("/config/quit"), "err_quit_fmt", None)
            }),
        })
    };
    view! {
        <SectionHead title=t("config_select_organ_heading") hint=t("config_select_organ_hint")>
            <AddOrganButton />
        </SectionHead>
        {move || {
            let entries = entries();
            if entries.is_empty() {
                view! { <p class="text-muted-foreground">{t("config_organs_empty")}</p> }.into_any()
            } else {
                entry_list(entries).into_any()
            }
        }}
        <div class="mt-4 flex flex-wrap items-center gap-3 rounded-lg border bg-card p-4">
            <Button
                variant=Variant::Primary size=Size::Large
                disabled=move || !has_organ.get()
                on:click=|_| attempt_spawn(api::post_empty("/config/start"), "err_start_fmt", None)
            >
                {t("config_btn_start")}
            </Button>
            <Button variant=Variant::Outline size=Size::Large on:click=quit>
                {t("config_btn_quit")}
            </Button>
            <Show when=move || !has_organ.get()>
                <p class="text-sm text-muted-foreground">{t("config_warn_no_organ")}</p>
            </Show>
        </div>
    }
}
