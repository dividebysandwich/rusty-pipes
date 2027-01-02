//! Assigning a real keyboard or pedal: waits for the first key or movement.

use crate::atoms::button::{Button, Variant};
use crate::atoms::modal::Modal;
use crate::molecules::dialog_actions::DialogActions;
use crate::shared::api;
use crate::shared::api::{Console, LearningState};
use crate::shared::connection::{operate, operate_now};
use crate::shared::store::{Status, store, t, tf, toast};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;
use std::time::Duration;

/// How long the server waits.
const TIMEOUT_MS: u64 = 20_000;
/// How long the result is shown.
const RESULT_MS: u64 = 1300;

#[derive(Clone, Copy, PartialEq)]
pub struct Target {
    /// What the server calls it: "manual" or "enclosure".
    pub kind: &'static str,
    pub index: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Captured,
    TimedOut,
}

#[derive(Clone, PartialEq)]
struct Learning {
    /// Tells it from the others that this part of the page has started.
    number: u32,
    target: Target,
    name: String,
    state: State,
    /// What was assigned.
    event: String,
    /// Whether the server has confirmed that it waits.
    is_started: bool,
    /// Whether something was cancelled before that.
    may_be_cancelled: bool,
}

#[derive(Clone, Copy)]
pub struct LearningHandle {
    current: RwSignal<Option<Learning>>,
    /// Takes the name as well.
    pub start: Callback<(Target, String)>,
}

/// Cancels when the part of the page that has called it goes away.
pub fn create_learning() -> LearningHandle {
    let current = RwSignal::new(None::<Learning>);
    // Shows how it ended for a moment
    let finish = move |mut learning: Learning, state: State| {
        learning.state = state;
        let shown = learning.clone();
        current.set(Some(learning));
        let close = move || {
            // Another one may have been started meanwhile
            if current.try_get_untracked().flatten() == Some(shown) {
                current.set(None);
            }
        };
        set_timeout(close, Duration::from_millis(RESULT_MS));
    };
    let find_waiting = move || {
        let learning = current.try_get_untracked().flatten();
        learning.filter(|learning| learning.state == State::Waiting)
    };
    Effect::new(move |_| {
        let Some(change) = store().console_learning.get() else {
            return;
        };
        let Some(mut learning) = find_waiting() else {
            return;
        };
        if change.target != learning.target.kind || change.index != learning.target.index {
            return;
        }
        match change.state {
            LearningState::Learned => {
                learning.event = change.input.unwrap_or_default();
                toast(tf("toast_learned_fmt", &[("event", &learning.event)]));
                finish(learning, State::Captured);
            }
            LearningState::Cancelled if learning.is_started => current.set(None),
            // Maybe that of an earlier one
            LearningState::Cancelled => {
                learning.may_be_cancelled = true;
                current.set(Some(learning));
            }
            _ => {}
        }
    });
    // What became of it may have been missed while there was no connection
    Effect::new(move |before: Option<bool>| {
        let is_connected = store().status.get() == Status::Connected;
        if is_connected && before == Some(false) {
            cancel(current);
        }
        is_connected
    });
    let count = StoredValue::new(0_u32);
    let start = Callback::new(move |(target, name): (Target, String)| {
        count.update_value(|count| *count += 1);
        let number = count.get_value();
        current.set(Some(Learning {
            number,
            target,
            name,
            state: State::Waiting,
            event: String::new(),
            is_started: false,
            may_be_cancelled: false,
        }));
        let find_own = move || find_waiting().filter(|learning| learning.number == number);
        spawn_local(async move {
            let Target { kind, index } = target;
            let action =
                json!({ "action": "learn", "target": kind, "index": index, "enable": true });
            let is_started = operate_now(action).await;
            let Some(mut learning) = find_own() else {
                // Closed meanwhile, and the server may have heard of that first
                if is_started && current.try_get_untracked().flatten().is_none() {
                    operate(vec![json!({ "action": "cancel_learn" })]);
                }
                return;
            };
            if !is_started {
                current.set(None);
                return;
            }
            learning.is_started = true;
            let may_be_cancelled = learning.may_be_cancelled;
            current.set(Some(learning));
            if may_be_cancelled && !is_awaited(target).await {
                if find_own().is_some() {
                    current.set(None);
                }
                return;
            }
            let give_up = move || {
                if let Some(learning) = find_own() {
                    finish(learning, State::TimedOut);
                }
            };
            set_timeout(give_up, Duration::from_millis(TIMEOUT_MS));
        });
    });
    on_cleanup(move || cancel(current));
    LearningHandle { current, start }
}

/// Whether the server waits for an input of it.
async fn is_awaited(target: Target) -> bool {
    let console = api::get::<Console>("/console").await;
    let learning = console.ok().and_then(|console| console.learning);
    learning.is_some_and(|l| l.target == target.kind && l.index == target.index)
}

fn cancel(current: RwSignal<Option<Learning>>) {
    let learning = current.try_get_untracked().flatten();
    if learning.is_some_and(|learning| learning.state == State::Waiting) {
        operate(vec![json!({ "action": "cancel_learn" })]);
    }
    current.try_set(None);
}

#[component]
pub fn LearnDialog(learning: LearningHandle) -> impl IntoView {
    let current = learning.current;
    let name = Memo::new(move |_| current.with(|l| l.as_ref().map(|l| l.name.clone())));
    let state = Memo::new(move |_| current.with(|l| l.as_ref().map(|l| l.state)));
    let event = move || current.with(|l| l.as_ref().map(|l| l.event.clone()).unwrap_or_default());
    let dot = move || match state.get() {
        Some(State::Captured) => "bg-success",
        Some(State::TimedOut) => "bg-destructive",
        _ => "animate-pulse bg-primary",
    };
    let status = move || match state.get() {
        Some(State::Captured) => t("learn_done"),
        Some(State::TimedOut) => t("learn_timed_out"),
        _ => t("learn_waiting"),
    };
    let close = Callback::new(move |_| cancel(current));
    move || {
        name.get().map(|name| {
            view! {
                <Modal title=t("modal_learn_title") on_close=close>
                    <p class="text-sm text-muted-foreground">{name}</p>
                    <output class="flex items-center gap-3">
                        <span class=move || format!("size-3 rounded-full {}", dot())></span>
                        {status}
                    </output>
                    <Show when=move || !event().is_empty()>
                        <p class="text-sm break-all text-muted-foreground">{event}</p>
                    </Show>
                    <DialogActions>
                        <Button variant=Variant::Ghost on:click=move |_| cancel(current)>
                            {t("modal_btn_cancel")}
                        </Button>
                    </DialogActions>
                </Modal>
            }
        })
    }
}
