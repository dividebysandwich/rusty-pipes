//! The console as lists of its controls.

use crate::atoms::button::{Button, Variant};
use crate::atoms::card::Card;
use crate::atoms::select_box::SelectBox;
use crate::atoms::slider::Slider;
use crate::atoms::tile::{Look, Tile};
use crate::molecules::tile_group::TileGroup;
use crate::organisms::input_assignment::{Assignable, InputAssignment};
use crate::shared::api;
use crate::shared::api::{Console, Control, Item, Tremulant};
use crate::shared::connection::operate;
use crate::shared::panel_logic::to_learnable;
use crate::shared::store::{attempt_spawn, channel_choices, open_control_dialog, store, t};
use leptos::prelude::*;
use serde_json::{Value, json};

const MAX_LEVEL_PERCENT: f64 = 200.0;

/// What the lists consist of. They are only built again when this changes,
/// so that a tile stays the same element while it is being pressed.
#[derive(Clone, PartialEq)]
pub struct Shape {
    /// Stops, couplers, tremulants and divisionals of each manual.
    manuals: Vec<[usize; 4]>,
    generals: usize,
    switches: usize,
    /// Ids of the tremulants that no manual has.
    other_tremulants: Vec<String>,
    /// Places of the swell boxes that are listed.
    enclosures: Vec<usize>,
    perspectives: usize,
}

impl Shape {
    pub fn of(console: &Console, tremulants: &[Tremulant]) -> Self {
        let manuals = &console.manuals;
        let is_on_manual = |id: &str| {
            manuals
                .iter()
                .flat_map(|m| &m.tremulants)
                .any(|t| t.id == id)
        };
        Self {
            manuals: manuals
                .iter()
                .map(|m| {
                    [
                        m.stops.len(),
                        m.couplers.len(),
                        m.tremulants.len(),
                        m.divisionals.len(),
                    ]
                })
                .collect(),
            generals: console.generals.len(),
            switches: console.switches.len(),
            other_tremulants: tremulants
                .iter()
                .filter(|t| !is_on_manual(&t.id))
                .map(|t| t.id.clone())
                .collect(),
            enclosures: (0..console.enclosures.len())
                .filter(|place| !console.enclosures[*place].unlisted)
                .collect(),
            perspectives: console.perspectives.len(),
        }
    }
}

/// Something of the console, found again whenever the console changes.
fn part<T: Clone + PartialEq + Send + Sync + 'static>(
    pick: impl Fn(&Console) -> Option<T> + Send + Sync + 'static,
) -> Memo<Option<T>> {
    let console = store().console;
    Memo::new(move |_| console.with(|console| console.as_ref().and_then(&pick)))
}

/// A tile of a stop, coupler, combination or switch. With a `kind` a MIDI
/// event can be learned for it.
fn item_tile(
    kind: Option<&'static str>,
    item: Memo<Option<Item>>,
    action: impl Fn(&Item) -> Value + Send + Sync + 'static,
) -> impl IntoView {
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
            item.as_ref().map(|item| match item.binding {
                Some(_) => format!("{} ♪", item.name),
                None => item.name.clone(),
            })
        })
    };
    let binding = Signal::derive(move || {
        item.with(|item| item.as_ref().and_then(|item| item.binding.clone()))
    });
    let is_active =
        Signal::derive(move || item.with(|item| item.as_ref().is_some_and(|item| item.active)));
    view! {
        <Tile look=Look::Small active=is_active title=binding on_tap=Callback::new(tap) on_long=long>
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

fn tremulant_tile(tremulant: Memo<Option<Tremulant>>) -> impl IntoView {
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
        <Tile look=Look::Small active=is_active on_tap=Callback::new(tap) on_long=Some(Callback::new(long))>
            {move || tremulant.with(|t| t.as_ref().map(tremulant_name))}
        </Tile>
    }
}

fn combination(item: &Item) -> Value {
    json!({ "action": "combination", "index": item.index })
}

