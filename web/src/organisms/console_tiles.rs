//! Tiles that operate the console.

use crate::atoms::tile::{Look, Tile};
use crate::shared::api::{Console, Control, Item, Tremulant};
use crate::shared::connection::operate;
use crate::shared::panel_logic::to_learnable;
use crate::shared::store::{open_control_dialog, store};
use leptos::prelude::*;
use serde_json::{Value, json};

/// Something of the console, found again whenever the console changes.
pub fn part<T: Clone + PartialEq + Send + Sync + 'static>(
    pick: impl Fn(&Console) -> Option<T> + Send + Sync + 'static,
) -> Memo<Option<T>> {
    let console = store().console;
    Memo::new(move |_| console.with(|console| console.as_ref().and_then(&pick)))
}

/// A tile of a stop, coupler, combination or switch. With a `kind` a MIDI
/// event can be learned for it. All looks but the small ones show the short name.
pub fn item_tile(
    look: Look,
    kind: Option<&'static str>,
    item: Memo<Option<Item>>,
    action: impl Fn(&Item) -> Value + Send + Sync + 'static,
) -> impl IntoView {
    let is_short = !matches!(look, Look::Small | Look::SmallCoupler);
    let tap = move |_| {
        if let Some(item) = item.get_untracked() {
            operate(vec![action(&item)]);
        }
    };
    let long = kind.map(|kind| {
        Callback::new(move |_| {
            if let Some(item) = item.get_untracked() {
                open_control_dialog(to_learnable(kind, &item));
            }
        })
    });
    let text = move || {
        item.with(|item| {
            item.as_ref().map(|item| {
                let short = item.short_name.as_ref().filter(|_| is_short);
                let name = short.unwrap_or(&item.name);
                match item.binding {
                    Some(_) => format!("{name} ♪"),
                    None => name.clone(),
                }
            })
        })
    };
    let title = Signal::derive(move || {
        item.with(|item| {
            let item = item.as_ref()?;
            match &item.binding {
                Some(binding) if is_short => Some(format!("{} ♪ {binding}", item.name)),
                None if is_short => Some(item.name.clone()),
                binding => binding.clone(),
            }
        })
    });
    let is_active =
        Signal::derive(move || item.with(|item| item.as_ref().is_some_and(|item| item.active)));
    // By a crescendo, whether it is on or not
    let frame = move || {
        let is_played = item.with(|item| item.as_ref().is_some_and(|item| item.is_played));
        is_played.then(|| "border-shared! inset-ring-1 inset-ring-shared".to_string())
    };
    view! {
        <Tile look=look extra=Signal::derive(frame) active=is_active title=title on_tap=Callback::new(tap) on_long=long>
            {text}
        </Tile>
    }
}

fn tremulant_name(tremulant: &Tremulant) -> String {
    if tremulant.name.is_empty() {
        tremulant.id.clone()
    } else {
        tremulant.name.clone()
    }
}

pub fn tremulant_tile(look: Look, tremulant: Memo<Option<Tremulant>>) -> impl IntoView {
    let tap = move |_| {
        if let Some(tremulant) = tremulant.get_untracked() {
            operate(vec![
                json!({ "action": "toggle_tremulant", "id": tremulant.id }),
            ]);
        }
    };
    let long = move |_| {
        if let Some(tremulant) = tremulant.get_untracked() {
            let name = tremulant_name(&tremulant);
            open_control_dialog((Control::Tremulant { id: tremulant.id }, name));
        }
    };
    let is_active =
        Signal::derive(move || tremulant.with(|t| t.as_ref().is_some_and(|t| t.active)));
    view! {
        <Tile look=look active=is_active on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
            {move || tremulant.with(|t| t.as_ref().map(tremulant_name))}
        </Tile>
    }
}

/// A tremulant of the organ, given by its id.
pub fn find_tremulant(id: String) -> Memo<Option<Tremulant>> {
    Memo::new(move |_| {
        let is_wanted = |tremulant: &&Tremulant| tremulant.id == id;
        store()
            .tremulants
            .with(|all| all.iter().flatten().find(is_wanted).cloned())
    })
}

/// The ids of the tremulants that no manual has.
pub fn list_other_tremulants(console: &Console, tremulants: &[Tremulant]) -> Vec<String> {
    let is_on_manual = |id: &str| {
        let mut on_manuals = console.manuals.iter().flat_map(|m| &m.tremulants);
        on_manuals.any(|t| t.id == id)
    };
    let others = tremulants.iter().filter(|t| !is_on_manual(&t.id));
    others.map(|t| t.id.clone()).collect()
}
