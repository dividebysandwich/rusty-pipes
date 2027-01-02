//! The buttons for the combinations of the whole organ or of one manual.

use crate::atoms::button::{Button, Size, Variant};
use crate::atoms::tile::{Look, Tile};
use crate::organisms::combination_menu::open_combination_menu;
use crate::organisms::console_tiles::item_tile;
use crate::shared::api::{CombinationButton, CombinationItem, Combinations, Item};
use crate::shared::combinations::press;
use crate::shared::store::{Dialog, close_dialog, open_dialog, store, t};
use leptos::ev::MouseEvent;
use leptos::prelude::*;
use lucide_leptos::{Pencil, Plus, Save};
use serde_json::json;
use std::sync::Arc;

const MAX_COUNT: u8 = 20;
const USUAL_COUNT: u8 = 8;

/// What a tile shows.
#[derive(Clone, Default, PartialEq)]
pub struct CombinationState {
    pub is_saved: bool,
    /// Called or saved last.
    pub is_current: bool,
    /// The registration isn't as it was saved any more.
    pub is_changed: bool,
    /// What can be renamed and deleted here.
    pub item: Option<CombinationItem>,
}

/// `name` and the number say what the button is in the dialog for learning.
pub fn combination_tile(
    button: CombinationButton,
    number: u8,
    name: Signal<String>,
    state: impl Fn(&Combinations) -> CombinationState + Send + Sync + 'static,
) -> impl IntoView {
    let state = Memo::new(move |_| {
        store()
            .combinations
            .with(|all| all.as_ref().map(&state).unwrap_or_default())
    });
    let text = Memo::new(move |_| {
        let item = state.with(|state| state.item.clone());
        item.map(|item| item.name).filter(|name| !name.is_empty())
    });
    let title = Signal::derive(move || {
        let parts = [Some(number.to_string()), text.get()];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
    });
    let extra = Signal::derive(move || {
        let state = state.get();
        let (is_open, is_left) = (!state.is_saved, state.is_current && state.is_changed);
        let open = if is_open { "border-dashed " } else { "" };
        let left = if is_left {
            "border-primary text-primary-text"
        } else {
            ""
        };
        format!("{open}{left}")
    });
    let pressed = button.clone();
    let open_menu = move |_| {
        let label = format!("{} {number}", name.get_untracked());
        let item = state.with_untracked(|state| state.item.clone());
        open_combination_menu(button.clone(), label, item);
    };
    view! {
        <Tile
            look=Look::Combination
            extra=extra
            active=Signal::derive(move || state.with(|state| state.is_current && !state.is_changed))
            title=title
            on_tap=Callback::new(move |_| press(pressed.clone()))
            on_long=Some(Callback::new(open_menu))
        >
            <span
                class="block text-center font-semibold tabular-nums"
                class=(["opacity-60"], move || state.with(|state| !state.is_saved))
            >
                {number}
            </span>
            {move || text.get().map(|text| view! { <span class="block truncate text-center text-xs">{text}</span> })}
        </Tile>
    }
}

/// Saves on the button that is pressed next.
fn set_button() -> impl IntoView {
    let is_setting = Signal::derive(move || {
        let combinations = store().combinations;
        combinations.with(|all| all.as_ref().is_some_and(|all| all.is_setting))
    });
    let open_menu =
        move |_| open_combination_menu(CombinationButton::Set, t("combination_set"), None);
    view! {
        <Tile
            look=Look::Set
            active=is_setting
            title=t("combination_set")
            on_tap=Callback::new(move |_| press(CombinationButton::Set))
            on_long=Some(Callback::new(open_menu))
        >
            <Save size=16 />
            {t("combination_set")}
        </Tile>
    }
}

/// The `heading` stands above the buttons, with the edit button beside it.
///
/// `own` are the combinations that the definition of the organ has here. Those of the player
/// follow, as many as `count`.
pub fn button_row<V: IntoView + 'static>(
    title: Signal<String>,
    add_label: &'static str,
    heading: Option<AnyView>,
    own: Vec<Memo<Option<Item>>>,
    count: Memo<u8>,
    on_count: impl Fn(u8) + Clone + Send + Sync + 'static,
    to_tile: impl Fn(u8) -> V + Send + Sync + 'static,
) -> impl IntoView {
    let edit = move |_: MouseEvent| {
        let on_count = on_count.clone();
        let count = Some(count.get_untracked()).filter(|count| *count > 0);
        open_dialog(Dialog::Name {
            title: title.get_untracked(),
            description: t("button_count"),
            name: count.unwrap_or(USUAL_COUNT).to_string(),
            label: None,
            max_number: Some(MAX_COUNT),
            on_save: Arc::new(move |typed: String| {
                if let Ok(count) = typed.parse() {
                    close_dialog();
                    on_count(count);
                }
            }),
        });
    };
    let edit_button = move || {
        let edit = edit.clone();
        if count.get() == 0 {
            return view! {
                <Button variant=Variant::Ghost class="gap-1.5 text-sm text-muted-foreground" on:click=edit>
                    <Plus size=16 />
                    {t(add_label)}
                </Button>
            }
            .into_any();
        }
        view! {
            <Button
                variant=Variant::Ghost
                size=Size::Icon
                class="text-muted-foreground"
                attr:title=t("button_count")
                attr:aria-label=t("button_count")
                on:click=edit
            >
                <Pencil size=18 />
            </Button>
        }
        .into_any()
    };
    let has_own = !own.is_empty();
    let own = StoredValue::new(own);
    let own_tile = |item: Memo<Option<Item>>| {
        item_tile(
            Look::Combination,
            Some("combination"),
            item,
            |item| json!({ "action": "combination", "index": item.index }),
        )
    };
    let tiles = move || {
        (has_own || count.get() > 0).then(|| {
            view! {
                <div class="flex flex-1 items-center gap-3">
                    {set_button()}
                    <div data-tiles class="flex flex-1 flex-wrap justify-center gap-1.5">
                        {own.get_value().into_iter().map(own_tile).collect_view()}
                        {(1..=count.get()).map(&to_tile).collect_view()}
                    </div>
                </div>
            }
        })
    };
    match heading {
        Some(heading) => view! {
            <div class="flex items-center justify-between gap-3 py-1.5 pr-2 pl-4">{heading} {edit_button}</div>
            <div class="px-4 pt-1 pb-3 empty:hidden">{tiles}</div>
        }
        .into_any(),
        None => {
            view! { <div class="flex items-center justify-center gap-1.5">{tiles} {edit_button}</div> }.into_any()
        }
    }
}
