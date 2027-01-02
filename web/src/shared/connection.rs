//! Keeps the page in step with the server: the WebSocket that reports
//! changes, and the requests that fetch what has changed.

use crate::shared::api;
use crate::shared::api::{
    AudioSettings, Console, Control, LearningState, Mode, ModeAnswer, OrganInfo, RecordingKind,
    Translations,
};
use crate::shared::combinations::is_pressing;
use crate::shared::concerts;
use crate::shared::store::{ConsoleLearning, Learning, attempt, store, t, tf, toast, toast_error};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use wasm_bindgen::prelude::*;
use web_sys::{MessageEvent, WebSocket};

const MIN_DELAY_MS: u64 = 500;
const MAX_DELAY_MS: u64 = 3000;
/// Some browsers wait very long for a server that doesn't answer.
const CONNECT_TIMEOUT_MS: u64 = 5000;
/// Keeps the loading dialog open until the organ is shown, or the next one
/// starts loading.
const LOADING_GRACE_MS: u64 = 800;

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ServerMessage {
    Refetch,
    CombinationsChanged,
    ConcertsChanged,
    TremulantsChanged,
    KeysChanged {
        held: Vec<Vec<u8>>,
    },
    ConsoleChanged,
    ConsoleLearning(ConsoleLearning),
    AudioChanged,
    ReverbsChanged,
    ReverbFailed {
        reason: String,
    },
    RecordingFailed {
        reason: String,
    },
    RecordingDone {
        kind: RecordingKind,
        name: Option<String>,
    },
    RecordingsChanged,
    MidiFileChanged,
    MidiFileProgress {
        is_playing: bool,
        position: u32,
        duration: u32,
    },
    ControlsChanged,
    ControlLearning {
        control: Control,
        state: LearningState,
        input: Option<String>,
        detail: Option<String>,
    },
    LoadingProgress {
        percent: f64,
        message: String,
    },
    LoadingComplete,
    #[serde(other)]
    Unknown,
}

/// What can be fetched on its own.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resource {
    Organ,
    Combinations,
    Concerts,
    Controls,
    Tremulants,
    Console,
    Panels,
    Audio,
    Reverbs,
    Recordings,
    MidiFile,
    Organs,
    Config,
}

const PLAY_RESOURCES: [Resource; 12] = [
    Resource::Organ,
    Resource::Combinations,
    Resource::Concerts,
    Resource::Controls,
    Resource::Tremulants,
    Resource::Console,
    Resource::Panels,
    Resource::Audio,
    Resource::Reverbs,
    Resource::Recordings,
    Resource::MidiFile,
    Resource::Organs,
];

/// A WebSocket with the functions it calls, which live as long as it does.
struct Socket {
    ws: WebSocket,
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut()>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.ws.set_onopen(None);
        self.ws.set_onmessage(None);
        self.ws.set_onclose(None);
        let _ = self.ws.close();
    }
}

#[derive(Default)]
struct Connection {
    socket: Option<Socket>,
    /// Counts the sockets, to tell the current one from its predecessors.
    generation: u32,
    retry_timer: Option<TimeoutHandle>,
    retry_delay: u64,
    loading_timer: Option<TimeoutHandle>,
    /// Counts the changes of the mode. An answer that was asked for in
    /// another epoch is about another organ and is dropped.
    epoch: u32,
    /// Resources that are being fetched, and whether they changed again meanwhile.
    fetching: HashMap<Resource, bool>,
    /// New orders of the manuals or pedals by their address. While one is being saved, the next
    /// one waits here.
    unsaved_orders: HashMap<&'static str, Option<Vec<String>>>,
    /// Counts the new orders.
    order_count: u32,
}

thread_local! {
    static CONNECTION: RefCell<Connection> = RefCell::new(Connection { retry_delay: MIN_DELAY_MS, ..Default::default() });
}

fn with<T>(f: impl FnOnce(&mut Connection) -> T) -> T {
    CONNECTION.with(|c| f(&mut c.borrow_mut()))
}

pub fn epoch() -> u32 {
    with(|c| c.epoch)
}

