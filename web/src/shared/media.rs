//! What the browser tells about the screen and the system.

use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// Dark unless the system says otherwise.
pub const LIGHT: &str = "(prefers-color-scheme: light)";
/// From here on there is room for a panel next to the page, as for `lg:` of Tailwind.
pub const WIDE: &str = "(min-width: 64rem)";

fn find_query(query: &str) -> Option<web_sys::MediaQueryList> {
    window().match_media(query).ok().flatten()
}

pub fn matches(query: &str) -> bool {
    find_query(query).is_some_and(|query| query.matches())
}

/// Keeps the signal up to date for as long as the page is open.
pub fn watch(query: &'static str, signal: RwSignal<bool>) {
    let Some(list) = find_query(query) else {
        return;
    };
    let on_change = Closure::<dyn FnMut()>::new(move || signal.set(matches(query)));
    let _ = list.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
    on_change.forget();
}
