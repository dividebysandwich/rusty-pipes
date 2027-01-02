//! Organ mode: the console of the organ as lists of its controls.

use crate::api::{self, Console, Item};
use crate::connection::{operate, set_organ_mode};
use crate::panel::ConsolePanel;
use crate::panel_logic::Learnable;
use crate::store::{
    Action, ActionKind, Dialog, attempt_spawn, channel_choices, open_dialog, save_console_view,
    store, t, tf,
};
use crate::ui::{Card, SectionHead, SelectBox, Slider, Tile, TileGroup};
use leptos::prelude::*;
use serde_json::{Value, json};

const MAX_LEVEL_PERCENT: f64 = 200.0;

/// Asks which MIDI event to learn for a stop, coupler or combination.
pub fn open_learn_menu((kind, item): Learnable) {
    let index = item.index;
    let learn = move |enable: bool| {
        operate(vec![
            json!({ "action": "learn", "target": kind, "index": index, "enable": enable }),
        ])
    };
    let mut actions = if kind == "combination" {
        vec![Action::new(t("console_learn_trigger"), move || learn(true))]
    } else {
        vec![
            Action::new(t("console_learn_on"), move || learn(true)),
            Action::new(t("console_learn_off"), move || learn(false)),
        ]
    };
    if item.binding.is_some() {
        let clear = move || {
            operate(vec![
                json!({ "action": "clear_binding", "target": kind, "index": index }),
            ])
        };
        actions.push(Action::new(t("console_learn_clear"), clear).kind(ActionKind::Destructive));
    }
    let description = item.binding.map(|binding| format!("MIDI: {binding}"));
    open_dialog(Dialog::Actions {
        title: item.name,
        description,
        actions,
    });
}

/// What the lists consist of. They are only built again when this changes,
/// so that a tile stays the same element while it is being pressed.
#[derive(Clone, PartialEq)]
struct Shape {
    /// Stops, couplers, tremulants and divisionals of each manual.
    manuals: Vec<[usize; 4]>,
    generals: usize,
    switches: usize,
    has_combinations: bool,
    /// Places of the swell boxes that are listed.
    enclosures: Vec<usize>,
    perspectives: usize,
}

impl Shape {
    fn of(console: &Console) -> Self {
        let manuals = &console.manuals;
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
            has_combinations: console.has_stepper
                || !console.generals.is_empty()
                || manuals.iter().any(|m| !m.divisionals.is_empty()),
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
                open_learn_menu((kind, item));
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
        item.with(|item| {
            item.as_ref().and_then(|item| {
                item.binding
                    .as_ref()
                    .map(|binding| format!("MIDI: {binding}"))
            })
        })
    });
    let is_active =
        Signal::derive(move || item.with(|item| item.as_ref().is_some_and(|item| item.active)));
    view! {
        <Tile class="tile small" active=is_active title=binding on_tap=Callback::new(tap) on_long=long>
            {text}
        </Tile>
    }
}

fn plain_tile(
    class: &'static str,
    text: String,
    active: Signal<bool>,
    tap: impl Fn() + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <Tile class=class active=active on_tap=Callback::new(move |_| tap())>
            {text}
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
    let tremulant = move |at: usize| {
        let tremulant = part(move |c| {
            c.manuals
                .get(place)
                .and_then(|m| m.tremulants.get(at).cloned())
        });
        let tap = move |_| {
            if let Some(tremulant) = tremulant.get_untracked() {
                operate(vec![
                    json!({ "action": "toggle_tremulant", "id": tremulant.id }),
                ]);
            }
        };
        let is_active =
            Signal::derive(move || tremulant.with(|t| t.as_ref().is_some_and(|t| t.active)));
        view! {
            <Tile class="tile small" active=is_active on_tap=Callback::new(tap)>
                {move || tremulant.with(|t| t.as_ref().map(|t| t.name.clone()))}
            </Tile>
        }
    };
    view! {
        <section class="manual">
            <div class="manual-head">
                <h3 class:playing=move || is_playing.get() == Some(true)>{move || name.get()}</h3>
                <SelectBox
                    label=t("console_channel")
                    value=Signal::derive(move || {
                        channel.get().and_then(|(_, channel)| channel).map(|c| c.to_string()).unwrap_or_default()
                    })
                    choices=channels
                    on_select=set_channel
                />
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
                        <TileGroup title=t("console_tremulants")>{(0..tremulants).map(tremulant).collect_view()}</TileGroup>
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
        <div class="level">
            <span>{move || enclosure.get().map(|(_, name)| name)}</span>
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
        <div class="level">
            <label class="check">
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

fn controls(shape: Shape) -> impl IntoView {
    let console = store().console;
    let flag = move |pick: fn(&Console) -> bool| {
        Signal::derive(move || console.with(|c| c.as_ref().is_some_and(pick)))
    };
    let is_armed = flag(|c| c.capture_armed);
    let needs_reload = flag(|c| c.needs_reload);
    let is_direct = flag(|c| !c.organ_mode);
    let Shape {
        manuals,
        generals,
        switches,
        has_combinations,
        enclosures,
        perspectives,
    } = shape;

    view! {
        <div class="console" class:inactive=move || is_direct.get()>
            <TileGroup title=t("console_generals")>
                {(0..generals)
                    .map(|at| item_tile(Some("combination"), part(move |c| c.generals.get(at).cloned()), combination))
                    .collect_view()}
                {has_combinations
                    .then(|| {
                        plain_tile(
                            "tile small set",
                            t("console_set"),
                            is_armed,
                            move || operate(vec![json!({ "action": "set_capture", "on": !is_armed.get_untracked() })]),
                        )
                    })}
                {plain_tile("tile small", t("console_cancel"), false.into(), || operate(vec![json!({ "action": "cancel" })]))}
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
            <Show when=move || is_armed.get()>
                <p class="muted">{t("console_set_hint")}</p>
            </Show>
            <div class="manuals">
                {manuals.into_iter().enumerate().map(|(place, counts)| manual_card(place, counts)).collect_view()}
            </div>
        </div>
        <div class="console-extras">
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
                            <p class="muted">{t("console_perspective_hint")}</p>
                            {(0..perspectives).map(perspective_row).collect_view()}
                            <Show when=move || needs_reload.get()>
                                <div class="row">
                                    <button
                                        type="button"
                                        class="button primary"
                                        on:click=|_| attempt_spawn(api::post_empty("/console/reload"), "console_err_fmt", None)
                                    >
                                        {t("console_reload")}
                                    </button>
                                    <p class="muted">{t("console_reload_hint")}</p>
                                </div>
                            </Show>
                        </Card>
                    }
                })}
        </div>
        <p class="muted">{t("console_learn_hint")}</p>
    }
}

