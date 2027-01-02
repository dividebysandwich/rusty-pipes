//! Everything the page shows, in one place, and the small helpers that
//! every part of the page uses: texts, toasts and dialogs.

use crate::shared::api::{
    AudioSettings, CombinationItem, Combinations, Concerts, Config, Console, Control,
    LearnedControl, LearningState, MidiFile, Mode, OrganEntry, Panels, Piece, Recording, Reverb,
    Translations, Tremulant,
};
use crate::shared::format::file_title;
use crate::shared::media;
use crate::shared::theme::Theme;
use leptos::prelude::*;
use serde::Deserialize;
use std::cell::Cell;
use std::fmt::Display;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    Reconnecting,
}

/// How waiting for a keyboard or pedal has ended.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ConsoleLearning {
    /// "manual" or "enclosure".
    pub target: String,
    pub index: usize,
    pub state: LearningState,
    pub input: Option<String>,
}

/// What this page lets the server wait for.
#[derive(Clone, PartialEq)]
pub struct Learning {
    pub control: Control,
    pub state: LearningState,
    /// The MIDI event or key that was pressed last.
    pub input: String,
    /// What the input is used for already, or why it can't be used.
    pub detail: Option<String>,
}

#[derive(Clone, PartialEq)]
pub struct Toast {
    pub id: u32,
    pub text: String,
    pub error: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Plain,
    Destructive,
}

/// What a dialog does in the end. A `Callback` would be gone as soon as the page draws the button
/// again that has opened the dialog.
pub type Run<T = ()> = Arc<dyn Fn(T) + Send + Sync>;

/// One choice of an action dialog.
#[derive(Clone)]
pub struct Action {
    pub label: String,
    pub kind: ActionKind,
    pub run: Run,
}

impl Action {
    pub fn new(label: String, run: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            label,
            kind: ActionKind::Plain,
            run: Arc::new(move |()| run()),
        }
    }

    pub fn kind(mut self, kind: ActionKind) -> Self {
        self.kind = kind;
        self
    }
}

/// The dialog that is open. There is only one at a time, apart from those
/// for loading, which the server opens.
#[derive(Clone)]
pub enum Dialog {
    /// What presses a control, and what else can be done with it.
    Control {
        control: Control,
        title: String,
        description: Option<String>,
        actions: Vec<Action>,
    },
    Confirm {
        question: String,
        details: Option<String>,
        confirm: String,
        on_confirm: Run,
    },
    /// Asks for a name, or for a number if there is a highest one. `on_save` closes the dialog.
    Name {
        title: String,
        /// What the field is for, if the title doesn't say it.
        label: Option<String>,
        description: String,
        name: String,
        max_number: Option<u8>,
        on_save: Run<String>,
    },
    Menu {
        title: String,
        actions: Vec<Action>,
    },
    /// For the added manual with that ID.
    ChooseStops(String),
    /// For the crescendo pedal with that ID.
    Crescendo(String),
    /// Without a piece a new one, which is added to the concert with that ID if there is one.
    Piece {
        piece: Option<Piece>,
        concert: Option<u32>,
    },
    RenameCombination(CombinationItem),
    RenameRecording(Recording),
    /// `extensions` are separated by commas.
    Files {
        title: String,
        extensions: &'static str,
        on_pick: Callback<String>,
    },
    /// The channel mapping of the MIDI device of that name.
    Mapping(String),
}

