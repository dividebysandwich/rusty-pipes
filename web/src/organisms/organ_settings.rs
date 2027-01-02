//! Settings that an organ has on its console, like the volume of the recordings from each place.
//! Their names and groups are those of its definition.

use crate::atoms::button::{Button, Variant};
use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::atoms::slider::Slider;
use crate::shared::api::{self, Enclosure, Perspective};
use crate::shared::connection::operate;
use crate::shared::store::{attempt_spawn, store, t};
use leptos::prelude::*;
use lucide_leptos::{RotateCcw, Volume2};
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

/// Chooses the outputs for the perspective whose volume is set at that place of the list, if it
/// is for one and there are several.
fn output_choice(place: usize, label: String) -> impl IntoView {
    let perspective = Memo::new(move |_| {
        store().console.with(|console| -> Option<Perspective> {
            let console = console.as_ref()?;
            let index = console.enclosures.get(place)?.index;
            let mut perspectives = console.perspectives.iter();
            let found = perspectives.find(|p| p.enclosure == Some(index))?;
            (console.output_pairs.len() > 1).then(|| found.clone())
        })
    });
    let pairs = Signal::derive(move || {
        store().console.with(|console| {
            let names = console.iter().flat_map(|c| &c.output_pairs).enumerate();
            names
                .map(|(pair, name)| (pair.to_string(), name.clone()))
                .collect()
        })
    });
    let pair = move || perspective.with(|p| p.as_ref().map_or(0, |p| p.pair));
    let choose = Callback::new(move |pair: String| {
        let index = perspective.with_untracked(|p| p.as_ref().map(|p| p.index));
        if let (Some(index), Ok(pair)) = (index, pair.parse::<usize>()) {
            operate(vec![
                json!({ "action": "set_perspective_pair", "index": index, "pair": pair }),
            ]);
        }
    });
    let test = move |_| {
        let path = format!("/audio/outputs/{}/test", untrack(pair));
        let sound = async move { api::post_empty(&path).await };
        attempt_spawn(sound, "err_audio_device_fmt", None);
    };
    let is_shown = Memo::new(move |_| perspective.with(Option::is_some));
    view! {
        <Show when=move || is_shown.get()>
            <div class="flex gap-2">
                <SelectBox
                    label=format!("{}: {}", label, t("config_outputs_heading"))
                    value=Signal::derive(move || pair().to_string())
                    choices=pairs
                    on_select=choose
                />
                <Button
                    variant=Variant::Outline
                    class="gap-1.5"
                    attr:aria-label=format!("{}: {}", label, t("outputs_test"))
                    on:click=test
                >
                    <Volume2 size=16 />
                    {t("outputs_test")}
                </Button>
            </div>
        </Show>
    }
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
                <div class="flex min-w-40 flex-1">{enclosure_slider(place, name.clone())}</div>
                {output_choice(place, name)}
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
