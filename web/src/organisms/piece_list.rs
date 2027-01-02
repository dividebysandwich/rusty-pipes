use crate::atoms::button::{Button, Size, Variant};
use crate::molecules::entry_rows::{Row, entry_rows};
use crate::shared::api;
use crate::shared::api::Piece;
use crate::shared::concerts::{change_concerts, describe_sections};
use crate::shared::store::{Dialog, open_dialog, store, t};
use leptos::prelude::*;
use lucide_leptos::{Plus, Trash};
use std::sync::Arc;

fn ask_to_delete(id: u32, name: &str) {
    open_dialog(Dialog::Confirm {
        question: format!("{}: {name}", t("piece_delete")),
        details: Some(t("piece_delete_hint")),
        confirm: t("piece_delete"),
        on_confirm: Arc::new(move |()| {
            change_concerts(api::delete(format!("/pieces/{id}")), "err_update_fmt")
        }),
    });
}

fn row(piece: Piece) -> Row {
    let (id, name) = (piece.id, piece.name.clone());
    let label = format!("{}: {name}", t("piece_delete"));
    let unwanted = name.clone();
    let tools = view! {
        <Button
            variant=Variant::Ghost
            size=Size::Icon
            class="hover:enabled:text-destructive-text"
            attr:title=t("piece_delete")
            attr:aria-label=label
            on:click=move |_| ask_to_delete(id, &unwanted)
        >
            <Trash size=18 />
        </Button>
    };
    Row {
        id: format!("piece-{id}"),
        name,
        detail: describe_sections(&piece),
        on_select: Arc::new(move |()| {
            open_dialog(Dialog::Piece {
                piece: Some(piece.clone()),
                concert: None,
            })
        }),
        tools: tools.into_any(),
    }
}

/// All pieces. Concerts only link to them.
#[component]
pub fn PieceList() -> impl IntoView {
    let pieces = Memo::new(move |_| {
        let concerts = store().concerts;
        concerts.with(|all| all.as_ref().map(|all| all.pieces.clone()))
    });
    let header = || {
        let add = |_| {
            open_dialog(Dialog::Piece {
                piece: None,
                concert: None,
            })
        };
        view! {
            <div class="py-1.5 pr-2 pl-4">
                <div class="flex flex-wrap items-center justify-between gap-x-1">
                    <h3 class="py-1.5 font-semibold">{t("pieces")}</h3>
                    <Button variant=Variant::Ghost class="gap-1.5 text-sm text-muted-foreground" on:click=add>
                        <Plus size=16 />
                        {t("piece_new")}
                    </Button>
                </div>
                <p class="pr-2 pb-1.5 text-sm text-muted-foreground">{t("pieces_hint")}</p>
            </div>
        }
    };
    view! {
        <div data-pieces>
            {move || {
                let rows = pieces.get().unwrap_or_default().into_iter().map(row);
                entry_rows(header(), rows.collect(), None)
            }}
        </div>
    }
}
