//! Settings that an organ has on its console, like the volume of the recordings from each place.
//! Their names and groups are those of its definition.

use crate::atoms::button::{Button, Variant};
use crate::atoms::card::Card;
use crate::atoms::slider::Slider;
use crate::shared::api::Enclosure;
use crate::shared::connection::operate;
use crate::shared::store::{store, t};
use leptos::prelude::*;
use lucide_leptos::RotateCcw;
use serde_json::json;

fn to_percent(position: f64) -> f64 {
    (position * 100.0).round()
}

fn read<T: Default>(place: usize, pick: impl Fn(&Enclosure) -> T) -> T {
    store().console.with(|console| {
        let enclosure = console.as_ref().and_then(|c| c.enclosures.get(place));
        enclosure.map(pick).unwrap_or_default()
    })
}

fn set_position(index: usize, position: f64) -> serde_json::Value {
    json!({ "action": "set_enclosure", "index": index, "position": position })
}

/// Moves the pedal or setting at that place of the list.
pub fn enclosure_slider(place: usize, label: String) -> impl IntoView {
    let set = Callback::new(move |percent: f64| {
        let index = untrack(|| read(place, |e| Some(e.index)));
        if let Some(index) = index {
            operate(vec![set_position(index, percent / 100.0)]);
        }
    });
    let percent = Signal::derive(move || read(place, |e| to_percent(e.position)));
    view! { <Slider label=label value=percent min=0.0 max=100.0 step=1.0 unit="%" on_commit=set /> }
}

/// The name without the number that some organs put in front.
fn strip_number(name: &str) -> &str {
    let rest = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = rest.strip_prefix('.').filter(|_| rest.len() < name.len());
    rest.map(str::trim)
        .filter(|rest| !rest.is_empty())
        .unwrap_or(name)
}

/// A card for a page of the console, with the places of its settings in the list.
fn settings_card(title: String, rows: Vec<(usize, String)>) -> impl IntoView {
    let places: Vec<usize> = rows.iter().map(|(place, _)| *place).collect();
    let list_moved = move || -> Vec<(usize, f64)> {
        let moved = places.iter().filter_map(|&place| {
            read(place, |e| {
                let default = e.default_position?;
                let is_moved = to_percent(default) != to_percent(e.position);
                is_moved.then_some((e.index, default))
            })
        });
        moved.collect()
    };
    let moved = Memo::new(move |_| list_moved());
    let reset = move |_| {
        let moved = moved.get_untracked().into_iter();
        operate(
            moved
                .map(|(i, position)| set_position(i, position))
                .collect(),
        );
    };
    let row = |(place, name): (usize, String)| {
        view! {
            <div class="flex flex-wrap items-center gap-x-3">
                <span class="w-60">{name.clone()}</span>
                <div class="flex min-w-40 flex-1">{enclosure_slider(place, name)}</div>
            </div>
        }
    };
    view! {
        <Card title=title>
            <div class="grid gap-1">
                {rows.into_iter().map(row).collect_view()}
                <Button
                    variant=Variant::Secondary
                    class="mt-2 gap-1.5 justify-self-start"
                    attr:disabled=move || moved.with(Vec::is_empty)
                    on:click=reset
                >
                    <RotateCcw size=16 />
                    {t("settings_reset")}
                </Button>
            </div>
        </Card>
    }
}

/// One for each page with settings, and none for most organs.
#[component]
pub fn OrganSettings() -> impl IntoView {
    let pages = Memo::new(move |_| {
        store().console.with(|console| {
            let enclosures = console.iter().flat_map(|c| &c.enclosures).enumerate();
            let mut pages: Vec<(String, Vec<(usize, String)>)> = Vec::new();
            for (place, enclosure) in enclosures.filter(|(_, e)| !e.unlisted) {
                let Some(page) = &enclosure.settings_page else {
                    continue;
                };
                let row = (place, strip_number(&enclosure.name).to_string());
                match pages.iter_mut().find(|(name, _)| name == page) {
                    Some((_, rows)) => rows.push(row),
                    None => pages.push((page.clone(), vec![row])),
                }
            }
            pages
        })
    });
    let card = |(title, rows)| settings_card(title, rows);
    move || pages.get().into_iter().map(card).collect_view()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numbers_in_front_are_left_out() {
        let names = ["05. AudioGroup Close", "8 Foot", "12.", "Mixer 1. left"];
        let expected = ["AudioGroup Close", "8 Foot", "12.", "Mixer 1. left"];
        assert_eq!(names.map(strip_number), expected);
    }
}