#[derive(Clone, Copy)]
pub struct Store {
    pub i18n: RwSignal<Option<Arc<Translations>>>,
    pub theme: RwSignal<Theme>,
    pub is_system_light: RwSignal<bool>,
    /// There is room for a panel next to the page.
    pub is_wide: RwSignal<bool>,
    pub status: RwSignal<Status>,
    pub mode: RwSignal<Mode>,
    pub play_tab: RwSignal<String>,
    pub config_tab: RwSignal<String>,
    pub organ_name: RwSignal<String>,
    pub combinations: RwSignal<Option<Combinations>>,
    pub concerts: RwSignal<Option<Concerts>>,
    pub tremulants: RwSignal<Option<Vec<Tremulant>>>,
    pub console: RwSignal<Option<Console>>,
    /// The keys (MIDI notes) that are held on each manual.
    pub held_keys: RwSignal<Vec<Vec<u8>>>,
    pub console_learning: RwSignal<Option<ConsoleLearning>>,
    pub panels: RwSignal<Option<Arc<Panels>>>,
    /// Show the console as the organ draws it.
    pub graphical: RwSignal<bool>,
    /// The panel chosen; the default one of the organ until then.
    pub panel_index: RwSignal<Option<usize>>,
    pub audio: RwSignal<Option<AudioSettings>>,
    /// When the recording that is running began, in milliseconds since 1970.
    pub recording_since: RwSignal<Option<f64>>,
    pub reverbs: RwSignal<Option<Vec<Reverb>>>,
    /// The finished ones, the latest first.
    pub recordings: RwSignal<Option<Vec<Recording>>>,
    /// The open MIDI file.
    pub midi_file: RwSignal<Option<MidiFile>>,
    /// The height of the bar at the bottom, in pixels.
    pub footer_height: RwSignal<f64>,
    pub organs: RwSignal<Option<Vec<OrganEntry>>>,
    pub config: RwSignal<Option<Config>>,
    /// Progress from 0 to 1 and what is being done, while an organ loads.
    pub loading: RwSignal<Option<(f64, String)>>,
    /// Everything that a MIDI event or a key was learned for.
    pub controls: RwSignal<Vec<LearnedControl>>,
    pub learning: RwSignal<Option<Learning>>,
    pub dialog: RwSignal<Option<Dialog>>,
    pub toasts: RwSignal<Vec<Toast>>,
}

const VIEW_KEY: &str = "rp-console-view";

pub fn local_storage() -> Option<web_sys::Storage> {
    // Some browsers refuse it in private windows.
    window().local_storage().ok().flatten()
}

pub fn save_console_view(graphical: bool) {
    if let Some(storage) = local_storage() {
        let _ = storage.set_item(VIEW_KEY, if graphical { "console" } else { "controls" });
    }
}

thread_local! {
    static STORE: Cell<Option<Store>> = const { Cell::new(None) };
    static NEXT_TOAST: Cell<u32> = const { Cell::new(0) };
}

impl Store {
    /// How the open MIDI file is called.
    pub fn midi_file_title(&self) -> Option<String> {
        let recordings = self.recordings.get().unwrap_or_default();
        self.midi_file.with(|file| {
            let file = file.as_ref()?;
            Some(file_title(file, &recordings, &t("recording_untitled")))
        })
    }

    /// Has to be called once, where the page is built, before anything else here is used.
    pub fn create() -> Self {
        // Deep link, e.g. /ui/#audio opens the Audio tab.
        let wanted = window().location().hash().unwrap_or_default();
        let wanted = wanted.trim_start_matches('#');
        let graphical = local_storage()
            .and_then(|s| s.get_item(VIEW_KEY).ok().flatten())
            .is_some_and(|view| view == "console");
        let store = Self {
            i18n: RwSignal::new(None),
            theme: RwSignal::new(Theme::read()),
            is_system_light: RwSignal::new(media::matches(media::LIGHT)),
            is_wide: RwSignal::new(media::matches(media::WIDE)),
            status: RwSignal::new(Status::Connecting),
            mode: RwSignal::new(Mode::Unknown),
            play_tab: RwSignal::new(wanted.to_string()),
            config_tab: RwSignal::new("organ".to_string()),
            organ_name: RwSignal::new(String::new()),
            combinations: RwSignal::new(None),
            concerts: RwSignal::new(None),
            tremulants: RwSignal::new(None),
            console: RwSignal::new(None),
            held_keys: RwSignal::new(Vec::new()),
            console_learning: RwSignal::new(None),
            panels: RwSignal::new(None),
            graphical: RwSignal::new(graphical),
            panel_index: RwSignal::new(None),
            audio: RwSignal::new(None),
            recording_since: RwSignal::new(None),
            reverbs: RwSignal::new(None),
            recordings: RwSignal::new(None),
            midi_file: RwSignal::new(None),
            footer_height: RwSignal::new(0.0),
            organs: RwSignal::new(None),
            config: RwSignal::new(None),
            loading: RwSignal::new(None),
            controls: RwSignal::new(Vec::new()),
            learning: RwSignal::new(None),
            dialog: RwSignal::new(None),
            toasts: RwSignal::new(Vec::new()),
        };
        STORE.set(Some(store));
        store
    }

