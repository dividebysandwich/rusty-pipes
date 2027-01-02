//! The keyboards and swell pedals, arranged as on a console. They can be played here, and real
//! ones can be assigned to them.

use crate::atoms::button::{Button, Size, Variant};
use crate::molecules::color_marks::ColorMarks;
use crate::molecules::drag_handle::{DragHandle, move_entry};
use crate::molecules::keyboard_picture::KeyboardPicture;
use crate::molecules::pedal_picture::PedalPicture;
use crate::organisms::added_manuals::{add_manual_button, edit_manual_button};
use crate::organisms::console_tiles::part;
use crate::organisms::crescendo::{add_pedal_button, edit_pedal_button};
use crate::organisms::generals::{divisionals, generals};
use crate::organisms::learn_dialog::{LearnDialog, Target, create_learning};
use crate::shared::api::{Console, Enclosure, Manual};
use crate::shared::connection::{operate, save_order};
use crate::shared::keys::{SHARED_COLOR, color_of};
use crate::shared::pedal::{PedalScale, create_pedal_mover};
use crate::shared::store::{store, t};
use leptos::prelude::*;
use lucide_leptos::{Undo2, X};
use serde_json::json;

/// What is drawn. The pictures are only built again when this changes, so that a key stays
/// the same element while it is being held.
#[derive(Clone, PartialEq)]
struct Shape {
    /// From top to bottom.
    manuals: Vec<Keyboard>,
    pedalboards: Vec<Keyboard>,
    /// From left to right.
    pedals: Vec<Pedal>,
    /// Combinations of the whole organ that come with it.
    generals: usize,
}

#[derive(Clone, PartialEq)]
struct Keyboard {
    place: usize,
    index: usize,
    is_pedal: bool,
    /// Its ID if the player has added it.
    added: Option<String>,
    first_note: u8,
    key_count: u8,
    /// Those that come with the organ.
    divisionals: usize,
}

#[derive(Clone, PartialEq)]
struct Pedal {
    place: usize,
    index: usize,
    manuals: Vec<usize>,
    crescendo: Option<CrescendoPedal>,
}

#[derive(Clone, PartialEq)]
struct CrescendoPedal {
    id: String,
    /// By the player.
    is_added: bool,
}

impl Shape {
    fn of(console: &Console) -> Self {
        let to_keyboard = |(place, manual): (usize, &Manual)| Keyboard {
            place,
            index: manual.index,
            is_pedal: manual.is_pedal,
            added: manual.is_added.then(|| manual.id.clone()),
            divisionals: manual.divisionals.len(),
            first_note: manual.first_note,
            key_count: manual.key_count,
        };
        let keyboards = console.manuals.iter().enumerate().map(to_keyboard);
        let (pedalboards, mut manuals): (Vec<_>, Vec<_>) = keyboards.partition(|k| k.is_pedal);
        let place_in = |order: &[usize], index: usize| order.iter().position(|i| *i == index);
        manuals.sort_by_key(|k| std::cmp::Reverse(place_in(&console.manual_order, k.index)));
        let to_pedal = |(place, enclosure): (usize, &Enclosure)| Pedal {
            place,
            index: enclosure.index,
            manuals: enclosure.manuals.clone(),
            crescendo: enclosure.crescendo.as_ref().map(|_| CrescendoPedal {
                id: enclosure.id.clone(),
                is_added: enclosure.is_added,
            }),
        };
        let enclosures = console.enclosures.iter().enumerate();
        let pedals = enclosures.filter(|(_, e)| console.pedal_order.contains(&e.index));
        let mut pedals: Vec<Pedal> = pedals.map(to_pedal).collect();
        pedals.sort_by_key(|p| place_in(&console.pedal_order, p.index));
        Self {
            manuals,
            pedalboards,
            pedals,
            generals: console.generals.len(),
        }
    }
}