/// Stores an answer, unless it is for an earlier epoch or nothing changed.
pub fn put<T: PartialEq + Send + Sync + 'static>(signal: RwSignal<T>, value: T, asked_in: u32) {
    if asked_in == epoch() && signal.with_untracked(|old| *old != value) {
        signal.set(value);
    }
}

fn put_audio(audio: AudioSettings, asked_in: u32) {
    let since = audio
        .recording_secs
        .map(|seconds| js_sys::Date::now() - seconds * 1000.0);
    put(store().recording_since, since, asked_in);
    put(store().audio, Some(audio), asked_in);
}

// ---------- Fetching ----------

async fn fetch(resource: Resource) {
    let s = store();
    let asked_in = epoch();
    match resource {
        Resource::Organ => {
            if let Ok(organ) = api::get::<OrganInfo>("/organ").await {
                put(s.organ_name, organ.name, asked_in);
            }
        }
        Resource::Combinations => {
            if let Ok(combinations) = api::get("/combinations").await
                && !is_pressing()
            {
                put(s.combinations, Some(combinations), asked_in);
            }
        }
        Resource::Concerts => {
            if let Ok(all) = api::get("/concerts").await
                && !concerts::is_saving()
            {
                put(s.concerts, Some(all), asked_in);
            }
        }
        Resource::Controls => {
            if let Ok(controls) = api::get("/controls").await {
                put(s.controls, controls, asked_in);
            }
        }
        Resource::Tremulants => {
            if let Ok(tremulants) = api::get("/tremulants").await {
                put(s.tremulants, Some(tremulants), asked_in);
            }
        }
        Resource::Console => {
            let order_count = with(|c| c.order_count);
            let answer = api::get("/console").await;
            // An order that was saved meanwhile would jump back. It is fetched afterwards.
            let is_outdated =
                with(|c| !c.unsaved_orders.is_empty() || c.order_count != order_count);
            if let Ok(console) = answer
                && !is_outdated
            {
                put(s.console, Some(console), asked_in);
            }
        }
        Resource::Panels => {
            let panels = api::get("/console/panels").await.ok().map(Arc::new);
            put(s.panels, panels, asked_in);
        }
        Resource::Audio => {
            if let Ok(audio) = api::get("/audio/settings").await {
                put_audio(audio, asked_in);
            }
        }
        Resource::Reverbs => {
            if let Ok(reverbs) = api::get("/audio/reverbs").await {
                // The server may have numbered them again just now
                let audio = api::get("/audio/settings").await;
                put(s.reverbs, Some(reverbs), asked_in);
                if let Ok(audio) = audio {
                    put_audio(audio, asked_in);
                }
            }
        }
        Resource::Recordings => {
            if let Ok(recordings) = api::get("/recordings").await {
                put(s.recordings, Some(recordings), asked_in);
            }
        }
        Resource::MidiFile => {
            if let Ok(file) = api::get("/midi-file").await {
                put(s.midi_file, file, asked_in);
            }
        }
        Resource::Organs => {
            if let Ok(organs) = api::get("/organs").await {
                put(s.organs, Some(organs), asked_in);
            }
        }
        Resource::Config => {
            if let Ok(config) = api::get("/config").await {
                put(s.config, Some(config), asked_in);
            }
        }
    }
}

/// Fetches a resource again. A request that is running is left to finish
/// and followed by only one more: a swell pedal reports changes faster
/// than the server answers.
pub fn refresh(resource: Resource) {
    let is_running = with(|c| match c.fetching.get_mut(&resource) {
        Some(changed_again) => {
            *changed_again = true;
            true
        }
        None => {
            c.fetching.insert(resource, false);
            false
        }
    });
    if is_running {
        return;
    }
    spawn_local(async move {
        loop {
            fetch(resource).await;
            let again = with(|c| {
                if c.fetching.get(&resource) == Some(&true) {
                    c.fetching.insert(resource, false);
                    true
                } else {
                    c.fetching.remove(&resource);
                    false
                }
            });
            if !again {
                break;
            }
        }
    });
}