fn manual_card(
    place: usize,
    [stops, couplers, tremulants, divisionals]: [usize; 4],
) -> impl IntoView {
    let name = part(move |c| c.manuals.get(place).map(|m| m.name.clone()));
    let is_playing = part(move |c| c.manuals.get(place).map(|m| !m.held_keys.is_empty()));
    // Outer None: no such manual. Inner None: no channel.
    let channel = part(move |c| c.manuals.get(place).map(|m| (m.index, m.channel)));
    let keyboard = part(move |c| c.manuals.get(place).and_then(|m| m.keyboard.clone()));
    let mut channels = vec![(
        String::new(),
        format!("{}: {}", t("console_channel"), t("console_channel_none")),
    )];
    channels.extend(channel_choices());
    let set_channel = Callback::new(move |chosen: String| {
        if let Some((index, _)) = channel.get_untracked() {
            let channel = chosen.parse::<u8>().ok();
            operate(vec![
                json!({ "action": "set_manual_channel", "index": index, "channel": channel }),
            ]);
        }
    });
    view! {
        <section class="flex flex-col gap-3 rounded-lg border bg-card p-3.5">
            <div class="flex flex-wrap items-center justify-between gap-2 border-b pb-2">
                <h3 class="text-base font-bold" class:text-primary=move || is_playing.get() == Some(true)>{move || name.get()}</h3>
                <InputAssignment
                    target=Assignable::Manual
                    index=Signal::derive(move || channel.get().map(|(index, _)| index))
                    assigned=keyboard
                />
                // An assigned keyboard plays its manual on any channel
                <Show when=move || keyboard.with(Option::is_none)>
                    <SelectBox
                        label=t("console_channel")
                        value=Signal::derive(move || {
                            channel.get().and_then(|(_, channel)| channel).map(|c| c.to_string()).unwrap_or_default()
                        })
                        choices=channels.clone()
                        on_select=set_channel
                    />
                </Show>
            </div>
            {(stops > 0)
                .then(|| {
                    view! {
                        <TileGroup title=t("console_stops")>
                            {(0..stops)
                                .map(|at| {
                                    let stop = part(move |c| c.manuals.get(place).and_then(|m| m.stops.get(at).cloned()));
                                    item_tile(Some("stop"), stop, |item| json!({ "action": "toggle_stop", "index": item.index }))
                                })
                                .collect_view()}
                        </TileGroup>
                    }
                })}
            {(couplers > 0)
                .then(|| {
                    view! {
                        <TileGroup title=t("console_couplers")>
                            {(0..couplers)
                                .map(|at| {
                                    let coupler = part(move |c| {
                                        c.manuals.get(place).and_then(|m| m.couplers.get(at).cloned())
                                    });
                                    item_tile(
                                        Some("coupler"),
                                        coupler,
                                        |item| json!({ "action": "toggle_coupler", "index": item.index }),
                                    )
                                })
                                .collect_view()}
                        </TileGroup>
                    }
                })}
            {(tremulants > 0)
                .then(|| {
                    view! {
                        <TileGroup title=t("console_tremulants")>
                            {(0..tremulants)
                                .map(|at| {
                                    tremulant_tile(part(move |c| {
                                        c.manuals.get(place).and_then(|m| m.tremulants.get(at).cloned())
                                    }))
                                })
                                .collect_view()}
                        </TileGroup>
                    }
                })}
            {(divisionals > 0)
                .then(|| {
                    view! {
                        <TileGroup title=t("console_combinations")>
                            {(0..divisionals)
                                .map(|at| {
                                    let divisional = part(move |c| {
                                        c.manuals.get(place).and_then(|m| m.divisionals.get(at).cloned())
                                    });
                                    item_tile(Some("combination"), divisional, combination)
                                })
                                .collect_view()}
                        </TileGroup>
                    }
                })}
        </section>
    }
}

fn enclosure_row(place: usize) -> impl IntoView {
    let enclosure = part(move |c| c.enclosures.get(place).map(|e| (e.index, e.name.clone())));
    let percent = Signal::derive(move || {
        store().console.with(|c| {
            c.as_ref()
                .and_then(|c| c.enclosures.get(place))
                .map_or(0.0, |e| (e.position * 100.0).round())
        })
    });
    let set = Callback::new(move |percent: f64| {
        if let Some((index, _)) = enclosure.get_untracked() {
            operate(vec![
                json!({ "action": "set_enclosure", "index": index, "position": percent / 100.0 }),
            ]);
        }
    });
    view! {
        <div class="mt-2 text-sm">
            <div class="mb-1 flex flex-wrap items-center justify-between gap-2">
                <span>{move || enclosure.get().map(|(_, name)| name)}</span>
                <InputAssignment
                    target=Assignable::Enclosure
                    index=Signal::derive(move || enclosure.get().map(|(index, _)| index))
                    assigned=part(move |c| c.enclosures.get(place).and_then(|e| e.pedal.clone()))
                />
            </div>
            <Slider label=t("console_enclosures") value=percent min=0.0 max=100.0 step=1.0 unit="%" on_commit=set />
        </div>
    }
}

