//! The web UI of Rusty Pipes. It runs in the browser as WebAssembly and
//! talks to the REST API and the WebSocket of the program.

mod api;
mod config;
mod connection;
mod console;
mod dialogs;
mod format;
mod panel;
mod panel_logic;
mod play;
mod store;
mod theme;
mod ui;

use api::Mode;
use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

#[component]
fn App() -> impl IntoView {
    let s = store::Store::create();
    theme::watch_theme();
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
                            Mode::Play => view! { <play::PlayPage /> }.into_any(),
                            Mode::Config => view! { <config::ConfigPage /> }.into_any(),
                            Mode::Idle | Mode::Unknown => ().into_any(),
                        }}
                        <dialogs::Dialogs />
                        <dialogs::LearnDialog />
                        <dialogs::LoadingDialog />
                    }
                })
        }}
        <dialogs::Toaster />
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
