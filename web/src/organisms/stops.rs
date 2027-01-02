//! The stops, couplers and tremulants of each manual, with its swell boxes.

use crate::atoms::button::{Button, Variant};
use crate::atoms::slider::Slider;
use crate::atoms::tile::Look;
use crate::organisms::added_manuals::open_stop_chooser;
use crate::organisms::console_tiles::{
    find_tremulant, item_tile, list_other_tremulants, part, tremulant_tile,
};
use crate::shared::api::{Console, Manual, Tremulant};
use crate::shared::pedal::create_pedal_mover;
use crate::shared::store::{store, t, tf};
use leptos::prelude::*;
use lucide_leptos::{Pencil, Plus};
use serde_json::json;
use std::collections::BTreeMap;

const CARD: &str = "rounded-lg border border-l-4 border-l-primary bg-card p-3.5";
const CARD_TITLE: &str = "mb-3 border-b pb-2 text-base font-bold tracking-wide text-primary-text";

/// What the cards consist of. They are only built again when this changes, so that a tile
/// stays the same element while it is being pressed.
#[derive(Clone, PartialEq)]
struct Shape {
    divisions: Vec<Division>,
    other_tremulants: Vec<String>,
    /// Those of the keys, as the places of the manual and the stop.
    noises: Vec<(usize, usize)>,
    /// Places of the boxes that no manual has stops in.
    other_boxes: Vec<usize>,
}

#[derive(Clone, PartialEq)]
struct Division {
    /// Place of the manual.
    manual: usize,
    /// Its ID if the player has added it and can choose its stops.
    added: Option<String>,
    /// As they stand together on the console.
    columns: Vec<Vec<usize>>,
    couplers: usize,
    tremulants: usize,
    boxes: Vec<usize>,
}

/// From the player outwards. Those that the console doesn't draw in columns come last.
fn to_columns(manual: &Manual, stops: Vec<usize>) -> Vec<Vec<usize>> {
    let mut columns: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for at in stops {
        let column = manual.stops[at].column.unwrap_or(u16::MAX);
        columns.entry(column).or_default().push(at);
    }
    columns.into_values().collect()
}

impl Shape {
    fn of(console: &Console, tremulants: &[Tremulant]) -> Self {
        let list_boxes = |is_wanted: &dyn Fn(&[usize]) -> bool| {
            let boxes = console.enclosures.iter().enumerate();
            boxes
                .filter(|(_, e)| !e.unlisted && e.settings_page.is_none() && is_wanted(&e.manuals))
                .map(|(place, _)| place)
                .collect::<Vec<_>>()
        };
        let list_stops = |manual: &Manual, is_noise: bool| {
            let stops = manual.stops.iter().enumerate();
            stops
                .filter(|(_, stop)| stop.is_key_noise == is_noise)
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        };
        let noises = console
            .manuals
            .iter()
            .enumerate()
            .flat_map(|(place, manual)| {
                let noises = list_stops(manual, true);
                noises.into_iter().map(move |at| (place, at))
            });
        let noises = noises.collect();
        let mut divisions: Vec<Division> = (console.manuals.iter().enumerate())
            .map(|(place, manual)| Division {
                manual: place,
                added: manual.is_added.then(|| manual.id.clone()),
                columns: to_columns(manual, list_stops(manual, false)),
                couplers: manual.couplers.len(),
                tremulants: manual.tremulants.len(),
                boxes: list_boxes(&|manuals| manuals.contains(&manual.index)),
            })
            .filter(|d| d.added.is_some() || !d.columns.is_empty() || d.couplers + d.tremulants > 0)
            .collect();
        divisions.sort_by_key(|d| !console.manuals[d.manual].is_pedal);
        Self {
            divisions,
            other_tremulants: list_other_tremulants(console, tremulants),
            noises,
            other_boxes: list_boxes(&<[usize]>::is_empty),
        }
    }
}

fn box_slider(place: usize, is_labeled: bool) -> impl IntoView {
    let enclosure = part(move |c| c.enclosures.get(place).map(|e| (e.index, e.label.clone())));
    let percent = Memo::new(move |_| {
        store().console.with(|c| {
            let enclosure = c.as_ref().and_then(|c| c.enclosures.get(place));
            enclosure.map_or(0.0, |e| (e.position * 100.0).round())
        })
    });
    let move_pedal = create_pedal_mover();
    let set = Callback::new(move |percent: f64| {
        if let Some((index, _)) = enclosure.get_untracked() {
            move_pedal(index, percent / 100.0);
        }
    });
    let label = enclosure
        .get_untracked()
        .map(|(_, name)| name)
        .unwrap_or_default();
    view! {
        <div class="mt-3 flex max-w-lg items-center gap-4 text-sm">
            {is_labeled.then(|| view! { <span class="text-muted-foreground">{label.clone()}</span> })}
            <Slider label=label.clone() value=percent min=0.0 max=100.0 step=1.0 unit="%" on_move=set on_commit=set />
        </div>
    }
}

fn stop_tile(manual: usize, at: usize) -> impl IntoView {
    let stop = part(move |c| {
        let manual = c.manuals.get(manual);
        manual.and_then(|m| m.stops.get(at).cloned())
    });
    item_tile(
        Look::Stop,
        Some("stop"),
        stop,
        |item| json!({ "action": "toggle_stop", "index": item.index }),
    )
}

const STOPS: &str = "grid grid-cols-2 gap-1.5 sm:grid-cols-[repeat(auto-fill,minmax(170px,1fr))]";

