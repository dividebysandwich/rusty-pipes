//! The stops, couplers and tremulants of each manual, with its swell boxes.

use crate::atoms::button::{Button, Variant};
use crate::atoms::tile::Look;
use crate::organisms::added_manuals::open_stop_chooser;
use crate::organisms::console_tiles::{
    find_tremulant, item_tile, list_other_tremulants, part, tremulant_tile,
};
use crate::organisms::crescendo::{CrescendoCard, pedal_slider};
use crate::shared::api::{Console, Manual, Tremulant};
use crate::shared::columns::to_columns;
use crate::shared::store::{store, t, tf};
use leptos::prelude::*;
use lucide_leptos::{Pencil, Plus};
use serde_json::json;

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
    /// IDs of the pedals that belong to no manual, and whether they are crescendos.
    other_pedals: Vec<(String, bool)>,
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
    /// IDs of its swell boxes
    boxes: Vec<String>,
}

impl Shape {
    fn of(console: &Console, tremulants: &[Tremulant]) -> Self {
        let list_boxes = |is_wanted: &dyn Fn(&[usize]) -> bool| {
            let boxes = console.enclosures.iter();
            let boxes = boxes.filter(|e| !e.unlisted && e.settings_page.is_none());
            let boxes = boxes.filter(|e| is_wanted(&e.manuals));
            boxes
                .map(|e| (e.id.clone(), e.crescendo.is_some()))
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
                boxes: list_boxes(&|manuals| manuals.contains(&manual.index))
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect(),
            })
            .filter(|d| d.added.is_some() || !d.columns.is_empty() || d.couplers + d.tremulants > 0)
            .collect();
        divisions.sort_by_key(|d| !console.manuals[d.manual].is_pedal);
        Self {
            divisions,
            other_tremulants: list_other_tremulants(console, tremulants),
            noises,
            other_pedals: list_boxes(&<[usize]>::is_empty),
        }
    }
}

/// `id` is that of the swell box.
fn box_slider(id: String, is_labeled: bool) -> impl IntoView {
    let wanted = id.clone();
    let label = part(move |c| {
        let enclosure = c.enclosures.iter().find(|e| e.id == wanted);
        enclosure.map(|e| e.label.clone())
    });
    view! {
        <div class="mt-3 flex max-w-lg items-center gap-4 text-sm">
            {is_labeled.then(|| view! { <span class="text-muted-foreground">{move || label.get()}</span> })}
            {pedal_slider(id)}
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
            {boxes.into_iter().map(|id| box_slider(id, true)).collect_view()}
        </section>
    }
}

fn cards(shape: Shape) -> impl IntoView {
    let Shape {
        divisions,
        other_tremulants,
        noises,
        other_pedals,
    } = shape;
    let pedal_card = |(id, is_crescendo): (String, bool)| {
        let wanted = id.clone();
        let name = part(move |c| {
            let enclosure = c.enclosures.iter().find(|e| e.id == wanted);
            enclosure.map(|e| e.label.clone())
        });
        let content = match is_crescendo {
            true => view! { <CrescendoCard id=id /> }.into_any(),
            false => box_slider(id, false).into_any(),
        };
        view! {
            <section class=CARD>
                <h3 class=CARD_TITLE>{move || name.get()}</h3>
                {content}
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
                })} {other_pedals.into_iter().map(pedal_card).collect_view()}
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