fn set_translations(translations: Translations) {
    let s = store();
    if s.i18n
        .with_untracked(|old| old.as_deref() != Some(&translations))
    {
        if let Some(root) = document().document_element() {
            let _ = root.set_attribute("lang", &translations.locale);
        }
        s.i18n.set(Some(Arc::new(translations)));
    }
}

fn set_loading(loading: Option<(f64, String)>) {
    if let Some(timer) = with(|c| c.loading_timer.take()) {
        timer.clear();
    }
    store().loading.set(loading);
}

fn set_mode(mode: Mode) {
    let s = store();
    if s.mode.get_untracked() == mode {
        return;
    }
    with(|c| c.epoch += 1);
    // Nothing of the previous organ may stay visible.
    s.clear();
    s.mode.set(mode);
    match mode {
        // The organ is there, even if the end of loading was never reported.
        Mode::Play => set_loading(None),
        // Between two organs: there is nothing to show but the progress.
        Mode::Idle if s.loading.with_untracked(Option::is_none) => {
            set_loading(Some((0.0, String::new())))
        }
        _ => {}
    }
}

/// Asks the server what it is doing and fetches everything for it.
pub fn refetch_all() {
    spawn_local(async {
        // Another client may have changed the language.
        if let Ok(translations) = api::get::<Translations>("/i18n").await {
            set_translations(translations);
        }
        let Ok(answer) = api::get::<ModeAnswer>("/mode").await else {
            return;
        };
        set_mode(answer.mode);
        match answer.mode {
            Mode::Play => PLAY_RESOURCES.into_iter().for_each(refresh),
            Mode::Config => refresh(Resource::Config),
            // Nothing to fetch yet; the server reports when there is.
            Mode::Idle | Mode::Unknown => {}
        }
    });
}

/// Without a language that of the system is used.
pub fn change_language(locale: Option<String>) {
    spawn_local(async move {
        let body = serde_json::json!({ "locale": locale });
        attempt(api::post("/config/locale", body), "err_update_fmt", None).await;
        refetch_all();
    });
}

// ---------- The console ----------

/// Operates the console and shows what came of it.
pub async fn operate_quietly(action: Value) -> Result<(), String> {
    let asked_in = epoch();
    let console = api::console_action(action).await?;
    put(store().console, Some(console), asked_in);
    Ok(())
}

/// The same, telling the user if it failed. Returns whether it worked.
pub async fn operate_now(action: Value) -> bool {
    attempt(operate_quietly(action), "console_err_fmt", None)
        .await
        .is_some()
}

/// Shows a new order of the manuals or pedals at once, and saves it by their IDs, as the indices
/// may belong to others on the server already. Without any, it brings back the usual one.
pub fn save_order(
    path: &'static str,
    order: Vec<usize>,
    id_of: fn(&Console, usize) -> Option<String>,
    field: fn(&mut Console) -> &mut Vec<usize>,
) {
    let mut ids = Vec::new();
    if !order.is_empty() {
        store().console.update(|console| {
            if let Some(console) = console {
                ids = order.iter().filter_map(|i| id_of(console, *i)).collect();
                *field(console) = order;
            }
        });
    }
    let is_saving = with(|c| {
        c.order_count += 1;
        c.unsaved_orders.insert(path, Some(ids)).is_some()
    });
    if is_saving {
        return;
    }
    spawn_local(async move {
        // One after the other, as the last one counts. Those in between can be left out.
        while let Some(order) = with(|c| c.unsaved_orders.get_mut(path).and_then(Option::take)) {
            let request = api::put(path, json!({ "order": order }));
            attempt(request, "err_save_fmt", None).await;
        }
        with(|c| c.unsaved_orders.remove(path));
        refresh(Resource::Console);
    });
}

/// Operates the console, one action after the other.
pub fn operate(actions: Vec<Value>) {
    spawn_local(async move {
        for action in actions {
            if !operate_now(action).await {
                break;
            }
        }
    });
}

// ---------- Learning MIDI events and keys ----------

