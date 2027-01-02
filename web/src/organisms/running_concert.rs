use crate::atoms::button::{Button, Size, Variant};
use crate::shared::api;
use crate::shared::api::{CombinationButton, Concerts, PieceSection, Place};
use crate::shared::combinations::press;
use crate::shared::concerts::{Step, change_concerts, format_number};
use crate::shared::store::{Dialog, open_dialog, store, t, tf};
use leptos::prelude::*;
use lucide_leptos::{ChevronLeft, ChevronRight, Pencil};
use serde_json::json;
use std::sync::Arc;

const PART_HEAD: &str = "text-xs font-bold tracking-wider uppercase";

/// The name of the combination with that number, or None if there isn't one.
fn find_name(number: u16) -> Option<String> {
    store().combinations.with(|all| match all {
        Some(all) => all.find_saved(number).map(|saved| saved.name),
        // Not known yet
        None => Some(String::new()),
    })
}

fn ask_to_end(name: &str) {
    open_dialog(Dialog::Confirm {
        question: format!("{}: {name}", t("concert_end")),
        details: None,
        confirm: t("concert_end"),
        on_confirm: Arc::new(|()| change_concerts(api::delete("/concert-place"), "err_update_fmt")),
    });
}

fn go_to(place: Place) {
    change_concerts(api::put("/concert-place", json!(place)), "err_update_fmt");
}

/// Name and number of a section, and below it those of its combination.
fn section_lines(step: &Step, class: &'static str, number_class: &'static str) -> impl IntoView {
    let name = find_name(step.section.number);
    let is_missing = name.is_none();
    view! {
        <p class=format!("flex items-baseline gap-3 font-semibold {class}")>
            <span class="truncate">{step.section.name.clone()}</span>
            <span class=format!("tabular-nums {number_class}")>{format_number(step.section.number)}</span>
        </p>
        <p
            class="h-5 truncate text-sm"
            class:text-destructive-text=is_missing
            class:text-muted-foreground=!is_missing
        >
            {name.unwrap_or_else(|| t("section_empty"))}
        </p>
    }
}

/// The place in the concert, large enough to be read and tapped while playing.
#[component]
pub fn RunningConcert(is_editing: RwSignal<bool>) -> impl IntoView {
    let all = store().concerts;
    move || {
        let shown = all.with(|all| draw(all.as_ref()?));
        shown.map(|(head, body)| {
            let edit = view! {
                <Button
                    variant=Variant::Ghost
                    size=Size::Icon
                    class="aria-pressed:bg-secondary"
                    attr:title=t("concert_edit")
                    attr:aria-label=t("concert_edit")
                    attr:aria-pressed=move || is_editing.get().to_string()
                    on:click=move |_| is_editing.update(|is| *is = !*is)
                >
                    <Pencil size=18 />
                </Button>
            };
            let name = head.name.clone();
            view! {
                <section data-running-concert class="mb-4 rounded-lg border bg-card">
                    <div class="flex flex-wrap items-center gap-2 border-b py-2 pr-2 pl-4">
                        <h2 class="mr-auto min-w-0 truncate font-semibold">{head.name}</h2>
                        <span class="text-sm text-muted-foreground tabular-nums">{head.piece}</span>
                        {edit}
                        <Button variant=Variant::Secondary on:click=move |_| ask_to_end(&name)>
                            {t("concert_end")}
                        </Button>
                    </div>
                    {body}
                </section>
            }
        })
    }
}

struct Head {
    name: String,
    /// Which one of how many is played.
    piece: String,
}

fn draw(all: &Concerts) -> Option<(Head, AnyView)> {
    let progress = all.find_progress()?;
    let concert = all.find_concert(all.place?.concert)?;
    let current = progress.current;
    let next = progress.next;
    let shown = current.as_ref().or(next.as_ref());
    let entry = shown.or(progress.previous.as_ref())?.place.entry;
    let index = concert.program.iter().position(|e| e.id == entry)?;
    let count = concert.program.len();
    let head = Head {
        name: concert.name.clone(),
        piece: tf(
            "concert_piece_fmt",
            &[("num", &(index + 1)), ("count", &count)],
        ),
    };

    let now = match &current {
        Some(step) => view! {
            <p class="truncate text-muted-foreground">{step.piece.name.clone()}</p>
            {section_lines(step, "text-3xl", "text-primary-text")}
        }
        .into_any(),
        None => view! { <p class="text-3xl font-semibold">"—"</p> }.into_any(),
    };
    let coming = next.as_ref();
    let coming_piece = coming.map_or_else(|| t("concert_finish"), |step| step.piece.name.clone());
    let current_place = current.as_ref().map(|step| step.place);
    let pieces = concert.program.iter().enumerate().map(|(at, entry)| {
        let piece = all.find_piece(entry.piece);
        let sections = piece.into_iter().flat_map(|piece| &piece.sections);
        let sections = sections.map(|section| {
            let place = Place {
                concert: concert.id,
                entry: entry.id,
                section: section.id,
            };
            let name = find_name(section.number);
            let PieceSection {
                name: text, number, ..
            } = section.clone();
            let is_now = current_place == Some(place);
            let class = match name.is_none() {
                true => "max-w-full gap-2 border-dashed border-destructive!",
                false => "max-w-full gap-2",
            };
            view! {
                <Button
                    variant=if is_now { Variant::Primary } else { Variant::Outline }
                    class=class
                    attr:aria-current=is_now.then_some("step")
                    attr:title=name.unwrap_or_else(|| t("section_empty"))
                    on:click=move |_| go_to(place)
                >
                    <span class="truncate">{text}</span>
                    <span class="tabular-nums opacity-70">{format_number(number)}</span>
                </Button>
            }
        });
        view! {
            <li class="px-4 py-3" class:bg-secondary=at == index>
                <p class="mb-1.5 font-semibold">
                    <span class="mr-2 text-muted-foreground tabular-nums">{at + 1}</span>
                    {piece.map(|piece| piece.name.clone())}
                </p>
                <div class="flex flex-wrap gap-1.5">{sections.collect_view()}</div>
            </li>
        }
    });
    let body = view! {
        <div class="grid gap-4 p-4 sm:grid-cols-2">
            <div data-now class="min-w-0">
                <p class=format!("{PART_HEAD} text-primary-text")>{t("concert_now")}</p>
                {now}
            </div>
            <div data-next class="min-w-0">
                <p class=format!("{PART_HEAD} text-muted-foreground")>{t("combination_next")}</p>
                <p class="truncate text-muted-foreground">{coming_piece}</p>
                {coming.map(|step| section_lines(step, "text-xl", ""))}
            </div>
        </div>
        <div class="flex gap-2 px-4 pb-4">
            <Button
                variant=Variant::Secondary
                size=Size::Tall
                class="flex-1 gap-1"
                disabled=progress.previous.is_none()
                on:click=|_| press(CombinationButton::Previous)
            >
                <ChevronLeft size=24 />
                <span class="max-sm:sr-only">{t("combination_previous")}</span>
            </Button>
            <Button
                variant=Variant::Primary
                size=Size::Tall
                class="flex-3 gap-1"
                disabled=next.is_none()
                on:click=|_| press(CombinationButton::Next)
            >
                {t("combination_next")}
                <ChevronRight size=24 />
            </Button>
        </div>
        <ol class="divide-y border-t">{pieces.collect_view()}</ol>
    };
    Some((head, body.into_any()))
}
