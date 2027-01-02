//! The REST API of Rusty Pipes as the web UI uses it.

use gloo_net::http::{Method, RequestBuilder};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::collections::HashMap;
use web_sys::RequestCache;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Idle,
    Config,
    Play,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
pub struct ModeAnswer {
    pub mode: Mode,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Language {
    pub code: String,
    pub native_name: String,
    pub flag: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Translations {
    pub locale: String,
    /// The language that was chosen; without one it is that of the system.
    pub language: Option<String>,
    pub strings: HashMap<String, String>,
    pub languages: Vec<Language>,
}

#[derive(Deserialize)]
pub struct OrganInfo {
    pub name: String,
}

/// A button for the combinations.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CombinationButton {
    Set,
    Previous,
    Next,
    Cancel,
    Backspace,
    Digit {
        digit: u8,
    },
    Number {
        number: u16,
    },
    /// A combination of one manual, given by its ID.
    Divisional {
        manual: String,
        number: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CombinationItem {
    pub number: u16,
    /// Can be empty.
    pub name: String,
}

impl CombinationItem {
    pub fn label(&self) -> String {
        format!("{:03} {}", self.number, self.name)
            .trim_end()
            .to_string()
    }
}

/// Something that a MIDI event or a key of the computer can press.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Control {
    /// `target` is a stop, coupler, combination or switch.
    Console {
        target: String,
        id: String,
    },
    Tremulant {
        id: String,
    },
    Button {
        button: CombinationButton,
    },
}

/// What presses a control.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LearnedControl {
    pub control: Control,
    /// Two if one switches it on and the other one off.
    pub events: Vec<String>,
    pub key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningState {
    Waiting,
    Learned,
    /// The input is used already, and is only taken after a confirmation.
    Conflict,
    /// The input can't be used, another one is still waited for.
    Refused,
    TimedOut,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Combinations {
    /// The next button saves.
    pub is_setting: bool,
    /// The digits that were typed so far.
    pub typed: String,
    /// The number that was called or saved last.
    pub current: Option<u16>,
    /// The registration is not that of the current number any more.
    pub is_changed: bool,
    pub numbered: Vec<CombinationItem>,
    /// How many buttons there are for the numbers from 1 on.
    pub general_count: u8,
    /// One for each manual.
    pub divisionals: Vec<Divisionals>,
}

/// The combinations of one manual.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Divisionals {
    /// The ID of the manual.
    pub manual: String,
    /// How many buttons there are.
    pub count: u8,
    pub saved: Vec<u8>,
    pub current: Option<u8>,
    pub is_changed: bool,
}

impl Combinations {
    pub fn find_saved(&self, number: u16) -> Option<CombinationItem> {
        self.numbered.iter().find(|c| c.number == number).cloned()
    }
}

/// A part of a piece that needs its own registration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PieceSection {
    /// 0 for a new one.
    pub id: u32,
    pub name: String,
    /// Of the combination, which can still be empty.
    pub number: u16,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Piece {
    pub id: u32,
    pub name: String,
    pub sections: Vec<PieceSection>,
}

/// Links a concert to a piece, which can be in the same program twice.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgramEntry {
    /// 0 for a new one.
    pub id: u32,
    /// The ID of the piece.
    pub piece: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Concert {
    pub id: u32,
    pub name: String,
    pub program: Vec<ProgramEntry>,
}

/// A section of a concert, by the IDs of the concert, of the entry in its program and of the
/// section.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub concert: u32,
    pub entry: u32,
    pub section: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Concerts {
    pub pieces: Vec<Piece>,
    pub concerts: Vec<Concert>,
    /// Of the running concert.
    pub place: Option<Place>,
    /// The section that was played is gone. It came after the one at the place, or first if the
    /// place has no section.
    pub is_after: bool,
}

/// The answer when a piece or a concert was added.
#[derive(Deserialize)]
pub struct AddedConcertPart {
    pub id: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Tremulant {
    pub id: String,
    pub name: String,
    pub active: bool,
}

/// A stop, coupler, combination or switch of the console.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Item {
    pub index: usize,
    /// In the definition of the organ.
    pub id: String,
    pub name: String,
    /// The name of a stop without that of its division.
    pub short_name: Option<String>,
    /// The column of a stop on the console, counted from the player outwards.
    pub column: Option<u16>,
    /// Whether it is a stop that only makes the sound of the keys.
    pub is_key_noise: bool,
    pub active: bool,
    /// Whether a crescendo plays it, no matter if it is on.
    #[serde(default)]
    pub is_played: bool,
    /// The MIDI events and the key that operate it, as text.
    pub binding: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Manual {
    pub index: usize,
    /// Stays the same when other manuals are added or removed.
    pub id: String,
    pub name: String,
    /// The name without a number in front.
    pub short_name: String,
    pub is_pedal: bool,
    /// By the player, who can change and remove it.
    pub is_added: bool,
    /// The stops of the organ that were picked for an added one.
    pub picked_stops: Vec<usize>,
    /// The lowest key (MIDI note).
    pub first_note: u8,
    pub key_count: u8,
    pub channel: Option<u8>,
    /// The real keyboard assigned to it, which plays it on any channel.
    pub keyboard: Option<String>,
    pub stops: Vec<Item>,
    pub couplers: Vec<Item>,
    pub tremulants: Vec<Tremulant>,
    pub divisionals: Vec<Item>,
    pub held_keys: Vec<u8>,
}

/// The answer when a manual was added.
#[derive(Deserialize)]
pub struct Added {
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Enclosure {
    pub index: usize,
    pub id: String,
    pub name: String,
    /// Tells which manuals it is for, if it is the only one for them.
    pub label: String,
    pub position: f64,
    /// The real pedal assigned to it.
    pub pedal: Option<String>,
    /// Indices of the manuals with stops in it.
    pub manuals: Vec<usize>,
    /// Whether it is only found on a page of the graphical console.
    #[serde(default)]
    pub unlisted: bool,
    /// For a setting of the organ instead of a pedal: the page of the console that it is on.
    #[serde(default)]
    pub settings_page: Option<String>,
    /// Where such a setting is when the organ is new.
    #[serde(default)]
    pub default_position: Option<f64>,
    /// Whether the player has added it.
    #[serde(default)]
    pub is_added: bool,
    #[serde(default)]
    pub crescendo: Option<Crescendo>,
}

/// Where the steps of a crescendo are on the way of its pedal.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct StepScale {
    pub step_count: u8,
    /// Where each step begins, as a MIDI value. Empty if they divide the way evenly.
    pub starts: Vec<u8>,
}

/// What a crescendo pedal adds to the drawn stops. Its steps count from 1.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Crescendo {
    #[serde(flatten)]
    pub scale: StepScale,
    /// Whether the steps are those that came with the organ, or none if it has none for it.
    pub is_default: Option<bool>,
    pub stops: Vec<Steps>,
    pub couplers: Vec<Steps>,
}

/// The steps that the stop or coupler with that ID plays in.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Steps {
    pub id: String,
    pub steps: BTreeSet<u8>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Perspective {
    pub index: usize,
    pub name: String,
    /// The one of the `enclosures` that sets its volume, by its `index`.
    pub enclosure: Option<usize>,
    /// The one of the `output_pairs` that plays it.
    pub pair: usize,
    pub loaded: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Learning {
    /// What waits for MIDI, e.g. "stop", "manual" or "enclosure".
    pub target: String,
    pub index: usize,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Console {
    /// False when the organ definition doesn't describe a console.
    pub available: bool,
    pub manuals: Vec<Manual>,
    /// Their indices from the lowest to the highest one, without pedalboards.
    pub manual_order: Vec<usize>,
    /// The indices of the pedals from left to right.
    pub pedal_order: Vec<usize>,
    pub generals: Vec<Item>,
    pub enclosures: Vec<Enclosure>,
    pub perspectives: Vec<Perspective>,
    /// Names of the pairs of outputs, such as "1+2".
    #[serde(default)]
    pub output_pairs: Vec<String>,
    /// Indices of all switches that are on.
    #[serde(default)]
    pub engaged_switches: Vec<usize>,
    /// Switches apart from the knobs of stops, couplers and tremulants.
    #[serde(default)]
    pub switches: Vec<Item>,
    /// The one of these that turns the wind on, by its `index`.
    pub blower: Option<usize>,
    pub capture_armed: bool,
    pub needs_reload: bool,
    pub learning: Option<Learning>,
}

/// Left, top, width and height in pixels of the panel.
pub type Rect = [f64; 4];
pub type Color = [f64; 3];

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PanelText {
    pub text: String,
    pub rect: Rect,
    pub color: Color,
    pub size: f64,
    pub wrap: f64,
}

/// Something a button of a panel switches.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelSwitch {
    Stop(usize),
    Coupler(usize),
    Tremulant(String),
    Switch(usize),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PanelTarget {
    Elements {
        elements: Vec<PanelSwitch>,
    },
    Combination {
        index: usize,
    },
    Set,
    Cancel,
    /// A lamp or a picture that can't be operated.
    Fixed {
        on: bool,
    },
    #[serde(other)]
    Unknown,
}

/// Images are numbers for `/console/panels/image`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PanelButton {
    pub name: String,
    pub rect: Rect,
    pub on: Option<usize>,
    pub off: Option<usize>,
    pub piston: bool,
    pub hit: Rect,
    /// Of a round button, otherwise 0.
    pub radius: f64,
    pub target: PanelTarget,
    pub text: Option<PanelText>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PanelEnclosure {
    pub name: String,
    pub rect: Rect,
    /// From closed to open.
    pub frames: Vec<usize>,
    pub hit: Rect,
    pub enclosure: Option<usize>,
    pub text: Option<PanelText>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PanelKey {
    pub note: u8,
    pub sharp: bool,
    pub rect: Rect,
    pub hit: Rect,
    pub on: Option<usize>,
    pub off: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PanelKeyboard {
    pub manual: usize,
    pub keys: Vec<PanelKey>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PanelElement {
    Fill {
        rect: Rect,
        color: Color,
    },
    Image {
        rect: Rect,
        image: usize,
        offset: [f64; 2],
    },
    Button(PanelButton),
    Enclosure(PanelEnclosure),
    Keyboard(PanelKeyboard),
    Label {
        rect: Rect,
        image: Option<usize>,
        plate: bool,
        text: Option<PanelText>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Panel {
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub elements: Vec<PanelElement>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Panels {
    pub available: bool,
    pub organ_id: Option<String>,
    pub default_panel: usize,
    pub panels: Vec<Panel>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OrganEntry {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub is_current: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct AudioSettings {
    pub gain: f64,
    pub polyphony: u32,
    pub reverb_mix: f64,
    pub active_reverb_index: Option<usize>,
    pub reverb_dir: String,
    pub is_recording_midi: bool,
    pub is_recording_audio: bool,
    /// For how long something is being recorded.
    pub recording_secs: Option<f64>,
    /// `wav`, `flac` or `ogg`
    pub recording_format: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingKind {
    Midi,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Recording {
    /// File name
    pub name: String,
    /// Given by the user
    pub title: Option<String>,
    pub kind: RecordingKind,
    /// In bytes
    pub size: u64,
    /// Seconds since 1970
    pub modified: f64,
    /// In seconds, if the file can be read
    pub duration: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MidiFile {
    /// File name
    pub name: String,
    pub is_playing: bool,
    /// In seconds, like `duration`
    pub position: u32,
    pub duration: u32,
    pub channels: Vec<MidiFileChannel>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MidiFileChannel {
    pub channel: u8,
    /// Name of its track, can be empty
    pub name: String,
    pub note_count: u32,
    /// Index of the manual that plays it, if any
    pub manual: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Reverb {
    pub index: usize,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MidiDevice {
    pub name: String,
    pub enabled: bool,
    /// "Simple" or "Complex"
    pub mapping_mode: String,
    pub simple_target_channel: u8,
    /// Index = input channel, value = target channel
    pub complex_mapping: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Settings {
    pub organ_file: Option<String>,
    pub ir_file: Option<String>,
    pub sample_rate: u32,
    pub output_channels: u16,
    #[serde(default)]
    pub midi_devices: Vec<MidiDevice>,
    pub gain: f64,
    pub polyphony: u32,
    pub reverb_mix: f64,
    pub audio_buffer_frames: u32,
    pub max_ram_gb: f64,
    pub precache: bool,
    #[serde(default)]
    pub compress_precache: bool,
    pub convert_to_16bit: bool,
    pub original_tuning: bool,
    /// What the organ is tuned to when it doesn't keep its original tuning.
    #[serde(default)]
    pub temperament: String,
}

/// A temperament: the name it is chosen by, and what it is shown as.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Temperament {
    pub name: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Named {
    pub name: String,
    #[serde(default)]
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Config {
    pub settings: Settings,
    pub available_audio_devices: Vec<String>,
    pub selected_audio_device_name: Option<String>,
    pub available_sample_rates: Vec<u32>,
    pub available_output_counts: Vec<u16>,
    pub available_ir_files: Vec<Named>,
    pub system_midi_ports: Vec<Named>,
    pub organ_library: Vec<Named>,
    #[serde(default)]
    pub temperaments: Vec<Temperament>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Folder {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub entries: Vec<FileEntry>,
    pub is_drives_view: bool,
}

// ---------- Requests ----------

async fn request(
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<gloo_net::http::Response, String> {
    let name = method.to_string();
    // Nothing may come from the cache: after another organ was loaded the
    // same addresses answer differently.
    let builder = RequestBuilder::new(path)
        .method(method)
        .cache(RequestCache::NoStore);
    let sent = match body {
        Some(body) => builder.json(body).map_err(|e| e.to_string())?.send().await,
        None => builder.send().await,
    };
    let response = sent.map_err(|e| e.to_string())?;
    if !response.ok() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!("{name} {path} → {} {text}", response.status())
            .trim_end()
            .to_string());
    }
    Ok(response)
}

pub async fn get<T: DeserializeOwned>(path: impl AsRef<str>) -> Result<T, String> {
    request(Method::GET, path.as_ref(), None)
        .await?
        .json()
        .await
        .map_err(|e| e.to_string())
}

/// A request whose answer is of no interest.
pub async fn post(path: impl AsRef<str>, body: Value) -> Result<(), String> {
    request(Method::POST, path.as_ref(), Some(&body))
        .await
        .map(|_| ())
}

pub async fn put(path: impl AsRef<str>, body: Value) -> Result<(), String> {
    request(Method::PUT, path.as_ref(), Some(&body))
        .await
        .map(|_| ())
}

pub async fn patch(path: impl AsRef<str>, body: Value) -> Result<(), String> {
    request(Method::PATCH, path.as_ref(), Some(&body))
        .await
        .map(|_| ())
}

pub async fn post_empty(path: impl AsRef<str>) -> Result<(), String> {
    request(Method::POST, path.as_ref(), None).await.map(|_| ())
}

pub async fn post_for<T: DeserializeOwned>(
    path: impl AsRef<str>,
    body: Value,
) -> Result<T, String> {
    request(Method::POST, path.as_ref(), Some(&body))
        .await?
        .json()
        .await
        .map_err(|e| e.to_string())
}

pub async fn delete(path: impl AsRef<str>) -> Result<(), String> {
    request(Method::DELETE, path.as_ref(), None)
        .await
        .map(|_| ())
}

pub async fn delete_with(path: impl AsRef<str>, body: Value) -> Result<(), String> {
    request(Method::DELETE, path.as_ref(), Some(&body))
        .await
        .map(|_| ())
}

pub fn recording_url(name: &str) -> String {
    format!("/recordings/{}", encode(name))
}

pub fn encode(text: &str) -> String {
    js_sys::encode_uri_component(text).into()
}

pub async fn browse(path: Option<String>, extensions: &str) -> Result<Folder, String> {
    let mut query = format!("/config/browse?exts={}", encode(extensions));
    if let Some(path) = path {
        query.push_str(&format!("&path={}", encode(&path)));
    }
    get(&query).await
}

pub async fn console_action(action: Value) -> Result<Console, String> {
    post_for("/console/action", action).await
}

pub async fn console_key(manual: usize, note: u8, on: bool) -> Result<(), String> {
    post(
        "/console/key",
        json!({ "manual": manual, "note": note, "on": on }),
    )
    .await
}

pub async fn set_audio_config(settings: Value) -> Result<(), String> {
    post("/config/audio-settings", settings).await
}

pub async fn update_midi_device(device: Value) -> Result<(), String> {
    post("/config/midi-device", device).await
}
