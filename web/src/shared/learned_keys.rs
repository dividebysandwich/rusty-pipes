//! The keys of the computer that were learned for stops and buttons.

use crate::shared::api;
use crate::shared::api::Control;
use crate::shared::combinations::press;
use crate::shared::store::{attempt, store};
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use wasm_bindgen::prelude::*;
use web_sys::KeyboardEvent;

const MODIFIERS: [&str; 7] = [
    "Shift", "Control", "Alt", "AltGraph", "Meta", "CapsLock", "NumLock",
];

/// Letters have the same name with and without Shift or Caps Lock.
fn name_of_key(key: &str) -> String {
    if key.chars().count() == 1 {
        key.to_uppercase()
    } else {
        key.to_string()
    }
}

fn is_command(event: &KeyboardEvent) -> bool {
    event.ctrl_key() || event.meta_key() || event.alt_key()
}

/// Takes every key before anything else gets it, as long as the caller is shown.
pub fn capture_keys(is_wanted: impl Fn() -> bool + 'static, on_key: impl Fn(String) + 'static) {
    let listener = Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        let is_modifier = MODIFIERS.contains(&event.key().as_str());
        if !is_wanted() || is_command(&event) || is_modifier {
            return;
        }
        // It would press the button that has the focus, or close the dialog
        event.prevent_default();
        event.stop_propagation();
        if !event.repeat() {
            on_key(name_of_key(&event.key()));
        }
    });
    let window = window();
    let function = listener.as_ref().unchecked_ref();
    let _ = window.add_event_listener_with_callback_and_bool("keydown", function, true);
    let listener = StoredValue::new_local(listener);
    on_cleanup(move || {
        listener.with_value(|listener| {
            let function = listener.as_ref().unchecked_ref();
            let _ = window.remove_event_listener_with_callback_and_bool("keydown", function, true);
        })
    });
}

/// Lets the learned keys press what they were learned for, as long as the caller is shown.
pub fn listen_to_learned_keys() {
    let listener = window_event_listener(ev::keydown, |event| {
        let has_modifier = is_command(&event) || event.shift_key();
        if has_modifier || event.repeat() || event.default_prevented() {
            return;
        }
        let key = name_of_key(&event.key());
        let control = store().controls.with_untracked(|all| {
            let mut all = all.iter();
            let learned = all.find(|learned| learned.key.as_ref() == Some(&key))?;
            Some(learned.control.clone())
        });
        let Some(control) = control else {
            return;
        };
        let target = event_target::<web_sys::Element>(&event);
        let is_typed = target
            .matches("input:not([type=checkbox], [type=range], [data-keypad]), textarea, select")
            .unwrap_or(false);
        let has_dialog = document().query_selector("[role=dialog]").ok().flatten();
        if is_typed || has_dialog.is_some() {
            return;
        }
        event.prevent_default();
        if let Control::Button { button } = control {
            press(button);
            return;
        }
        spawn_local(async move {
            let request = api::post("/controls/press", json!(control));
            attempt(request, "err_update_fmt", None).await;
        });
    });
    on_cleanup(move || listener.remove());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_called_the_same_with_shift() {
        assert_eq!(name_of_key("q"), "Q");
        assert_eq!(name_of_key("Q"), "Q");
        assert_eq!(name_of_key("Home"), "Home");
    }
}
