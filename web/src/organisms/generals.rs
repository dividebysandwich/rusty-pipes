use crate::molecules::color_marks::ColorMarks;
use crate::organisms::button_row::{CombinationState, button_row, combination_tile};
use crate::organisms::combination_menu::change;
use crate::organisms::console_tiles::part;
use crate::shared::api;
use crate::shared::api::{CombinationButton, Divisionals};
use crate::shared::keys::SHARED_COLOR;
use crate::shared::store::{store, t};
use leptos::prelude::*;
use serde_json::json;

/// The combinations of the whole organ. Those of the player are the numbers from 1 on.
pub fn generals(own_count: usize) -> impl IntoView {
    let count = Memo::new(move |_| {
        let combinations = store().combinations;
        combinations.with(|all| all.as_ref().map_or(0, |all| all.general_count))
    });
    let own = (0..own_count).map(|at| part(move |c| c.generals.get(at).cloned()));
    let set_count = |count: u8| {
        change(async move { api::put("/combinations/generals", json!({ "count": count })).await })
    };
    let title = Signal::derive(|| t("console_generals"));
    let tile = move |number: u8| {
        let button = CombinationButton::Number {
            number: number.into(),
        };
        combination_tile(button, number, title, move |all| {
            let item = all.find_saved(number.into());
            CombinationState {
                is_saved: item.is_some(),
                is_current: all.current == Some(number.into()),
                is_changed: all.is_changed,
                item,
            }
        })
    };
    let heading = view! {
        <span class="flex gap-3">
            <ColorMarks colors=vec![SHARED_COLOR] />
            <h3 class="text-base font-semibold">{t("console_generals")}</h3>
        </span>
    };
    let heading = Some(heading.into_any());
    view! {
        <section data-generals class="rounded-lg border bg-card">
            {button_row(title, "generals_add", heading, own.collect(), count, set_count, tile)}
        </section>
    }
}

/// The combinations of one manual, given by its place and index.
pub fn divisionals(
    place: usize,
    index: usize,
    own_count: usize,
    name: Signal<String>,
) -> impl IntoView {
    let own = (0..own_count).map(|at| {
        part(move |c| {
            let manual = c.manuals.get(place);
            manual.and_then(|m| m.divisionals.get(at).cloned())
        })
    });
    let pick = move |read: fn(&Divisionals) -> u8| {
        let all = store().combinations;
        all.with(|all| Some(read(all.as_ref()?.divisionals.get(index)?)))
    };
    let count = Memo::new(move |_| pick(|divisionals| divisionals.count).unwrap_or_default());
    let title = Signal::derive(move || format!("{}: {}", t("divisionals"), name.get()));
    let manual = Memo::new(move |_| {
        let all = store().combinations;
        all.with(|all| Some(all.as_ref()?.divisionals.get(index)?.manual.clone()))
            .unwrap_or_default()
    });
    let set_count = move |count: u8| {
        let path = format!(
            "/combinations/divisionals/{}",
            api::encode(&manual.get_untracked())
        );
        change(async move { api::put(path, json!({ "count": count })).await })
    };
    let tile = move |number: u8| {
        let button = CombinationButton::Divisional {
            manual: manual.get(),
            number,
        };
        combination_tile(button, number, title, move |all| {
            let found = all.divisionals.get(index);
            found.map_or_else(CombinationState::default, |found| CombinationState {
                is_saved: found.saved.contains(&number),
                is_current: found.current == Some(number),
                is_changed: found.is_changed,
                item: None,
            })
        })
    };
    view! {
        <div data-divisionals class="px-4 pb-3 text-center">
            {button_row(title, "divisionals_add", None, own.collect(), count, set_count, tile)}
        </div>
    }
}
