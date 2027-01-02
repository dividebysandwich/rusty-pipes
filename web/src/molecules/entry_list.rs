use crate::atoms::button::{Button, Size, Variant};
use crate::molecules::entry_text::EntryText;
use leptos::prelude::*;
use lucide_leptos::X;

/// The part of an entry that can be tapped.
pub const ENTRY_MAIN: &str =
    "flex min-w-0 flex-1 items-center gap-3 px-4 py-3 text-left focus-visible:outline-none";

/// The frame of an entry.
pub fn entry_frame(is_current: bool) -> &'static str {
    if is_current {
        "flex items-center rounded-lg border border-primary bg-secondary"
    } else {
        "flex items-center rounded-lg border bg-card focus-within:border-primary hover:border-primary"
    }
}

/// A row of a list of organs.
pub struct Entry {
    pub name: String,
    pub detail: String,
    pub badge: Option<String>,
    pub on_select: Callback<()>,
    /// The text of the button that removes it, and what it does.
    pub removal: Option<(String, Callback<()>)>,
}

pub fn entry_list(entries: Vec<Entry>) -> impl IntoView {
    let row = |entry: Entry| {
        let Entry {
            name,
            detail,
            badge,
            on_select,
            removal,
        } = entry;
        let frame = entry_frame(badge.is_some());
        view! {
            <li class=frame>
                <button type="button" class=ENTRY_MAIN on:click=move |_| on_select.run(())>
                    <EntryText name=name detail=detail />
                    {badge
                        .map(|badge| {
                            view! {
                                <span class="flex-none text-xs font-bold tracking-wider text-primary-text uppercase">
                                    {badge}
                                </span>
                            }
                        })}
                </button>
                {removal
                    .map(|(label, remove)| {
                        view! {
                            <Button
                                variant=Variant::Ghost
                                size=Size::Icon
                                class="mr-2 text-muted-foreground hover:enabled:text-destructive-text"
                                attr:title=label.clone()
                                attr:aria-label=label
                                on:click=move |_| remove.run(())
                            >
                                <X size=18 />
                            </Button>
                        }
                    })}
            </li>
        }
    };
    view! { <ul class="flex flex-col gap-2">{entries.into_iter().map(row).collect_view()}</ul> }
}
