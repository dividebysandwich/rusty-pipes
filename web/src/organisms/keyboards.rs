//! The keyboards and swell pedals, arranged as on a console. They can be played here, and real
//! ones can be assigned to them.

use crate::atoms::button::{Button, Size, Variant};
use crate::molecules::color_marks::ColorMarks;
use crate::molecules::keyboard_picture::KeyboardPicture;
use crate::molecules::pedal_picture::PedalPicture;
use crate::organisms::console_tiles::part;
use crate::organisms::learn_dialog::{LearnDialog, Target, create_learning};
use crate::shared::api::{Console, Enclosure, Manual};
use crate::shared::connection::operate;
use crate::shared::keys::color_of;
use crate::shared::pedal::create_pedal_mover;
use crate::shared::store::{store, t};
use leptos::prelude::*;
use lucide_leptos::X;
use serde_json::json;

/// What is drawn. The pictures are only built again when this changes, so that a key stays
/// the same element while it is being held.
#[derive(Clone, PartialEq)]
struct Shape {
    /// From top to bottom.
    manuals: Vec<Keyboard>,
    pedalboards: Vec<Keyboard>,
    pedals: Vec<Pedal>,
}

#[derive(Clone, PartialEq)]
struct Keyboard {
    place: usize,
    index: usize,
    is_pedal: bool,
    first_note: u8,
    key_count: u8,
}

#[derive(Clone, PartialEq)]
struct Pedal {
    place: usize,
    index: usize,
    manuals: Vec<usize>,
}

impl Shape {
    fn of(console: &Console) -> Self {
        let to_keyboard = |(place, manual): (usize, &Manual)| Keyboard {
            place,
            index: manual.index,
            is_pedal: manual.is_pedal,
            first_note: manual.first_note,
            key_count: manual.key_count,
        };
        let keyboards = console.manuals.iter().enumerate().map(to_keyboard);
        let (pedalboards, mut manuals): (Vec<_>, Vec<_>) = keyboards.partition(|k| k.is_pedal);
        manuals.reverse();
        let to_pedal = |(place, enclosure): (usize, &Enclosure)| Pedal {
            place,
            index: enclosure.index,
            manuals: enclosure.manuals.clone(),
        };
        let enclosures = console.enclosures.iter().enumerate();
        let pedals = enclosures.filter(|(_, e)| !e.unlisted).map(to_pedal);
        Self {
            manuals,
            pedalboards,
            pedals: pedals.collect(),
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
    children: Children,
) -> impl IntoView {
    let clear = move |_| {
        operate(vec![
            json!({ "action": "clear_binding", "target": target.kind, "index": target.index }),
        ])
    };
    let is_assigned = move || input.with(Option::is_some);
    view! {
        <li class="relative min-w-0 flex-1 ring-primary ring-inset last:rounded-b-lg has-[>button:focus-visible]:ring-1 has-[>button:hover]:ring-1">
            <button
                type="button"
                class="block w-full cursor-pointer px-4 py-3 text-left outline-none"
                on:click=move |_| learn.run((target, name.get_untracked().unwrap_or_default()))
            >
                <span class="flex items-center gap-3" class=(["pr-9"], is_assigned)>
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
            <span class="absolute top-1.5 right-2 flex text-muted-foreground">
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
            </span>
        </li>
    }
}

fn keyboard_row(keyboard: Keyboard, learn: Callback<(Target, String)>) -> impl IntoView {
    let Keyboard {
        place,
        index,
        is_pedal,
        first_note,
        key_count,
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
    view! {
        <InputRow target=target colors=vec![color_of(index)] name=name input=input learn=learn>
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

fn pedal_row(pedal: Pedal, learn: Callback<(Target, String)>) -> impl IntoView {
    let Pedal {
        place,
        index,
        manuals,
    } = pedal;
    let name = part(move |c| c.enclosures.get(place).map(|e| e.label.clone()));
    let input = part(move |c| c.enclosures.get(place).and_then(|e| e.pedal.clone()));
    let target = Target {
        kind: "enclosure",
        index,
    };
    let percent = Signal::derive(move || {
        store().console.with(|c| {
            let enclosure = c.as_ref().and_then(|c| c.enclosures.get(place));
            enclosure.map_or(0.0, |e| (e.position * 100.0).round())
        })
    });
    let move_pedal = create_pedal_mover();
    let colors: Vec<&'static str> = manuals.into_iter().map(color_of).collect();
    let color = match colors.as_slice() {
        [only] => only,
        _ => "var(--primary)",
    };
    view! {
        <InputRow target=target colors=colors name=name input=input learn=learn>
            <PedalPicture
                label=Signal::derive(move || name.get().unwrap_or_default())
                percent=percent
                on_move=Callback::new(move |percent: f64| move_pedal(index, percent / 100.0))
                color=color
            />
        </InputRow>
    }
}

fn console(shape: Shape, learn: Callback<(Target, String)>) -> impl IntoView {
    let Shape {
        manuals,
        pedalboards,
        pedals,
    } = shape;
    const CARD: &str = "divide-y rounded-lg border bg-card";
    const TITLE: &str = "mr-auto py-1.5 text-base font-semibold";
    let keyboard = move |keyboard| keyboard_row(keyboard, learn);
    let pedal = move |pedal| pedal_row(pedal, learn);
    view! {
        <div class="flex flex-col gap-2">
            {(!manuals.is_empty())
                .then(|| {
                    view! {
                        <section class=CARD>
                            <div class="py-1.5 pr-2 pl-4">
                                <h2 class=TITLE>{t("manuals")}</h2>
                                <p class="pr-2 pb-1.5 text-sm text-muted-foreground">{t("keyboards_hint")}</p>
                            </div>
                            <ul class="divide-y">{manuals.into_iter().map(keyboard).collect_view()}</ul>
                        </section>
                    }
                })}
            {(!pedals.is_empty())
                .then(|| {
                    view! {
                        <section class=CARD>
                            <div class="py-1.5 pr-2 pl-4">
                                <h2 class=TITLE>{t("pedals")}</h2>
                            </div>
                            <ul class="flex flex-col divide-y sm:flex-row sm:divide-x sm:divide-y-0">
                                {pedals.into_iter().map(pedal).collect_view()}
                            </ul>
                        </section>
                    }
                })}
            {(!pedalboards.is_empty())
                .then(|| view! { <ul class=CARD>{pedalboards.into_iter().map(keyboard).collect_view()}</ul> })}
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