    /// Forgets everything that belongs to the organ or the settings shown.
    pub fn clear(&self) {
        self.organ_name.set(String::new());
        self.combinations.set(None);
        self.concerts.set(None);
        self.controls.set(Vec::new());
        self.tremulants.set(None);
        self.console.set(None);
        self.panels.set(None);
        self.panel_index.set(None);
        self.audio.set(None);
        self.recording_since.set(None);
        self.reverbs.set(None);
        self.recordings.set(None);
        self.midi_file.set(None);
        self.organs.set(None);
        self.config.set(None);
        self.dialog.set(None);
    }
}

pub fn store() -> Store {
    STORE.get().expect("the store is created with the page")
}

// ---------- Texts ----------

/// The text of that key in the language of the server. The page is built
/// again when the language changes, so nothing has to follow the texts.
pub fn t(key: &str) -> String {
    store()
        .i18n
        .with_untracked(|i18n| {
            i18n.as_ref()
                .and_then(|i18n| i18n.strings.get(key).cloned())
        })
        .unwrap_or_else(|| key.to_string())
}

/// A text with its `%{name}` placeholders filled in.
pub fn tf(key: &str, values: &[(&str, &dyn Display)]) -> String {
    fill(&t(key), values)
}

fn fill(template: &str, values: &[(&str, &dyn Display)]) -> String {
    values
        .iter()
        .fold(template.to_string(), |text, (name, value)| {
            text.replace(&format!("%{{{name}}}"), &value.to_string())
        })
}

pub fn channel_choices() -> Vec<(String, String)> {
    (0..16)
        .map(|channel| {
            (
                channel.to_string(),
                tf("channel_fmt", &[("num", &(channel + 1))]),
            )
        })
        .collect()
}

// ---------- Toasts ----------

fn show_toast(text: String, error: bool) {
    let toasts = store().toasts;
    let id = NEXT_TOAST.get();
    NEXT_TOAST.set(id.wrapping_add(1));
    toasts.update(|all| all.push(Toast { id, text, error }));
    set_timeout(
        move || toasts.update(|all| all.retain(|toast| toast.id != id)),
        Duration::from_millis(if error { 5000 } else { 2600 }),
    );
}

pub fn toast(text: String) {
    show_toast(text, false);
}

pub fn toast_error(text: String) {
    show_toast(text, true);
}

/// Waits for a request. Tells the user when it failed, with the text of
/// `error_key`, and when it worked if there is something to say.
pub async fn attempt<T>(
    action: impl Future<Output = Result<T, String>>,
    error_key: &str,
    success: Option<String>,
) -> Option<T> {
    match action.await {
        Ok(value) => {
            if let Some(text) = success {
                toast(text);
            }
            Some(value)
        }
        Err(err) => {
            toast_error(tf(error_key, &[("err", &err)]));
            None
        }
    }
}

/// The same for a request that nothing waits for.
pub fn attempt_spawn(
    action: impl Future<Output = Result<(), String>> + 'static,
    error_key: &'static str,
    success: Option<String>,
) {
    leptos::task::spawn_local(async move {
        attempt(action, error_key, success).await;
    });
}

pub fn open_dialog(dialog: Dialog) {
    store().dialog.set(Some(dialog));
}

pub fn close_dialog() {
    store().dialog.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_filled() {
        assert_eq!(
            fill(
                "Channel %{num} of %{name}",
                &[("num", &3), ("name", &"Great")]
            ),
            "Channel 3 of Great"
        );
        assert_eq!(fill("%{other} stays", &[("num", &3)]), "%{other} stays");
    }
}

/// Shows what presses a control, without anything else to do with it.
pub fn open_control_dialog((control, title): (Control, String)) {
    open_dialog(Dialog::Control {
        control,
        title,
        description: None,
        actions: Vec::new(),
    });
}
