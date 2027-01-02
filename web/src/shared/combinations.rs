//! The buttons for the numbered combinations.

use crate::shared::api;
use crate::shared::api::{CombinationButton, Combinations};
use crate::shared::connection::{Resource, epoch, put, refresh};
use crate::shared::store::{attempt, store};
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use std::cell::RefCell;
use std::collections::VecDeque;

/// Typing and everything else that the buttons of the keyboard are for stays possible there.
const KEEPS_ITS_KEYS: &str =
    "input:not([type=checkbox], [type=range], [data-keypad]), textarea, select";
/// Takes digits itself, because the number pad of a phone may not report its keys.
const NUMBER_FIELD: &str = "[data-keypad]";

thread_local! {
    static PRESSED: RefCell<VecDeque<CombinationButton>> = const { RefCell::new(VecDeque::new()) };
}

/// While buttons are on their way, an answer is out of date.
pub fn is_pressing() -> bool {
    PRESSED.with_borrow(|pressed| !pressed.is_empty())
}

/// Presses one button after the other, so that fast digits stay in order.
pub fn press(button: CombinationButton) {
    let is_running = is_pressing();
    PRESSED.with_borrow_mut(|pressed| pressed.push_back(button));
    if is_running {
        return;
    }
    spawn_local(async {
        let mut newest = None;
        while let Some(button) = PRESSED.with_borrow(|pressed| pressed.front().cloned()) {
            let asked_in = epoch();
            let request = api::post_for::<Combinations>("/combinations/press", json!(button));
            let answer = attempt(request, "err_update_fmt", None).await;
            PRESSED.with_borrow_mut(VecDeque::pop_front);
            let has_failed = answer.is_none();
            newest = answer.map(|answer| (answer, asked_in)).or(newest);
            if is_pressing() {
                continue;
            }
            if let Some((combinations, asked_in)) = newest.take() {
                put(store().combinations, Some(combinations), asked_in);
            }
            // The digits that are ahead of the server end here
            store().combinations.update(|_| ());
            if has_failed {
                refresh(Resource::Combinations);
            }
        }
    });
}

/// No letters: on other pages, they play notes.
fn button_of_key(key: &str, code: &str) -> Option<CombinationButton> {
    if let Ok(digit @ 0..=9) = key.parse::<u8>()
        && key.len() == 1
    {
        return Some(CombinationButton::Digit { digit });
    }
    Some(match key {
        _ if code == "NumpadDecimal" => CombinationButton::Cancel,
        "Delete" => CombinationButton::Cancel,
        "*" => CombinationButton::Set,
        "-" => CombinationButton::Previous,
        "+" => CombinationButton::Next,
        "Backspace" => CombinationButton::Backspace,
        _ => return None,
    })
}

/// Lets the keys of the computer press the buttons, as long as the caller is shown.
pub fn listen_to_keys() {
    let listener = window_event_listener(ev::keydown, |event| {
        let is_command = event.ctrl_key() || event.meta_key() || event.alt_key();
        if is_command || event.repeat() || event.default_prevented() {
            return;
        }
        let Some(button) = button_of_key(&event.key(), &event.code()) else {
            return;
        };
        let target = event_target::<web_sys::Element>(&event);
        let is_in = |selector: &str| target.matches(selector).unwrap_or(false);
        let is_typed = matches!(
            button,
            CombinationButton::Digit { .. } | CombinationButton::Backspace
        );
        let has_dialog = document().query_selector("[role=dialog]").ok().flatten();
        if is_in(KEEPS_ITS_KEYS) || is_typed && is_in(NUMBER_FIELD) || has_dialog.is_some() {
            return;
        }
        event.prevent_default();
        press(button);
    });
    on_cleanup(move || listener.remove());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_press_the_buttons() {
        let digit = Some(CombinationButton::Digit { digit: 7 });
        assert_eq!(button_of_key("7", "Digit7"), digit);
        assert_eq!(button_of_key("7", "Numpad7"), digit);
        assert_eq!(button_of_key("+", "Equal"), Some(CombinationButton::Next));
        let cancel = Some(CombinationButton::Cancel);
        assert_eq!(button_of_key(",", "NumpadDecimal"), cancel);
        for key in ["q", "F7", "12", "Enter"] {
            assert_eq!(button_of_key(key, ""), None);
        }
    }
}