fn division_card(division: Division) -> impl IntoView {
    let Division {
        manual: place,
        added,
        columns,
        couplers,
        tremulants,
        boxes,
    } = division;
    let has_stops = !columns.is_empty();
    let name = part(move |c| c.manuals.get(place).map(|m| m.short_name.clone()));
    let column = move |stops: Vec<usize>| {
        let tile = move |at| stop_tile(place, at);
        view! { <div class=STOPS>{stops.into_iter().map(tile).collect_view()}</div> }
    };
    let coupler = move |at: usize| {
        let coupler = part(move |c| {
            let manual = c.manuals.get(place);
            manual.and_then(|m| m.couplers.get(at).cloned())
        });
        item_tile(
            Look::Coupler,
            Some("coupler"),
            coupler,
            |item| json!({ "action": "toggle_coupler", "index": item.index }),
        )
    };
    let tremulant = move |at: usize| {
        let tremulant = part(move |c| {
            let manual = c.manuals.get(place);
            manual.and_then(|m| m.tremulants.get(at).cloned())
        });
        tremulant_tile(Look::Coupler, tremulant)
    };
    view! {
        <section class=CARD>
            <h3 class=CARD_TITLE>{move || name.get()}</h3>
            <div class="flex flex-col gap-4">{columns.into_iter().map(column).collect_view()}</div>
            {added
                .map(|id| {
                    view! {
                        <Button
                            variant=Variant::Ghost
                            class="mt-1.5 gap-1.5 text-sm text-muted-foreground"
                            on:click=move |_| open_stop_chooser(id.clone())
                        >
                            {if has_stops { view! { <Pencil size=16 /> }.into_any() } else { view! { <Plus size=16 /> }.into_any() }}
                            {t("stops_choose")}
                        </Button>
                    }
                })}
            {(couplers + tremulants > 0)
                .then(|| {
                    view! {
                        <div class="mt-3 flex flex-wrap gap-1.5">
                            {(0..couplers).map(coupler).collect_view()} {(0..tremulants).map(tremulant).collect_view()}
                        </div>
                    }
                })}
            {boxes.into_iter().map(|place| box_slider(place, true)).collect_view()}
        </section>
    }
}

fn cards(shape: Shape) -> impl IntoView {
    let Shape {
        divisions,
        other_tremulants,
        noises,
        other_boxes,
    } = shape;
    let box_card = |place: usize| {
        let name = part(move |c| c.enclosures.get(place).map(|e| e.label.clone()));
        view! {
            <section class=CARD>
                <h3 class=CARD_TITLE>{move || name.get()}</h3>
                {box_slider(place, false)}
            </section>
        }
    };
    view! {
        <div class="flex flex-col gap-4">
            {divisions.into_iter().map(division_card).collect_view()}
            {(!noises.is_empty())
                .then(|| {
                    let tile = |(manual, at)| stop_tile(manual, at);
                    view! {
                        <section class=CARD>
                            <h3 class=CARD_TITLE>{t("key_noise_heading")}</h3>
                            <div class=STOPS>{noises.into_iter().map(tile).collect_view()}</div>
                        </section>
                    }
                })}
            {(!other_tremulants.is_empty())
                .then(|| {
                    let tile = |id| tremulant_tile(Look::Coupler, find_tremulant(id));
                    view! {
                        <section class=CARD>
                            <h3 class=CARD_TITLE>{t("console_tremulants")}</h3>
                            <div class="flex flex-wrap gap-1.5">{other_tremulants.into_iter().map(tile).collect_view()}</div>
                        </section>
                    }
                })} {other_boxes.into_iter().map(box_card).collect_view()}
        </div>
    }
}

#[component]
pub fn StopsSection() -> impl IntoView {
    let s = store();
    let shape = Memo::new(move |_| {
        s.tremulants.with(|tremulants| {
            let tremulants = tremulants.as_deref().unwrap_or_default();
            s.console
                .with(|c| c.as_ref().map(|c| Shape::of(c, tremulants)))
        })
    });
    let is_unassigned = Memo::new(move |_| {
        s.console.with(|c| {
            let manuals = c.as_ref().map(|c| &c.manuals);
            manuals.is_some_and(|all| !all.is_empty() && all.iter().all(|m| m.keyboard.is_none()))
        })
    });
    view! {
        <Show when=move || is_unassigned.get()>
            <p class="mb-4 rounded-lg border bg-card p-3 text-sm text-muted-foreground">
                {tf("stops_assign_hint", &[("tab", &t("keyboards_title"))])}
            </p>
        </Show>
        {move || shape.get().map(cards)}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_go_from_the_player_outwards() {
        let stop = |column: Option<u16>| {
            json!({ "index": 0, "id": "", "name": "", "short_name": null, "column": column,
                "is_key_noise": false, "active": false, "binding": null })
        };
        let manual: Manual = serde_json::from_value(json!({
            "index": 0, "id": "", "name": "", "short_name": "", "is_pedal": false, "is_added": false, "picked_stops": [], "first_note": 36, "key_count": 61,
            "channel": null, "keyboard": null, "couplers": [], "tremulants": [], "divisionals": [],
            "held_keys": [], "stops": [stop(Some(1)), stop(None), stop(Some(0)), stop(Some(1))]
        }))
        .unwrap();
        assert_eq!(
            to_columns(&manual, vec![0, 1, 2, 3]),
            [vec![2], vec![0, 3], vec![1]]
        );
        assert!(to_columns(&manual, vec![]).is_empty());
    }
}
