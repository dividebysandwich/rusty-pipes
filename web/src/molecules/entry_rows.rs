use crate::molecules::drag_handle::DragHandle;
use crate::molecules::entry_list::ENTRY_MAIN;
use crate::molecules::entry_text::EntryText;
use crate::shared::store::Run;
use leptos::prelude::*;

/// A row in a card with others.
pub struct Row {
    /// Stays the same wherever the row is.
    pub id: String,
    pub name: String,
    pub detail: String,
    pub on_select: Run,
    /// The buttons after it.
    pub tools: AnyView,
}

/// A card with a heading and rows, which can be moved if there is something to call then.
/// `on_move` gets the text of the handles, and the place of a row and the one it is moved to.
pub fn entry_rows(
    header: impl IntoView,
    rows: Vec<Row>,
    on_move: Option<(String, Run<(usize, usize)>)>,
) -> impl IntoView {
    let row = |row: Row| {
        let Row {
            id,
            name,
            detail,
            on_select,
            tools,
        } = row;
        let handle = on_move.clone().map(|(label, on_move)| {
            let name = name.clone();
            let on_move = Callback::new(move |places| on_move(places));
            view! { <DragHandle id=format!("move-{id}") label=label name=Signal::stored(name) on_move=on_move /> }
        });
        view! {
            <li class="flex items-center pr-2 ring-primary ring-inset last:rounded-b-lg data-dragged:relative data-dragged:z-10 data-dragged:bg-card data-dragged:shadow-xl data-dragged:ring-1 has-[>button:first-child:focus-visible]:ring-1 has-[>button:first-child:hover]:ring-1">
                <button type="button" class=ENTRY_MAIN on:click=move |_| on_select(())>
                    <EntryText name=name detail=detail />
                </button>
                {tools}
                {handle}
            </li>
        }
    };
    let rows: Vec<_> = rows.into_iter().map(row).collect();
    let list = (!rows.is_empty()).then(|| view! { <ul class="divide-y">{rows}</ul> });
    view! { <div class="divide-y rounded-lg border bg-card">{header.into_any()} {list}</div> }
}