/// A keyboard or pedal: a tap on its name waits for the real one.
#[component]
fn InputRow(
    target: Target,
    colors: Vec<&'static str>,
    #[prop(into)] name: Signal<Option<String>>,
    /// The real keyboard or pedal that plays it.
    input: Memo<Option<String>>,
    learn: Callback<(Target, String)>,
    /// A small button beside the name.
    #[prop(optional_no_strip)]
    tool: Option<AnyView>,
    /// Moves it to another place, if there are several.
    #[prop(optional_no_strip)]
    on_move: Option<Callback<(usize, usize)>>,
    /// Below the picture.
    #[prop(optional_no_strip)]
    buttons: Option<AnyView>,
    children: Children,
) -> impl IntoView {
    let clear = move |_| {
        operate(vec![
            json!({ "action": "clear_binding", "target": target.kind, "index": target.index }),
        ])
    };
    let is_assigned = move || input.with(Option::is_some);
    let fixed_count = u8::from(tool.is_some()) + u8::from(on_move.is_some());
    let padding = move || {
        let count = fixed_count + u8::from(is_assigned());
        format!("{}rem", 2.25 * f64::from(count))
    };
    let handle_id = format!("move-{}-{}", target.kind, target.index);
    let handle_name = Signal::derive(move || name.get().unwrap_or_default());
    view! {
        <li class="relative min-w-0 flex-1 ring-primary ring-inset last:rounded-b-lg data-dragged:z-10 data-dragged:bg-card data-dragged:shadow-xl data-dragged:ring-1 has-[>button:focus-visible]:ring-1 has-[>button:hover]:ring-1">
            <button
                type="button"
                class="block w-full cursor-pointer px-4 py-3 text-left outline-none"
                on:click=move |_| learn.run((target, name.get_untracked().unwrap_or_default()))
            >
                <span class="flex items-center gap-3" style:padding-right=padding>
                    {(!colors.is_empty()).then(|| view! { <ColorMarks colors=colors /> })}
                    <span class="flex min-w-0 flex-1 flex-wrap items-baseline justify-between gap-x-4">
                        <span class="block max-w-full truncate text-base font-semibold">{move || name.get()}</span>
                        <span class="block max-w-full truncate text-sm text-muted-foreground">
                            {move || input.get().unwrap_or_else(|| t("keyboards_not_assigned"))}
                        </span>
                    </span>
                </span>
            </button>
            <div class="flex justify-center px-4 pb-3">{children()}</div>
            {buttons}
            <span class="absolute top-1.5 right-2 flex text-muted-foreground">
                {tool}
                <Show when=is_assigned>
                    <Button
                        variant=Variant::Ghost
                        size=Size::Icon
                        class="hover:bg-destructive! hover:text-white"
                        attr:title=t("console_learn_clear")
                        attr:aria-label=t("console_learn_clear")
                        on:click=clear
                    >
                        <X size=18 />
                    </Button>
                </Show>
                {on_move.map(|on_move| view! { <DragHandle id=handle_id label=t("manual_move") name=handle_name on_move=on_move /> })}
            </span>
        </li>
    }
}

fn keyboard_row(
    keyboard: Keyboard,
    learn: Callback<(Target, String)>,
    on_move: Option<Callback<(usize, usize)>>,
) -> impl IntoView {
    let Keyboard {
        place,
        index,
        is_pedal,
        added,
        first_note,
        key_count,
        divisionals: own_count,
    } = keyboard;
    let name = part(move |c| c.manuals.get(place).map(|m| m.short_name.clone()));
    let held = Memo::new(move |_| {
        let keys = store().held_keys;
        keys.with(|held| held.get(index).cloned().unwrap_or_default())
    });
    let input = part(move |c| c.manuals.get(place).and_then(|m| m.keyboard.clone()));
    let target = Target {
        kind: "manual",
        index,
    };
    let title = Signal::derive(move || name.get().unwrap_or_default());
    let tool = added.map(|id| edit_manual_button(id, title).into_any());
    let buttons = divisionals(place, index, own_count, title).into_any();
    view! {
        <InputRow
            target=target
            colors=vec![color_of(index)]
            name=name
            input=input
            learn=learn
            tool=tool
            on_move=on_move
            buttons=Some(buttons)
        >
            <KeyboardPicture
                manual=index
                first_note=first_note
                key_count=key_count
                is_pedal=is_pedal
                color=color_of(index)
                held=held
            />
        </InputRow>
    }
}

fn pedal_row(
    pedal: Pedal,
    learn: Callback<(Target, String)>,
    on_move: Option<Callback<(usize, usize)>>,
) -> impl IntoView {
    let Pedal {
        place,
        index,
        manuals,
        crescendo,
    } = pedal;
    let name = part(move |c| c.enclosures.get(place).map(|e| e.label.clone()));
    let input = part(move |c| c.enclosures.get(place).and_then(|e| e.pedal.clone()));
    let target = Target {
        kind: "enclosure",
        index,
    };
    let position = Signal::derive(move || {
        store().console.with(|c| {
            let enclosure = c.as_ref().and_then(|c| c.enclosures.get(place));
            enclosure.map_or(0.0, |e| e.position)
        })
    });
    let move_pedal = create_pedal_mover();
    let scale = part(move |c| Some(c.enclosures.get(place)?.crescendo.as_ref()?.scale.clone()));
    let scale = Signal::derive(move || PedalScale(scale.get()));
    let colors: Vec<&'static str> = match crescendo {
        Some(_) => vec![SHARED_COLOR],
        None => manuals.into_iter().map(color_of).collect(),
    };
    let title = Signal::derive(move || name.get().unwrap_or_default());
    let tool = crescendo.map(|pedal| edit_pedal_button(pedal.id, pedal.is_added, title));
    let color = match colors.as_slice() {
        [only] => only,
        _ => "var(--primary)",
    };
    view! {
        <InputRow target=target colors=colors name=name input=input learn=learn tool=tool on_move=on_move>
            <PedalPicture
                label=title
                position=position
                scale=scale
                on_move=Callback::new(move |position: f64| move_pedal(index, position))
                color=color
            />
        </InputRow>
    }
}

