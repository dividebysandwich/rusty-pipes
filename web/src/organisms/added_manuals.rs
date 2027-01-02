//! Manuals that the player adds to the organ: their name and their stops.

use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::atoms::tile::{Look, Tile};
use crate::molecules::cancel_button::{cancel_button, close};
use crate::molecules::dialog_actions::DialogActions;
use crate::organisms::edit_added::{EditAdded, change_added, edit_added_button};
use crate::shared::api;
use crate::shared::api::{Added, Manual};
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{Dialog, Run, attempt, open_dialog, store, t, tf};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::Plus;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;

fn path_of(id: &str) -> String {
    format!("/console/manuals/{id}")
}

pub fn open_stop_chooser(id: String) {
    open_dialog(Dialog::ChooseStops(id));
}

/// `count` is that of the manuals without the pedal.
pub fn add_manual_button(count: usize) -> impl IntoView {
    let save: Run<String> = Arc::new(|name: String| {
        spawn_local(async move {
            let request = api::post_for::<Added>("/console/manuals", json!({ "name": name }));
            if let Some(added) = attempt(request, "err_save_fmt", None).await {
                open_stop_chooser(added.id);
                refresh(Resource::Console);
                refresh(Resource::Combinations);
            }
        });
    });
    let add = move |_| {
        open_dialog(Dialog::Name {
            title: t("manual_add"),
            description: t("manual_add_hint"),
            name: tf("manual_name_fmt", &[("num", &(count + 1).to_string())]),
            label: None,
            max_number: None,
            on_save: save.clone(),
        })
    };
    view! {
        <Button variant=Variant::Ghost class="gap-1.5 text-sm text-muted-foreground" on:click=add>
            <Plus size=16 />
            {t("manual_add")}
        </Button>
    }
}

pub fn edit_manual_button(id: String, name: Signal<String>) -> impl IntoView {
    let added = EditAdded {
        path: path_of(&id),
        edit: t("manual_edit"),
        choose: t("stops_choose"),
        on_choose: Arc::new(move |()| open_stop_chooser(id.clone())),
        remove: t("manual_remove"),
        remove_hint: t("manual_remove_hint"),
    };
    edit_added_button(added, name)
}

/// The stops of the organ, of which the player picks those of the added manual.
#[component]
pub fn ChooseStopsDialog(id: String) -> impl IntoView {
    let wanted = id.clone();
    // It may take a moment until the page knows a manual that was just added
    let find = move || {
        store().console.with(|console| {
            let manuals = &console.as_ref()?.manuals;
            manuals.iter().find(|m| m.id == wanted).cloned()
        })
    };
    let manual = Memo::new(move |_| find());
    let title = move || manual.with(|m| m.as_ref().map(|m| m.name.clone()));
    let changed = RwSignal::new(None::<BTreeSet<usize>>);
    let picked = Memo::new(move |_| {
        changed.get().unwrap_or_else(|| {
            let picked = manual.with(|m| m.as_ref().map(|m| m.picked_stops.clone()));
            picked.into_iter().flatten().collect()
        })
    });
    let toggle = move |stop: usize| {
        let mut stops = picked.get_untracked();
        if !stops.remove(&stop) {
            stops.insert(stop);
        }
        changed.set(Some(stops));
    };
    let save = move |_| change_added(path_of(&id), json!({ "stops": picked.get_untracked() }));
    let division = move |manual: &Manual| {
        let mut stops: Vec<_> = manual.stops.iter().filter(|s| !s.is_key_noise).collect();
        stops.sort_by_key(|stop| stop.column.unwrap_or(u16::MAX));
        let tiles = stops.into_iter().map(|stop| {
            let index = stop.index;
            let flip = Callback::new(move |_| toggle(index));
            let name = stop.short_name.clone().unwrap_or_else(|| stop.name.clone());
            view! {
                <Tile
                    look=Look::Small
                    active=Signal::derive(move || picked.with(|picked| picked.contains(&index)))
                    title=stop.name.clone()
                    on_tap=flip
                    on_long=Some(flip)
                >
                    {name}
                </Tile>
            }
        });
        view! {
            <section>
                <h4 class="mb-2 text-sm font-semibold text-primary-text">{manual.short_name.clone()}</h4>
                <div class="grid grid-cols-2 gap-1.5 sm:grid-cols-3">{tiles.collect_view()}</div>
            </section>
        }
    };
    // Drawn once, so that the list stays where it was scrolled to
    let divisions = store().console.with_untracked(|console| {
        let manuals = console.iter().flat_map(|console| &console.manuals);
        let own = manuals.filter(|m| !m.is_added && !m.stops.is_empty());
        own.map(division).collect_view()
    });
    view! {
        <Modal title=t("stops_choose") width="max-w-3xl" on_close=close()>
            <p class="text-sm text-muted-foreground">{title}</p>
            <div class="-mr-3 flex min-h-0 flex-col gap-4 overflow-y-auto pr-3">{divisions}</div>
            <DialogActions>
                {cancel_button(t("modal_btn_cancel"))}
                <Button variant=Variant::Primary on:click=save>
                    {t("modal_btn_save")}
                </Button>
            </DialogActions>
        </Modal>
    }
}
