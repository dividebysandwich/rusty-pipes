//! Moving the pedal of a swell box.

use crate::shared::connection::operate_quietly;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

#[derive(Clone, Copy, Default)]
struct Movement {
    is_sending: bool,
    wanted: Option<(usize, f64)>,
}

/// Returns what moves a box, given by its index, to a position from 0 to 1. It sends one
/// request at a time, and only the newest position.
pub fn create_pedal_mover() -> impl Fn(usize, f64) + Copy + Send + Sync + 'static {
    let movement = StoredValue::new(Movement::default());
    move |index, position| {
        let is_sending = movement.try_update_value(|movement| {
            movement.wanted = Some((index, position));
            std::mem::replace(&mut movement.is_sending, true)
        });
        if is_sending != Some(false) {
            return;
        }
        spawn_local(async move {
            while let Some((index, position)) = movement
                .try_update_value(|movement| movement.wanted.take())
                .flatten()
            {
                // The next movement tries again.
                let _ = operate_quietly(
                    json!({ "action": "set_enclosure", "index": index, "position": position }),
                )
                .await;
            }
            movement.try_update_value(|movement| movement.is_sending = false);
        });
    }
}
