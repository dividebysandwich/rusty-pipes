use crate::atoms::button::{Button, Variant};
use crate::molecules::section_head::SectionHead;
use crate::organisms::concert_card::concert_card;
use crate::organisms::piece_list::PieceList;
use crate::organisms::running_concert::RunningConcert;
use crate::shared::api;
use crate::shared::api::{AddedConcertPart, Concert};
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{Dialog, attempt, close_dialog, open_dialog, store, t};
use leptos::prelude::*;
use leptos::task::spawn_local;
use lucide_leptos::Plus;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Which concert is open.
#[derive(Clone, Copy, PartialEq)]
enum Opened {
    /// The one that is most likely wanted.
    Likely,
    Chosen(Option<u32>),
}

#[component]
pub fn ConcertsSection() -> impl IntoView {
    let concerts = store().concerts;
    let is_editing = RwSignal::new(false);
    let opened = RwSignal::new(Opened::Likely);
    let is_running =
        Memo::new(move |_| concerts.with(|all| all.as_ref().is_some_and(|a| a.place.is_some())));
    let add = move |_| {
        // Another tap would add it twice
        let is_saving = Arc::new(AtomicBool::new(false));
        open_dialog(Dialog::Name {
            title: t("concert_add"),
            label: Some(t("concert_name")),
            description: t("concerts_hint"),
            name: String::new(),
            max_number: None,
            on_save: Arc::new(move |name: String| {
                let is_saving = is_saving.clone();
                if is_saving.swap(true, Ordering::Relaxed) {
                    return;
                }
                spawn_local(async move {
                    let request =
                        api::post_for::<AddedConcertPart>("/concerts", json!({ "name": name }));
                    if let Some(added) = attempt(request, "err_save_fmt", None).await {
                        // The tab may be gone
                        let _ = opened.try_set(Opened::Chosen(Some(added.id)));
                        close_dialog();
                        refresh(Resource::Concerts);
                    }
                    is_saving.store(false, Ordering::Relaxed);
                });
            }),
        })
    };
    let cards = move || {
        concerts.with(|all| {
            let all = all.as_ref()?;
            let open = match opened.get() {
                Opened::Chosen(id) => id,
                Opened::Likely => {
                    let running = all.place.map(|place| place.concert);
                    running.or(all.concerts.last().map(|concert| concert.id))
                }
            };
            let card = |concert: &Concert| {
                let id = concert.id;
                let is_open = open == Some(id);
                let toggle = move |()| opened.set(Opened::Chosen((!is_open).then_some(id)));
                concert_card(concert, all, is_open, Arc::new(toggle))
            };
            Some(all.concerts.iter().map(card).collect_view())
        })
    };
    let is_listed = Memo::new(move |_| !is_running.get() || is_editing.get());
    view! {
        <Show when=move || is_running.get()>
            <RunningConcert is_editing=is_editing />
        </Show>
        <Show when=move || is_listed.get()>
            <div data-concert-lists class="flex flex-col gap-2">
                <SectionHead title=t("concerts") hint=t("concerts_hint")>
                    <Button variant=Variant::Secondary class="gap-1.5" on:click=add>
                        <Plus size=16 />
                        {t("concert_add")}
                    </Button>
                </SectionHead>
                {cards}
                <div class="mt-4">
                    <PieceList />
                </div>
            </div>
        </Show>
    }
}
