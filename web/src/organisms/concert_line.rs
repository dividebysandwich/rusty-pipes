use crate::shared::store::{store, t};
use leptos::prelude::*;

/// Where the running concert is, for the other tabs.
#[component]
pub fn ConcertLine() -> impl IntoView {
    let progress = Memo::new(move |_| {
        let concerts = store().concerts;
        concerts.with(|all| all.as_ref()?.find_progress())
    });
    move || {
        progress.get().map(|progress| {
            let current = progress.current.as_ref();
            let now = current.map(|step| format!("{} · {}", step.piece.name, step.section.name));
            let coming = match &progress.next {
                None => t("concert_finish"),
                Some(next) => {
                    let is_same = current.is_some_and(|step| step.place.entry == next.place.entry);
                    let piece = match is_same {
                        true => String::new(),
                        false => format!("{} · ", next.piece.name),
                    };
                    format!("{}: {piece}{}", t("combination_next"), next.section.name)
                }
            };
            view! {
                <button
                    type="button"
                    data-concert-line
                    title=t("tab_concert")
                    class="mb-2 block w-full min-w-0 border-b pb-2 text-left text-sm hover:text-primary-text"
                    on:click=|_| store().play_tab.set("concert".to_string())
                >
                    <span class="block truncate font-semibold">{now.unwrap_or_else(|| "—".to_string())}</span>
                    <span class="block truncate text-muted-foreground">{coming}</span>
                </button>
            }
        })
    }
}