/// A choice between a few things, as buttons next to each other.
fn segment(
    text: String,
    is_chosen: Signal<bool>,
    is_disabled: Signal<bool>,
    choose: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="segment"
            aria-pressed=move || is_chosen.get().to_string()
            disabled=move || is_disabled.get()
            on:click=move |_| choose()
        >
            {text}
        </button>
    }
}

#[component]
pub fn ConsoleSection() -> impl IntoView {
    let s = store();
    let flag = move |pick: fn(&Console) -> bool| {
        Memo::new(move |_| s.console.with(|c| c.as_ref().is_some_and(pick)))
    };
    let is_known = Memo::new(move |_| s.console.with(Option::is_some));
    let is_available = flag(|c| c.available);
    let is_organ_mode = flag(|c| c.organ_mode);
    let shape = Memo::new(move |_| s.console.with(|c| c.as_ref().map(Shape::of)));
    let learning = Memo::new(move |_| {
        s.console.with(|c| {
            c.as_ref()
                .and_then(|c| c.learning.as_ref().map(|l| l.name.clone()))
        })
    });
    // The graphical console, if the organ draws one.
    let has_panels = Memo::new(move |_| {
        is_available.get()
            && is_organ_mode.get()
            && s.panels.with(|p| {
                p.as_ref()
                    .is_some_and(|p| p.available && !p.panels.is_empty())
            })
    });
    let panel_names = Memo::new(move |_| {
        s.panels
            .with(|p| {
                p.as_ref().map(|p| {
                    p.panels
                        .iter()
                        .map(|panel| panel.name.clone())
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default()
    });
    let shown_panel = Memo::new(move |_| {
        if !(has_panels.get() && s.graphical.get()) {
            return None;
        }
        s.panels.with(|p| {
            let panels = p.as_ref()?;
            Some(
                s.panel_index
                    .get()
                    .unwrap_or(panels.default_panel)
                    .min(panels.panels.len() - 1),
            )
        })
    });
    let choose_view = move |graphical: bool| {
        s.graphical.set(graphical);
        save_console_view(graphical);
    };

    view! {
        <SectionHead title=t("console_tab") hint=t("console_mode_hint") />
        <Show when=move || is_known.get()>
            <div class="toolbar">
                <fieldset class="segments">
                    <legend>{t("console_mode_label")}</legend>
                    {segment(
                        t("console_mode_organ"),
                        is_organ_mode.into(),
                        Signal::derive(move || !is_available.get()),
                        || set_organ_mode(true),
                    )}
                    {segment(
                        t("console_mode_direct"),
                        Signal::derive(move || !is_organ_mode.get()),
                        false.into(),
                        || set_organ_mode(false),
                    )}
                </fieldset>
                <Show when=move || has_panels.get()>
                    <fieldset class="segments">
                        <legend>{t("console_view_label")}</legend>
                        {segment(
                            t("console_view_controls"),
                            Signal::derive(move || !s.graphical.get()),
                            false.into(),
                            move || choose_view(false),
                        )}
                        {segment(t("console_view_console"), s.graphical.into(), false.into(), move || choose_view(true))}
                    </fieldset>
                </Show>
                <Show when=move || shown_panel.get().is_some() && panel_names.with(|names| names.len() > 1)>
                    <fieldset class="segments">
                        {move || {
                            panel_names
                                .get()
                                .into_iter()
                                .enumerate()
                                .map(|(index, name)| {
                                    segment(
                                        name,
                                        Signal::derive(move || shown_panel.get() == Some(index)),
                                        false.into(),
                                        move || s.panel_index.set(Some(index)),
                                    )
                                })
                                .collect_view()
                        }}
                    </fieldset>
                </Show>
            </div>
            {move || {
                learning
                    .get()
                    .map(|name| {
                        view! {
                            <output class="learning">
                                <span>{tf("console_learn_waiting", &[("name", &name)])}</span>
                                <button
                                    type="button"
                                    class="button secondary"
                                    on:click=|_| operate(vec![json!({ "action": "cancel_learn" })])
                                >
                                    {t("console_learn_cancel")}
                                </button>
                            </output>
                        }
                    })
            }}
            {move || {
                if !is_available.get() {
                    return view! { <p class="muted">{t("console_unavailable")}</p> }.into_any();
                }
                if let Some(index) = shown_panel.get()
                    && let Some(panels) = s.panels.get()
                {
                    return view! { <ConsolePanel panels=panels index=index /> }.into_any();
                }
                shape.get().map(controls).into_any()
            }}
        </Show>
    }
}
