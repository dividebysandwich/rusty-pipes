//! The web UI of Rusty Pipes. It runs in the browser as WebAssembly and
//! talks to the REST API and the WebSocket of the program.

mod atoms;
mod molecules;
mod organisms;
mod pages;
mod shared;
mod templates;

use crate::organisms::dialogs::Dialogs;
use crate::organisms::learn_dialog::LearnDialog;
use crate::organisms::loading_dialog::LoadingDialog;
use crate::organisms::toaster::Toaster;
use crate::pages::config::ConfigPage;
use crate::pages::play::PlayPage;
use crate::shared::api::Mode;
use crate::shared::{connection, media, store, theme};
use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

#[component]
fn App() -> impl IntoView {
    let s = store::Store::create();
    theme::watch_theme();
    media::watch(media::WIDE, s.is_wide);
    connection::refetch_all();
    connection::connect();
    // Both stay for as long as the page does.
    std::mem::forget(window_event_listener(ev::online, |_| {
        connection::reconnect_now()
    }));
    let on_show = Closure::<dyn FnMut()>::new(|| {
        if document().visibility_state() == web_sys::VisibilityState::Visible {
            connection::reconnect_now();
        }
    });
    let _ = document()
        .add_event_listener_with_callback("visibilitychange", on_show.as_ref().unchecked_ref());
    on_show.forget();

    view! {
        // Everything is built again when the language changes, so that the
        // texts don't have to be followed one by one.
        {move || {
            s.i18n
                .get()
                .map(|_| {
                    view! {
                        {move || match s.mode.get() {
                            Mode::Play => view! { <PlayPage /> }.into_any(),
                            Mode::Config => view! { <ConfigPage /> }.into_any(),
                            Mode::Idle | Mode::Unknown => ().into_any(),
                        }}
                        <Dialogs />
                        <LearnDialog />
                        <LoadingDialog />
                    }
                })
        }}
        <Toaster />
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    /// From the smallest parts to whole pages.
    const LEVELS: [&str; 6] = [
        "shared",
        "atoms",
        "molecules",
        "organisms",
        "templates",
        "pages",
    ];

    #[test]
    fn parts_only_use_their_own_level_and_those_below() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for (place, level) in LEVELS.iter().enumerate() {
            for file in fs::read_dir(source.join(level)).unwrap() {
                let path = file.unwrap().path();
                let text = fs::read_to_string(&path).unwrap();
                for above in &LEVELS[place + 1..] {
                    let is_used = text.contains(&format!("crate::{above}::"));
                    assert!(!is_used, "{} uses {above}", path.display());
                }
            }
        }
    }
}