/// Lets the server wait for a MIDI event or a key that presses the control from then on.
pub fn start_learning(control: Control) {
    let learning = store().learning;
    learning.set(Some(Learning {
        control: control.clone(),
        state: LearningState::Waiting,
        input: String::new(),
        detail: None,
    }));
    spawn_local(async move {
        let request = api::post("/controls/learn", json!(control));
        if attempt(request, "err_learn_fmt", None).await.is_none() {
            learning.set(None);
        }
    });
}

/// The state only changes with the answer of the server, as that would end what is started until then.
pub fn cancel_learning() {
    let control = store()
        .learning
        .with_untracked(|learning| learning.as_ref().map(|learning| learning.control.clone()));
    if let Some(control) = control {
        spawn_local(async move {
            let request = api::post("/controls/learn/cancel", json!(control));
            if attempt(request, "err_learn_fmt", None).await.is_none() {
                store().learning.set(None);
            }
        });
    }
}

/// Other pages can learn something as well.
fn handle_learning(change: Learning) {
    let learning = store().learning;
    let is_own = learning.with_untracked(|own| {
        own.as_ref()
            .is_some_and(|own| own.control == change.control)
    });
    if !is_own {
        return;
    }
    match change.state {
        LearningState::Waiting | LearningState::Conflict | LearningState::Refused => {
            learning.set(Some(change));
            return;
        }
        LearningState::Learned => toast(tf("toast_learned_fmt", &[("event", &change.input)])),
        LearningState::TimedOut => toast_error(t("learn_timed_out")),
        LearningState::Cancelled => {}
    }
    learning.set(None);
}

// ---------- The WebSocket ----------

fn handle_message(message: ServerMessage) {
    match message {
        ServerMessage::Refetch => refetch_all(),
        ServerMessage::CombinationsChanged => refresh(Resource::Combinations),
        ServerMessage::ConcertsChanged => refresh(Resource::Concerts),
        ServerMessage::TremulantsChanged => {
            refresh(Resource::Tremulants);
            refresh(Resource::Console);
            refresh(Resource::Combinations);
        }
        // Tells whether the registration is still that of the number
        ServerMessage::ConsoleChanged => {
            refresh(Resource::Console);
            refresh(Resource::Combinations);
        }
        ServerMessage::ConsoleLearning(change) => store().console_learning.set(Some(change)),
        ServerMessage::KeysChanged { held } => store().held_keys.set(held),
        ServerMessage::AudioChanged => refresh(Resource::Audio),
        ServerMessage::ReverbsChanged => {
            refresh(Resource::Audio);
            refresh(Resource::Reverbs);
        }
        ServerMessage::ReverbFailed { reason } => {
            toast_error(tf("err_reverb_fmt", &[("err", &reason)]))
        }
        ServerMessage::RecordingDone { kind, name } => {
            refresh(Resource::Recordings);
            toast(t(match (name, kind) {
                (None, _) => "recording_nothing",
                (_, RecordingKind::Midi) => "toast_rec_midi_saved",
                (_, RecordingKind::Audio) => "toast_rec_audio_saved",
            }));
        }
        ServerMessage::RecordingsChanged => refresh(Resource::Recordings),
        ServerMessage::MidiFileChanged => refresh(Resource::MidiFile),
        ServerMessage::MidiFileProgress {
            is_playing,
            position,
            duration,
        } => {
            let midi_file = store().midi_file;
            let was_playing = midi_file.with_untracked(|f| f.as_ref().map(|f| f.is_playing));
            midi_file.update(|file| {
                if let Some(file) = file {
                    (file.is_playing, file.position, file.duration) =
                        (is_playing, position, duration);
                }
            });
            // An older answer that is still on its way would bring back what was before
            if was_playing != Some(is_playing) {
                refresh(Resource::MidiFile);
            }
        }
        ServerMessage::RecordingFailed { reason } => {
            // What was written until then is kept
            refresh(Resource::Recordings);
            toast_error(tf("err_recording_fmt", &[("err", &reason)]))
        }
        ServerMessage::ControlsChanged => refresh(Resource::Controls),
        ServerMessage::ControlLearning {
            control,
            state,
            input,
            detail,
        } => handle_learning(Learning {
            control,
            state,
            input: input.unwrap_or_default(),
            detail,
        }),
        ServerMessage::LoadingProgress { percent, message } => {
            set_loading(Some((percent.clamp(0.0, 1.0), message)));
        }
        ServerMessage::LoadingComplete => {
            // The organ appears a moment later, and the next one may start
            // loading right away.
            set_loading_timer();
        }
        ServerMessage::Unknown => {}
    }
}