fn perspective_row(place: usize) -> impl IntoView {
    let perspective = part(move |c| c.perspectives.get(place).cloned());
    let index = move || perspective.with_untracked(|p| p.as_ref().map(|p| p.index));
    let label = Signal::derive(move || {
        perspective.with(|p| match p {
            Some(p) if p.loaded => p.name.clone(),
            Some(p) => format!("{} ({})", p.name, t("console_not_loaded")),
            None => String::new(),
        })
    });
    let enable = Callback::new(move |on: bool| {
        if let Some(index) = index() {
            operate(vec![
                json!({ "action": "set_perspective_enabled", "index": index, "on": on }),
            ]);
        }
    });
    let set_level = Callback::new(move |percent: f64| {
        if let Some(index) = index() {
            operate(vec![
                json!({ "action": "set_perspective_level", "index": index, "level": percent / 100.0 }),
            ]);
        }
    });
    view! {
        <div class="mt-2 text-sm">
            <label class="flex w-fit cursor-pointer items-center gap-2.5">
                <input
                    type="checkbox"
                    prop:checked=move || perspective.with(|p| p.as_ref().is_some_and(|p| p.enabled))
                    on:change=move |event| enable.run(event_target_checked(&event))
                />
                <span>{move || label.get()}</span>
            </label>
            <Slider
                label=t("console_perspectives")
                value=Signal::derive(move || perspective.with(|p| p.as_ref().map_or(0.0, |p| (p.level * 100.0).round())))
                min=0.0
                max=MAX_LEVEL_PERCENT
                step=1.0
                unit="%"
                on_commit=set_level
            />
        </div>
    }
}

pub fn controls(shape: Shape) -> impl IntoView {
    let console = store().console;
    let flag = move |pick: fn(&Console) -> bool| {
        Signal::derive(move || console.with(|c| c.as_ref().is_some_and(pick)))
    };
    let needs_reload = flag(|c| c.needs_reload);
    let Shape {
        manuals,
        generals,
        switches,
        other_tremulants,
        enclosures,
        perspectives,
    } = shape;

    view! {
        <div class="flex flex-col gap-4">
            {(generals + switches > 0)
                .then(|| {
                    view! {
                        <TileGroup title=t("console_generals")>
                            {(0..generals)
                                .map(|at| item_tile(Some("combination"), part(move |c| c.generals.get(at).cloned()), combination))
                                .collect_view()}
                            {(0..switches)
                                .map(|at| {
                                    item_tile(
                                        None,
                                        part(move |c| c.switches.get(at).cloned()),
                                        |item| json!({ "action": "set_switch", "index": item.index, "on": !item.active }),
                                    )
                                })
                                .collect_view()}
                        </TileGroup>
                    }
                })}
            {(!other_tremulants.is_empty())
                .then(|| {
                    view! {
                        <TileGroup title=t("console_tremulants")>
                            {other_tremulants
                                .into_iter()
                                .map(|id| {
                                    tremulant_tile(Memo::new(move |_| {
                                        store().tremulants.with(|all| all.iter().flatten().find(|t| t.id == id).cloned())
                                    }))
                                })
                                .collect_view()}
                        </TileGroup>
                    }
                })}
            <div class="grid items-start gap-4 sm:grid-cols-[repeat(auto-fit,minmax(280px,1fr))]">
                {manuals.into_iter().enumerate().map(|(place, counts)| manual_card(place, counts)).collect_view()}
            </div>
        </div>
        <div class="mt-4 grid items-start gap-x-4 lg:grid-cols-[repeat(auto-fit,minmax(400px,1fr))]">
            {(!enclosures.is_empty())
                .then(|| {
                    view! {
                        <Card title=t("console_enclosures")>{enclosures.into_iter().map(enclosure_row).collect_view()}</Card>
                    }
                })}
            {(perspectives > 0)
                .then(|| {
                    view! {
                        <Card title=t("console_perspectives")>
                            <p class="mt-2 text-muted-foreground">{t("console_perspective_hint")}</p>
                            {(0..perspectives).map(perspective_row).collect_view()}
                            <Show when=move || needs_reload.get()>
                                <div class="mt-3 flex flex-wrap items-center gap-3">
                                    <Button
                                        variant=Variant::Primary
                                        on:click=|_| attempt_spawn(api::post_empty("/console/reload"), "console_err_fmt", None)
                                    >
                                        {t("console_reload")}
                                    </Button>
                                    <p class="text-muted-foreground">{t("console_reload_hint")}</p>
                                </div>
                            </Show>
                        </Card>
                    }
                })}
        </div>
        <p class="text-muted-foreground">{t("console_learn_hint")}</p>
    }
}