fn set_manual_order(order: Vec<usize>) {
    let id_of = |c: &Console, index: usize| Some(c.manuals.get(index)?.id.clone());
    save_order("/console/manuals/order", order, id_of, |c| {
        &mut c.manual_order
    });
}

fn set_pedal_order(order: Vec<usize>) {
    let id_of = |c: &Console, index: usize| Some(c.enclosures.get(index)?.id.clone());
    save_order("/console/pedals/order", order, id_of, |c| {
        &mut c.pedal_order
    });
}

/// The title of a list, with a button to bring back its usual order if it has another one.
fn list_head(
    title: &'static str,
    hint: Option<&'static str>,
    is_moved: bool,
    reset: fn(Vec<usize>),
    tool: Option<AnyView>,
) -> impl IntoView {
    view! {
        <div class="py-1.5 pr-2 pl-4">
            <div class="flex flex-wrap items-center justify-end gap-x-1">
                <h2 class="mr-auto py-1.5 text-base font-semibold">{t(title)}</h2>
                {is_moved
                    .then(|| {
                        view! {
                            <Button
                                variant=Variant::Ghost
                                class="gap-1.5 text-sm text-muted-foreground"
                                on:click=move |_| reset(Vec::new())
                            >
                                <Undo2 size=16 />
                                {t("manual_order_reset")}
                            </Button>
                        }
                    })} {tool}
            </div>
            {hint.map(|hint| view! { <p class="pr-2 pb-1.5 text-sm text-muted-foreground">{t(hint)}</p> })}
        </div>
    }
}

fn console(shape: Shape, learn: Callback<(Target, String)>) -> impl IntoView {
    let Shape {
        manuals,
        pedalboards,
        pedals,
        generals: general_count,
    } = shape;
    const CARD: &str = "divide-y rounded-lg border bg-card";
    let manual_count = manuals.len();
    let from_above: Vec<usize> = manuals.iter().map(|m| m.index).collect();
    let pedal_order: Vec<usize> = pedals.iter().map(|p| p.index).collect();
    let are_manuals_moved = !from_above.is_sorted_by(|a, b| a > b);
    let are_pedals_moved = !pedal_order.is_sorted();
    let move_manual = (manual_count > 1).then(|| {
        Callback::new(move |(from, to)| {
            let mut order = move_entry(from_above.clone(), from, to);
            order.reverse();
            set_manual_order(order);
        })
    });
    let move_pedal = (pedals.len() > 1).then(|| {
        Callback::new(move |(from, to)| {
            set_pedal_order(move_entry(pedal_order.clone(), from, to));
        })
    });
    let manual = move |keyboard| keyboard_row(keyboard, learn, move_manual);
    let pedalboard = move |keyboard| keyboard_row(keyboard, learn, None);
    let pedal = move |pedal| pedal_row(pedal, learn, move_pedal);
    let add = Some(add_manual_button(manual_count).into_any());
    view! {
        <div class="flex flex-col gap-2">
            {(manual_count + pedalboards.len() > 0)
                .then(|| {
                    view! {
                        <section class=CARD>
                            {list_head("manuals", Some("keyboards_hint"), are_manuals_moved, set_manual_order, add)}
                            <ul class="divide-y empty:hidden">{manuals.into_iter().map(manual).collect_view()}</ul>
                        </section>
                    }
                })}
            {generals(general_count)}
            {(manual_count + pedals.len() > 0)
                .then(|| {
                    view! {
                        <section class=CARD>
                            {list_head("pedals", None, are_pedals_moved, set_pedal_order, Some(add_pedal_button().into_any()))}
                            <ul class="flex flex-col divide-y empty:hidden sm:flex-row sm:divide-x sm:divide-y-0">
                                {pedals.into_iter().map(pedal).collect_view()}
                            </ul>
                        </section>
                    }
                })}
            {(!pedalboards.is_empty())
                .then(|| view! { <ul class=CARD>{pedalboards.into_iter().map(pedalboard).collect_view()}</ul> })}
        </div>
    }
}

#[component]
pub fn KeyboardsSection() -> impl IntoView {
    let shape = Memo::new(move |_| store().console.with(|c| c.as_ref().map(Shape::of)));
    let learning = create_learning();
    view! {
        <LearnDialog learning=learning />
        {move || shape.get().map(|shape| console(shape, learning.start))}
    }
}