/// Sends a command to the server. It is lost if there is no connection.
pub fn send(command: Value) {
    with(|c| {
        if let Some(socket) = &c.socket
            && socket.ws.ready_state() == WebSocket::OPEN
        {
            let _ = socket.ws.send_with_str(&command.to_string());
        }
    });
}

fn set_loading_timer() {
    if let Some(timer) = with(|c| c.loading_timer.take()) {
        timer.clear();
    }
    let timer = set_timeout_with_handle(
        || set_loading(None),
        Duration::from_millis(LOADING_GRACE_MS),
    )
    .ok();
    with(|c| c.loading_timer = timer);
}

fn retry_later() {
    let delay = with(|c| {
        let delay = c.retry_delay;
        c.retry_delay = (delay * 2).min(MAX_DELAY_MS);
        delay
    });
    let timer = set_timeout_with_handle(connect, Duration::from_millis(delay)).ok();
    with(|c| c.retry_timer = timer);
}

pub fn connect() {
    // The previous socket goes only now: it can't be dropped by a function
    // that it is calling.
    let (previous, timer, generation) = with(|c| {
        c.generation += 1;
        (c.socket.take(), c.retry_timer.take(), c.generation)
    });
    drop(previous);
    if let Some(timer) = timer {
        timer.clear();
    }

    let location = window().location();
    let scheme = if location.protocol().is_ok_and(|p| p == "https:") {
        "wss:"
    } else {
        "ws:"
    };
    let url = format!("{scheme}//{}/ws", location.host().unwrap_or_default());
    let Ok(ws) = WebSocket::new(&url) else {
        retry_later();
        return;
    };
    let is_current = move || with(|c| c.generation == generation);

    let pending = ws.clone();
    let timeout = set_timeout_with_handle(
        move || {
            let _ = pending.close();
        },
        Duration::from_millis(CONNECT_TIMEOUT_MS),
    )
    .ok();
    let clear_timeout = move || {
        if let Some(timeout) = timeout {
            timeout.clear();
        }
    };

    let on_open = Closure::<dyn FnMut()>::new(move || {
        clear_timeout();
        if !is_current() {
            return;
        }
        with(|c| c.retry_delay = MIN_DELAY_MS);
        store().status.set(crate::shared::store::Status::Connected);
        // What became of it may have been missed while there was no connection
        cancel_learning();
        refetch_all();
    });
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        if !is_current() {
            return;
        }
        let message = event
            .data()
            .as_string()
            .and_then(|text| serde_json::from_str(&text).ok());
        if let Some(message) = message {
            handle_message(message);
        }
    });
    let on_close = Closure::<dyn FnMut()>::new(move || {
        clear_timeout();
        if !is_current() {
            return;
        }
        store()
            .status
            .set(crate::shared::store::Status::Reconnecting);
        // Some proxies let only normal requests through.
        refetch_all();
        retry_later();
    });
    ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    with(|c| {
        c.socket = Some(Socket {
            ws,
            _on_open: on_open,
            _on_message: on_message,
            _on_close: on_close,
        })
    });
}

/// Doesn't wait for the next attempt, e.g. when the device wakes up.
pub fn reconnect_now() {
    let is_closed = with(|c| {
        c.socket
            .as_ref()
            .is_some_and(|s| s.ws.ready_state() == WebSocket::CLOSED)
    });
    if is_closed {
        with(|c| c.retry_delay = MIN_DELAY_MS);
        connect();
    }
}
