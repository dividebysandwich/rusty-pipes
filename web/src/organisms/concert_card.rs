use crate::atoms::button::{Button, Size, Variant};
use crate::molecules::drag_handle::move_entry;
use crate::molecules::entry_rows::{Row, entry_rows};
use crate::shared::api;
use crate::shared::api::{Concert, Concerts, Piece};
use crate::shared::concerts::{add_to_program, change_concert, change_concerts, describe_sections};
use crate::shared::store::{Action, Dialog, Run, close_dialog, open_dialog, store, t};
use leptos::prelude::*;
use lucide_leptos::{ChevronDown, ChevronRight, Pencil, Play, Plus, Trash, X};
use std::sync::Arc;

/// Links a piece to the concert, one that exists or a new one.
fn pick_piece(concert: u32) {
    let new = move || {
        open_dialog(Dialog::Piece {
            piece: None,
            concert: Some(concert),
        })
    };
    let pieces = store()
        .concerts
        .with_untracked(|all| all.as_ref().map(|all| all.pieces.clone()))
        .unwrap_or_default();
    if pieces.is_empty() {
        return new();
    }
    let link = |piece: Piece| Action::new(piece.name, move || add_to_program(concert, piece.id));
    let mut actions = vec![Action::new(t("piece_new"), new)];
    actions.extend(pieces.into_iter().map(link));
    open_dialog(Dialog::Menu {
        title: t("piece_add"),
        actions,
    });
}

fn rename(id: u32, name: &str) {
    open_dialog(Dialog::Name {
        title: t("concert_name"),
        label: None,
        description: name.to_string(),
        name: name.to_string(),
        max_number: None,
        on_save: Arc::new(move |name: String| {
            change_concert(id, |concert| concert.name = name);
            close_dialog();
        }),
    });
}

fn ask_to_delete(id: u32, name: &str) {
    open_dialog(Dialog::Confirm {
        question: format!("{}: {name}", t("concert_delete")),
        details: Some(t("concert_delete_hint")),
        confirm: t("concert_delete"),
        on_confirm: Arc::new(move |()| {
            change_concerts(api::delete(format!("/concerts/{id}")), "err_update_fmt")
        }),
    });
}

/// A concert, with its program while it is open.
pub fn concert_card(
    concert: &Concert,
    all: &Concerts,
    is_open: bool,
    on_toggle: Run,
) -> impl IntoView + use<> {
    let id = concert.id;
    let (renamed, unwanted) = (concert.name.clone(), concert.name.clone());
    let is_running = all.place.is_some_and(|place| place.concert == id);
    let has_sections = !all.list_steps(id).is_empty();
    let linked = concert.program.iter().enumerate().filter(|_| is_open);
    let linked = linked.filter_map(|(index, entry)| {
        let entry = *entry;
        let piece = all.find_piece(entry.piece)?.clone();
        let unlink = move |_| {
            change_concert(id, |concert| {
                // It may have been moved meanwhile
                let is_same = |at: &usize| concert.program.get(*at) == Some(&entry);
                let found = Some(index).filter(is_same);
                let found = found.or_else(|| concert.program.iter().position(|e| *e == entry));
                if let Some(at) = found {
                    concert.program.remove(at);
                }
            })
        };
        let tools = view! {
            <Button
                variant=Variant::Ghost
                size=Size::Icon
                attr:title=t("piece_unlink")
                attr:aria-label=format!("{}: {}", t("piece_unlink"), piece.name)
                on:click=unlink
            >
                <X size=18 />
            </Button>
        };
        Some(Row {
            id: format!("entry-{}", entry.id),
            name: piece.name.clone(),
            detail: describe_sections(&piece),
            on_select: Arc::new(move |()| {
                open_dialog(Dialog::Piece {
                    piece: Some(piece.clone()),
                    concert: None,
                })
            }),
            tools: tools.into_any(),
        })
    });
    let rows: Vec<_> = linked.collect();
    let on_move: Run<(usize, usize)> = Arc::new(move |(from, to)| {
        change_concert(id, |concert| {
            let count = concert.program.len();
            if from < count && to < count {
                concert.program = move_entry(std::mem::take(&mut concert.program), from, to);
            }
        })
    });
    let on_move = (rows.len() > 1).then(|| (t("manual_move"), on_move));
    let chevron = match is_open {
        true => view! { <ChevronDown size=16 /> }.into_any(),
        false => view! { <ChevronRight size=16 /> }.into_any(),
    };
    let add = is_open.then(|| {
        view! {
            <Button variant=Variant::Ghost class="gap-1.5 text-sm text-muted-foreground" on:click=move |_| pick_piece(id)>
                <Plus size=16 />
                {t("piece_add")}
            </Button>
        }
    });
    let start = (!is_running).then(|| {
        let start = move |_| {
            change_concerts(
                api::post_empty(format!("/concerts/{id}/start")),
                "err_update_fmt",
            )
        };
        view! {
            <Button variant=Variant::Primary class="ml-1 gap-1.5" disabled=!has_sections on:click=start>
                <Play size=16 />
                {t("concert_start")}
            </Button>
        }
    });
    let header = view! {
        <div class="flex flex-wrap items-center justify-end gap-x-1 py-1.5 pr-2 pl-3">
            <button
                type="button"
                aria-expanded=is_open.to_string()
                class="mr-auto flex min-w-0 items-center gap-2 py-1.5"
                on:click=move |_| on_toggle(())
            >
                <span class="flex-none text-muted-foreground">{chevron}</span>
                <span class="truncate font-semibold">{concert.name.clone()}</span>
            </button>
            {add}
            <Button
                variant=Variant::Ghost
                size=Size::Icon
                attr:title=t("concert_name")
                attr:aria-label=t("concert_name")
                on:click=move |_| rename(id, &renamed)
            >
                <Pencil size=18 />
            </Button>
            <Button
                variant=Variant::Ghost
                size=Size::Icon
                class="hover:enabled:text-destructive-text"
                attr:title=t("concert_delete")
                attr:aria-label=t("concert_delete")
                on:click=move |_| ask_to_delete(id, &unwanted)
            >
                <Trash size=18 />
            </Button>
            {start}
        </div>
    };
    view! { <div data-concert=id.to_string()>{entry_rows(header, rows, on_move)}</div> }
}
