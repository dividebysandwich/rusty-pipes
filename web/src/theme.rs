//! The theme of the page: light, dark or that of the system. The browser
//! remembers it. Before the first paint, a script in `index.html` does the same.

use crate::store::{local_storage, store};
use leptos::ev;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

const KEY: &str = "theme";

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The theme of the system for anything unknown.
    pub fn from_id(id: &str) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|theme| theme.id() == id).unwrap_or_default()
    }

    /// The theme that was chosen in this browser.
    pub fn read() -> Self {
        local_storage()
            .and_then(|storage| storage.get_item(KEY).ok().flatten())
            .map_or(Self::default(), |id| Self::from_id(&id))
    }
}

fn system_query() -> Option<web_sys::MediaQueryList> {
    let query = window().match_media("(prefers-color-scheme: dark)");
    query.ok().flatten()
}

pub fn is_system_dark() -> bool {
    system_query().is_none_or(|query| query.matches())
}

pub fn is_dark() -> bool {
    let s = store();
    match s.theme.get() {
        Theme::System => s.is_system_dark.get(),
        theme => theme == Theme::Dark,
    }
}

pub fn change_theme(theme: Theme) {
    if let Some(storage) = local_storage() {
        let _ = storage.set_item(KEY, theme.id());
    }
    store().theme.set(theme);
}

/// Shows the chosen theme for as long as the page is open.
pub fn watch_theme() {
    let s = store();
    Effect::new(move |_| show(is_dark()));
    if let Some(query) = system_query() {
        let on_change = Closure::<dyn FnMut()>::new(move || s.is_system_dark.set(is_system_dark()));
        let _ =
            query.add_event_listener_with_callback("change", on_change.as_ref().unchecked_ref());
        on_change.forget();
    }
    // Chosen in another tab of the browser
    std::mem::forget(window_event_listener(ev::storage, move |_| {
        s.theme.set(Theme::read())
    }));
}

fn show(is_dark: bool) {
    let Some(root) = document().document_element() else {
        return;
    };
    let _ = root.set_attribute("data-theme", if is_dark { "dark" } else { "light" });
    // The bar of the browser on a phone gets the color of the header
    let color = window()
        .get_computed_style(&root)
        .ok()
        .flatten()
        .and_then(|style| style.get_property_value("--bg-elev").ok());
    if let (Some(color), Ok(Some(meta))) = (
        color,
        document().query_selector("meta[name=theme-color]"),
    ) {
        let _ = meta.set_attribute("content", color.trim());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_theme_is_that_of_the_system() {
        for theme in Theme::ALL {
            assert_eq!(Theme::from_id(theme.id()), theme);
        }
        assert_eq!(Theme::from_id("purple"), Theme::System);
    }
}
