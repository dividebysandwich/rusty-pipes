use crate::atoms::tile::{Look, Tile};
use crate::molecules::section_head::SectionHead;
use crate::shared::api;
use crate::shared::api::Tremulant;
use crate::shared::connection::{Resource, refresh, start_learning};
use crate::shared::store::{
    Action, ActionKind, Dialog, attempt, attempt_spawn, open_dialog, store, t, tf,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

fn set_tremulant(id: String, active: bool) {
    store().tremulants.update(|tremulants| {
        if let Some(tremulant) = tremulants
            .iter_mut()
            .flatten()
            .find(|tremulant| tremulant.id == id)
        {
            tremulant.active = active;
        }
    });
    spawn_local(async move {
        let request = api::post(
            format!("/tremulants/{}", api::encode(&id)),
            json!({ "active": active }),
        );
        if attempt(request, "err_tremulant_fmt", None).await.is_none() {
            refresh(Resource::Tremulants);
        }
    });
}

fn tremulant_name(tremulant: &Tremulant) -> String {
    if tremulant.name.is_empty() {
        tremulant.id.clone()
    } else {
        tremulant.name.clone()
    }
}

fn open_tremulant_actions(tremulant: Tremulant) {
    let name = tremulant_name(&tremulant);
    let id = tremulant.id;
    let learn = {
        let id = id.clone();
        move |is_enable: bool| {
            start_learning(
                json!({ "target": "tremulant", "tremulant_id": id, "is_enable": is_enable }),
            )
        }
    };
    let learn_off = learn.clone();
    let cleared = tf("toast_cleared_tremulant_fmt", &[("name", &name)]);
    let actions = vec![
        Action::new(t("trem_action_learn_enable"), move || learn(true)),
        Action::new(t("trem_action_learn_disable"), move || learn_off(false)),
        Action::new(t("trem_action_clear"), move || {
            let path = format!("/midi-bindings/tremulant/{}", api::encode(&id));
            attempt_spawn(api::delete(path), "err_clear_fmt", Some(cleared.clone()))
        })
        .kind(ActionKind::Destructive),
    ];
    open_dialog(Dialog::Actions {
        title: name,
        description: None,
        actions,
    });
}

#[component]
pub fn TremulantsSection() -> impl IntoView {
    let tremulants = store().tremulants;
    // None until they are known.
    let count = Memo::new(move |_| tremulants.with(|all| all.as_ref().map(Vec::len)));
    let tile = move |place: usize| {
        let tremulant = Memo::new(move |_| {
            tremulants.with(|all| all.as_ref().and_then(|all| all.get(place).cloned()))
        });
        let tap = move |_| {
            if let Some(tremulant) = tremulant.get_untracked() {
                set_tremulant(tremulant.id, !tremulant.active);
            }
        };
        let long = move |_| {
            if let Some(tremulant) = tremulant.get_untracked() {
                open_tremulant_actions(tremulant);
            }
        };
        let is_active =
            Signal::derive(move || tremulant.with(|t| t.as_ref().is_some_and(|t| t.active)));
        view! {
            <Tile look=Look::Large active=is_active on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
                {move || tremulant.with(|t| t.as_ref().map(tremulant_name))}
            </Tile>
        }
    };
    view! {
        <SectionHead title=t("tab_tremulants") hint=t("tremulants_hint") />
        {move || match count.get() {
            Some(0) => view! { <p class="text-muted-foreground">{t("no_tremulants")}</p> }.into_any(),
            count => view! { <div class="grid grid-cols-2 gap-2.5 sm:grid-cols-[repeat(auto-fill,minmax(180px,1fr))]">{(0..count.unwrap_or(0)).map(tile).collect_view()}</div> }
                .into_any(),
        }}
    }
}
