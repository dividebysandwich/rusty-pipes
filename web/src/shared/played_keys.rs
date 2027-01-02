//! The keys that are played on this page.

use crate::shared::connection::send;
use leptos::leptos_dom::helpers::TimeoutHandle;
use leptos::prelude::*;
use serde_json::json;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// The server releases the keys of a page that is silent for three seconds.
const REPEAT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Played {
    /// The notes of each manual.
    notes: HashMap<usize, HashSet<u8>>,
    timer: Option<TimeoutHandle>,
}

thread_local! {
    static PLAYED: RefCell<Played> = RefCell::default();
}

/// Always sends all keys, so that nothing hangs if something is lost.
fn send_all() {
    let (keys, timer) = PLAYED.with_borrow_mut(|played| {
        let notes = played.notes.iter();
        let keys: Vec<_> = notes
            .flat_map(|(manual, notes)| notes.iter().map(|note| (*manual, *note)))
            .collect();
        (keys, played.timer.take())
    });
    if let Some(timer) = timer {
        timer.clear();
    }
    let is_silent = keys.is_empty();
    send(json!({ "type": "SetKeys", "keys": keys }));
    if !is_silent {
        let timer = set_timeout_with_handle(send_all, REPEAT).ok();
        PLAYED.with_borrow_mut(|played| played.timer = timer);
    }
}

/// Holds these keys of a manual and releases all others of it.
pub fn set_played_keys(manual: usize, notes: HashSet<u8>) {
    PLAYED.with_borrow_mut(|played| played.notes.insert(manual, notes));
    send_all();
}
