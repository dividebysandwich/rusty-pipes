use actix_files::NamedFile;
use actix_web::dev::ServerHandle;
use actix_web::rt::time::{Instant, sleep_until};
use actix_web::{App, HttpRequest, HttpResponse, HttpServer, Responder, web};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tokio::sync::broadcast;
use utoipa::{OpenApi, ToSchema};
use utoipa_swagger_ui::SwaggerUi;

use crate::crescendo::{MAX_STEPS, StepTarget};
use crate::crescendo_order::rank_stops;
use crate::app::{AppMessage, LoadingState, MainLoopAction, TuiMessage, WsMessage};
use crate::app_state::{AppState, HeldKeysSender};
use crate::control_learning::LearningState;
use crate::midi_control::Control;
use crate::audio::get_supported_sample_rates;
use crate::combinations::{CombinationButton, CombinationsView, DivisionalsView, MAX_NUMBER};
use crate::concerts::{Concert, Concerts, Piece, Place, ProgramEntry, Section};
use crate::config::{
    self, ConfigShared, MidiDeviceConfig, MidiMappingMode, OrganProfile,
    load_organ_library,
};
use crate::gui_config::build_runtime_config;
use crate::organ_library::update_organ_library;
use crate::midi_file::read_midi_file;
use crate::recordings::{
    self, Recording, RecordingFormat, find_recording, get_recordings_dir, list_recordings,
    set_recording_title,
};

/// A handle that controls the lifecycle of the API Server.
/// When this struct is dropped, the server shuts down and the background thread exits.
pub struct ApiServerHandle {
    handle: ServerHandle,
    /// Signals the MIDI-learn ticker thread to exit. Without this, every
    /// call to `start_api_server` (e.g. on organ reload) would leak a new
    /// ticker thread that holds a strong reference to the old `AppState`,
    /// pinning the old organ's sample data in memory.
    ticker_stop: Arc<AtomicBool>,
}

impl Drop for ApiServerHandle {
    fn drop(&mut self) {
        println!("Stopping API Server...");
        // Tell the ticker thread to exit at its next wake-up. It holds a
        // clone of Arc<Mutex<AppState>>, so releasing it is required for
        // the old AppState (and therefore Arc<Organ>) to be freed.
        self.ticker_stop.store(true, Ordering::Release);
        let handle = self.handle.clone();

        // Actix's stop() method is async, but Drop is sync.
        // We spawn a temporary thread with a minimal runtime just to await the stop signal.
        thread::spawn(move || {
            let sys = actix_web::rt::System::new();
            sys.block_on(async {
                // stop(true) means graceful shutdown (finish processing current requests)
                log::info!("Shutting down API server...");
                handle.stop(true).await;
                log::info!("API server shut down complete.");
            });
        });
    }
}

// --- Data Models ---

#[derive(Deserialize, ToSchema)]
pub struct ChannelUpdateRequest {
    /// True to enable the stop for this channel, False to disable
    active: bool,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct OrganInfoResponse {
    /// The name of the loaded organ definition
    name: String,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct OrganEntryResponse {
    /// Name of the organ
    name: String,
    /// Path relative to library or absolute path
    path: String,
    /// True for the organ that is currently loaded
    is_current: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct LoadOrganRequest {
    /// The path of the organ to load (must match an entry in the library)
    path: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ValueRequest {
    value: f32,
}

#[derive(Deserialize, ToSchema)]
pub struct ReverbRequest {
    index: i32,
    /// Finds the file if the index is from an older list
    name: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct RecordingFormatRequest {
    format: RecordingFormat,
}

#[derive(Deserialize, ToSchema)]
pub struct RecordingTitleRequest {
    /// Empty to remove it
    title: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ReverbMixRequest {
    mix: f32,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct ReverbEntry {
    index: usize,
    name: String,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct AudioSettingsResponse {
    gain: f32,
    polyphony: usize,
    reverb_mix: f32,
    active_reverb_index: Option<usize>,
    /// Where the reverb files belong.
    reverb_dir: String,
    is_recording_midi: bool,
    is_recording_audio: bool,
    /// For how long something is being recorded
    recording_secs: Option<f64>,
    /// The kind of file for audio recordings
    recording_format: RecordingFormat,
}

#[derive(Serialize, ToSchema)]
pub struct MidiFileResponse {
    /// File name
    name: String,
    path: String,
    is_playing: bool,
    /// In seconds, like `duration`
    position: u32,
    duration: u32,
    /// The channels with notes
    channels: Vec<MidiFileChannelResponse>,
}

#[derive(Serialize, ToSchema)]
pub struct MidiFileChannelResponse {
    /// 0-15
    channel: u8,
    /// Name of its track, can be empty
    name: String,
    note_count: usize,
    /// Index of the manual that plays it, or null for silence
    manual: Option<usize>,
}

/// Either `path` or `recording` is needed.
#[derive(Deserialize, ToSchema)]
pub struct MidiFileOpenRequest {
    path: Option<String>,
    /// File name of a recording
    recording: Option<String>,
    /// Start playing it right away
    #[serde(default)]
    play: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiFileSeekRequest {
    /// In seconds
    position: u32,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiFileSkipRequest {
    /// Negative to go back
    seconds: i32,
}

#[derive(Deserialize, ToSchema)]
pub struct MidiFileChannelRequest {
    /// Index of the manual, or null for silence
    manual: Option<usize>,
}

#[derive(Serialize, Clone, ToSchema)]
pub struct TremulantResponse {
    id: String,
    name: String,
    active: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct TremulantSetRequest {
    active: bool,
}

// --- Shared State ---
//
// The server lives for the entire program lifetime. Its `mode` switches as
// the application transitions Idle → Config → (loading) → Play → (loading) →
// Play …, and each handler short-circuits with 503 when called in the wrong
// mode. WebSocket connections persist across mode changes so the loading
// modal can be driven through every transition.

/// Snapshot of the per-mode context. `Idle` is the boot state, used during
/// transitions and when no organ is loaded.
pub enum Mode {
    Idle,
    Config(Arc<Mutex<ConfigShared>>),
    Play(PlayContext),
}

/// All the play-mode resources captured by play-only handlers. Cloning is
/// cheap because every field is either an `Arc` or an `mpsc::Sender`.
#[derive(Clone)]
pub struct PlayContext {
    pub app_state: Arc<Mutex<AppState>>,
    pub audio_tx: Sender<AppMessage>,
    pub tui_tx: Sender<TuiMessage>,
    pub exit_action: Arc<Mutex<MainLoopAction>>,
    /// As they were last listed.
    pub reverb_files: Arc<Mutex<Vec<(String, PathBuf)>>>,
}

pub struct ApiData {
    pub mode: Arc<Mutex<Mode>>,
    pub loading_state: Arc<Mutex<LoadingState>>,
    pub ws_tx: broadcast::Sender<WsMessage>,
    pub held_keys_tx: HeldKeysSender,
}

fn broadcast(data: &web::Data<ApiData>, msg: WsMessage) {
    let _ = data.ws_tx.send(msg);
}

/// Returns a cheap clone of the play-mode context, or `None` if the server
/// is currently in another mode.
fn get_play(data: &web::Data<ApiData>) -> Option<PlayContext> {
    let mode = data.mode.lock().unwrap();
    match &*mode {
        Mode::Play(ctx) => Some(ctx.clone()),
        _ => None,
    }
}

fn get_config(data: &web::Data<ApiData>) -> Option<Arc<Mutex<ConfigShared>>> {
    let mode = data.mode.lock().unwrap();
    match &*mode {
        Mode::Config(shared) => Some(Arc::clone(shared)),
        _ => None,
    }
}

/// Mode-name for the `/mode` endpoint.
fn current_mode_name(data: &web::Data<ApiData>) -> &'static str {
    let mode = data.mode.lock().unwrap();
    match &*mode {
        Mode::Idle => "idle",
        Mode::Config(_) => "config",
        Mode::Play(_) => "play",
    }
}

macro_rules! require_play {
    ($data:expr) => {
        match get_play(&$data) {
            Some(p) => p,
            None => {
                return HttpResponse::ServiceUnavailable()
                    .body("Server is not currently in play mode");
            }
        }
    };
}

macro_rules! require_config {
    ($data:expr) => {
        match get_config(&$data) {
            Some(c) => c,
            None => {
                return HttpResponse::ServiceUnavailable()
                    .body("Server is not currently in configuration mode");
            }
        }
    };
}

// --- OpenAPI Documentation ---

#[derive(OpenApi)]
#[openapi(
    paths(
        get_organ_info,
        get_organ_library,
        load_organ,
        panic,
        get_combinations,
        press_combination_button,
        rename_combination,
        set_general_count,
        set_divisional_count,
        add_manual,
        change_manual,
        remove_manual,
        set_manual_order,
        set_pedal_order,
        add_pedal,
        change_pedal,
        remove_pedal,
        change_step,
        take_step,
        fill_steps,
        reset_steps,
        delete_combination,
        get_concerts,
        add_piece,
        change_piece,
        remove_piece,
        add_concert,
        change_concert,
        remove_concert,
        start_concert,
        go_to_section,
        end_concert,
        get_audio_settings,
        set_gain,
        set_polyphony,
        start_stop_midi_recording,
        start_stop_audio_recording,
        choose_recording_format,
        get_recordings,
        download_recording,
        rename_recording,
        delete_recording,
        get_midi_file,
        open_midi_file,
        close_midi_file,
        play_midi_file,
        stop_midi_file,
        seek_midi_file,
        skip_midi_file,
        set_midi_file_channel,
        get_reverbs,
        set_reverb,
        set_reverb_mix,
        get_tremulants,
        set_tremulant,
        get_controls,
        press_control,
        learn_control,
        learn_control_key,
        confirm_control,
        cancel_control,
        clear_control,
        get_console,
        console_action,
        console_key,
        test_outputs,
        get_console_panels,
        get_console_panel_image,
        reload_console
    ),
    components(
        schemas(
            ChannelUpdateRequest,
            OrganInfoResponse,
            OrganEntryResponse,
            LoadOrganRequest,
            CombinationsView,
            CombinationButton,
            CombinationNameRequest,
            DivisionalsView,
            ButtonCountRequest,
            Concerts,
            Concert,
            Piece,
            ProgramEntry,
            Section,
            Place,
            PieceRequest,
            AddConcertRequest,
            ConcertRequest,
            AddManualRequest,
            AddManualResponse,
            ChangeManualRequest,
            OrderRequest,
            Control,
            LearnedControlResponse,
            LearnKeyRequest,
            LearnedPart,
            ClearControlRequest,
            LearningState,
            ValueRequest,
            ReverbRequest,
            ReverbMixRequest,
            ReverbEntry,
            AudioSettingsResponse,
            TremulantResponse,
            TremulantSetRequest,
        )
    ),
    tags(
        (name = "Rusty Pipes API", description = "Control endpoints for the virtual organ")
    )
)]
struct ApiDoc;

// --- Handlers ---

/// Redirects to the embedded web UI.
#[utoipa::path(get, path = "/", responses((status = 302, description = "Redirect to web UI")))]
async fn index() -> impl Responder {
    HttpResponse::Found()
        .append_header(("Location", "/ui/"))
        .finish()
}

/// Returns the server's current operating mode. The web UI uses this to
/// decide whether to render the configuration view or the play view.
async fn get_mode(data: web::Data<ApiData>) -> impl Responder {
    HttpResponse::Ok().json(serde_json::json!({"mode": current_mode_name(&data)}))
}

/// Returns the active locale and the dictionary of translated strings used
/// by the web UI. Mirrored on the config-mode server.
async fn i18n() -> impl Responder {
    HttpResponse::Ok().json(crate::i18n_web::web_translations())
}

/// Returns information about the currently loaded organ.
#[utoipa::path(
    get, path = "/organ", tag = "General",
    responses((status = 200, body = OrganInfoResponse))
)]
async fn get_organ_info(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    HttpResponse::Ok().json(OrganInfoResponse {
        name: state.organ.name.clone(),
    })
}

/// Returns a list of all organs available in the library.
#[utoipa::path(
    get, path = "/organs", tag = "General",
    responses((status = 200, body = Vec<OrganEntryResponse>))
)]
async fn get_organ_library(data: web::Data<ApiData>) -> impl Responder {
    let current_id = get_play(&data).map(|play| play.app_state.lock().unwrap().organ_id.clone());
    match load_organ_library() {
        Ok(lib) => {
            let response: Vec<OrganEntryResponse> = lib
                .organs
                .iter()
                .map(|p| OrganEntryResponse {
                    name: p.name.clone(),
                    path: p.path.to_string_lossy().to_string(),
                    is_current: current_id.as_ref() == Some(&p.id),
                })
                .collect();
            HttpResponse::Ok().json(response)
        }
        Err(e) => {
            HttpResponse::InternalServerError().body(format!("Failed to load library: {}", e))
        }
    }
}

/// Triggers the application to load a different organ.
/// Note: This will cause the API server to restart shortly after the response is sent.
#[utoipa::path(
    post, path = "/organs/load", tag = "General",
    request_body = LoadOrganRequest,
    responses(
        (status = 200, description = "Reload initiated"),
        (status = 404, description = "Organ not found in library")
    )
)]
async fn load_organ(body: web::Json<LoadOrganRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let target_path_str = &body.path;
    let lib = match load_organ_library() {
        Ok(l) => l,
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };

    let found = lib
        .organs
        .iter()
        .find(|o| o.path.to_string_lossy() == *target_path_str);

    if let Some(profile) = found {
        log::info!("API: Requesting reload of organ: {}", profile.name);

        // Now that the API server is long-lived (a single instance covers
        // the entire program lifetime), reloading no longer involves a
        // WebSocket close. The web UI shows the loading modal in response
        // to LoadingProgress events broadcast by the loader thread.

        // Signal the main loop to reload
        *play.exit_action.lock().unwrap() = MainLoopAction::ReloadOrgan {
            file: profile.path.clone(),
        };

        let _ = play.audio_tx.send(AppMessage::Quit);

        HttpResponse::Ok().json(serde_json::json!({"status": "reloading", "organ": profile.name}))
    } else {
        HttpResponse::NotFound().body("Organ path not found in library")
    }
}

/// Executes the MIDI Panic function (All Notes Off).
#[utoipa::path(
    post, path = "/panic", tag = "General",
    responses((status = 200, description = "Panic executed"))
)]
async fn panic(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();

    state.panic(&play.audio_tx);

    state.add_midi_log("API: Executed Panic (All Notes Off)".into());
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

#[derive(Deserialize, ToSchema)]
pub struct CombinationNameRequest {
    name: String,
}

/// The numbered combinations, and the state of their buttons.
#[utoipa::path(
    get, path = "/combinations", tag = "Combinations",
    responses((status = 200, body = CombinationsView))
)]
async fn get_combinations(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    HttpResponse::Ok().json(state.combinations_view())
}

/// Presses a button: a number calls its combination, or saves it after "set".
#[utoipa::path(
    post, path = "/combinations/press", tag = "Combinations",
    request_body = CombinationButton,
    responses((status = 200, body = CombinationsView), (status = 409))
)]
async fn press_combination_button(
    body: web::Json<CombinationButton>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.press_button(body.into_inner(), &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(state.combinations_view()),
        Err(e) => HttpResponse::Conflict().body(e.to_string()),
    }
}

#[utoipa::path(
    put, path = "/combinations/{number}", tag = "Combinations",
    params(("number" = u16, Path, description = "Number of the combination (0-999)")),
    request_body = CombinationNameRequest,
    responses((status = 200, body = CombinationsView), (status = 404))
)]
async fn rename_combination(
    path: web::Path<u16>,
    body: web::Json<CombinationNameRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    if !state.rename_combination(path.into_inner(), body.name.trim().to_string()) {
        return HttpResponse::NotFound().body("No such combination");
    }
    HttpResponse::Ok().json(state.combinations_view())
}

#[utoipa::path(
    delete, path = "/combinations/{number}", tag = "Combinations",
    params(("number" = u16, Path, description = "Number of the combination (0-999)")),
    responses((status = 200, body = CombinationsView), (status = 404))
)]
async fn delete_combination(path: web::Path<u16>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    if !state.delete_combination(path.into_inner()) {
        return HttpResponse::NotFound().body("No such combination");
    }
    HttpResponse::Ok().json(state.combinations_view())
}

#[derive(Deserialize, ToSchema)]
pub struct ButtonCountRequest {
    /// Up to 20, or 0 for no buttons.
    count: u8,
}

/// Sets how many buttons there are for the combinations from 1 on.
#[utoipa::path(
    put, path = "/combinations/generals", tag = "Combinations",
    request_body = ButtonCountRequest,
    responses((status = 200, body = CombinationsView))
)]
async fn set_general_count(
    body: web::Json<ButtonCountRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.set_general_count(body.count);
    HttpResponse::Ok().json(state.combinations_view())
}

/// Sets how many buttons there are for the combinations of one manual.
#[utoipa::path(
    put, path = "/combinations/divisionals/{manual}", tag = "Combinations",
    params(("manual" = String, Path, description = "ID of the manual")),
    request_body = ButtonCountRequest,
    responses((status = 200, body = CombinationsView), (status = 404))
)]
async fn set_divisional_count(
    path: web::Path<String>,
    body: web::Json<ButtonCountRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.set_divisional_count(&path, body.count) {
        Ok(()) => HttpResponse::Ok().json(state.combinations_view()),
        Err(e) => HttpResponse::NotFound().body(e.to_string()),
    }
}

// --- Concerts ---

#[derive(Deserialize, ToSchema)]
pub struct PieceRequest {
    name: String,
    #[serde(default)]
    sections: Vec<Section>,
}

#[derive(Deserialize, ToSchema)]
pub struct AddConcertRequest {
    name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ConcertRequest {
    name: String,
    program: Vec<ProgramEntry>,
}

/// Returns the pieces, the concerts and the place in the running one.
#[utoipa::path(
    get, path = "/concerts", tag = "Concerts",
    responses((status = 200, body = Concerts))
)]
async fn get_concerts(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    HttpResponse::Ok().json(&play.app_state.lock().unwrap().concerts)
}

/// None if the piece can't be saved like this.
fn check_piece(request: PieceRequest) -> Option<(String, Vec<Section>)> {
    let name = request.name.trim().to_string();
    let is_valid = !name.is_empty() && request.sections.iter().all(|s| s.number <= MAX_NUMBER);
    let to_trimmed = |section: Section| Section {
        name: section.name.trim().to_string(),
        ..section
    };
    is_valid.then(|| (name, request.sections.into_iter().map(to_trimmed).collect()))
}

/// Adds a piece that concerts can link to.
#[utoipa::path(
    post, path = "/pieces", tag = "Concerts",
    request_body = PieceRequest,
    responses((status = 200, description = "ID of the new piece"), (status = 400))
)]
async fn add_piece(body: web::Json<PieceRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let Some((name, sections)) = check_piece(body.into_inner()) else {
        return HttpResponse::BadRequest().body("A piece needs a name and valid numbers");
    };
    let mut state = play.app_state.lock().unwrap();
    let id = state.concerts.add_piece(name, sections);
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "id": id }))
}

/// Changes a piece in all concerts that have it.
#[utoipa::path(
    put, path = "/pieces/{piece_id}", tag = "Concerts",
    request_body = PieceRequest,
    params(("piece_id" = u32, Path)),
    responses((status = 200), (status = 400), (status = 404))
)]
async fn change_piece(
    path: web::Path<u32>,
    body: web::Json<PieceRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let Some((name, sections)) = check_piece(body.into_inner()) else {
        return HttpResponse::BadRequest().body("A piece needs a name and valid numbers");
    };
    let mut state = play.app_state.lock().unwrap();
    let edit = |concerts: &mut Concerts| concerts.change_piece(*path, name, sections);
    match state.edit_concerts(edit, &play.audio_tx) {
        true => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        false => HttpResponse::NotFound().body("Piece not found"),
    }
}

/// Removes a piece, also from all concerts. The combinations stay.
#[utoipa::path(
    delete, path = "/pieces/{piece_id}", tag = "Concerts",
    params(("piece_id" = u32, Path)),
    responses((status = 200))
)]
async fn remove_piece(path: web::Path<u32>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.concerts.remove_piece(*path);
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Adds a concert.
#[utoipa::path(
    post, path = "/concerts", tag = "Concerts",
    request_body = AddConcertRequest,
    responses((status = 200, description = "ID of the new concert"), (status = 400))
)]
async fn add_concert(
    body: web::Json<AddConcertRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let name = body.name.trim();
    if name.is_empty() {
        return HttpResponse::BadRequest().body("The concert needs a name");
    }
    let mut state = play.app_state.lock().unwrap();
    let id = state.concerts.add_concert(name.to_string());
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "id": id }))
}

/// Changes the name and the program of a concert.
#[utoipa::path(
    put, path = "/concerts/{concert_id}", tag = "Concerts",
    request_body = ConcertRequest,
    params(("concert_id" = u32, Path)),
    responses((status = 200), (status = 400))
)]
async fn change_concert(
    path: web::Path<u32>,
    body: web::Json<ConcertRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let ConcertRequest { name, program } = body.into_inner();
    let name = name.trim().to_string();
    let mut state = play.app_state.lock().unwrap();
    if name.is_empty() || !state.concerts.change_concert(*path, name, program) {
        return HttpResponse::BadRequest().body("A concert needs a name and existing pieces");
    }
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Removes a concert. Its pieces stay.
#[utoipa::path(
    delete, path = "/concerts/{concert_id}", tag = "Concerts",
    params(("concert_id" = u32, Path)),
    responses((status = 200))
)]
async fn remove_concert(path: web::Path<u32>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.concerts.remove_concert(*path);
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

/// Starts a concert with its first section.
#[utoipa::path(
    post, path = "/concerts/{concert_id}/start", tag = "Concerts",
    params(("concert_id" = u32, Path)),
    responses((status = 200), (status = 400, description = "It has no sections"), (status = 409))
)]
async fn start_concert(path: web::Path<u32>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let Some(place) = state.concerts.find_first(*path) else {
        return HttpResponse::BadRequest().body("The concert has no sections");
    };
    match state.go_to_section(place, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        Err(e) => HttpResponse::Conflict().body(e.to_string()),
    }
}

/// Goes to a section of a concert, which is then the running one.
#[utoipa::path(
    put, path = "/concert-place", tag = "Concerts",
    request_body = Place,
    responses((status = 200), (status = 404, description = "No such section"), (status = 409))
)]
async fn go_to_section(body: web::Json<Place>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    if state.concerts.find_section(*body).is_none() {
        return HttpResponse::NotFound().body("No such section");
    }
    match state.go_to_section(*body, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({ "status": "success" })),
        Err(e) => HttpResponse::Conflict().body(e.to_string()),
    }
}

/// Ends the running concert. The stops stay as they are.
#[utoipa::path(
    delete, path = "/concert-place", tag = "Concerts",
    responses((status = 200))
)]
async fn end_concert(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.concerts.end();
    state.concerts_changed();
    HttpResponse::Ok().json(serde_json::json!({ "status": "success" }))
}

// --- Manuals and pedals of the player ---

/// The longest name of an added manual.
const MAX_MANUAL_NAME: usize = 100;

#[derive(Deserialize, ToSchema)]
pub struct AddManualRequest {
    name: String,
}

#[derive(Serialize, ToSchema)]
pub struct AddManualResponse {
    /// Of the new manual
    id: String,
}

/// What is missing stays as it is.
#[derive(Deserialize, ToSchema)]
pub struct ChangeManualRequest {
    name: Option<String>,
    /// Indices of stops of the organ that can be drawn on the manual.
    stops: Option<BTreeSet<usize>>,
}

#[derive(Deserialize, ToSchema)]
pub struct OrderRequest {
    /// Every ID once, or none for the order of the organ.
    order: Vec<String>,
}

fn is_manual_name(name: &str) -> bool {
    (1..=MAX_MANUAL_NAME).contains(&name.chars().count())
}

/// Adds a manual to the organ. It has no stops of its own, but can play those of the others.
#[utoipa::path(
    post, path = "/console/manuals", tag = "Console",
    request_body = AddManualRequest,
    responses((status = 200, body = AddManualResponse), (status = 400))
)]
async fn add_manual(body: web::Json<AddManualRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let name = body.name.trim().to_string();
    if !is_manual_name(&name) {
        return HttpResponse::BadRequest().body("The manual needs a name");
    }
    let id = play
        .app_state
        .lock()
        .unwrap()
        .add_manual(name, &play.audio_tx);
    HttpResponse::Ok().json(AddManualResponse { id })
}

/// Renames an added manual or chooses the stops that it plays.
#[utoipa::path(
    patch, path = "/console/manuals/{id}", tag = "Console",
    params(("id" = String, Path, description = "ID of the added manual")),
    request_body = ChangeManualRequest,
    responses((status = 200), (status = 400))
)]
async fn change_manual(
    path: web::Path<String>,
    body: web::Json<ChangeManualRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let ChangeManualRequest { name, stops } = body.into_inner();
    let name = name.map(|name| name.trim().to_string());
    if name.as_ref().is_some_and(|name| !is_manual_name(name)) {
        return HttpResponse::BadRequest().body("The manual needs a name");
    }
    let mut state = play.app_state.lock().unwrap();
    to_response(state.change_manual(&path, name, stops, &play.audio_tx))
}

/// Removes an added manual with its combinations and the keyboard assigned to it.
#[utoipa::path(
    delete, path = "/console/manuals/{id}", tag = "Console",
    params(("id" = String, Path, description = "ID of the added manual")),
    responses((status = 200), (status = 400))
)]
async fn remove_manual(path: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    to_response(state.remove_manual(&path, &play.audio_tx))
}

/// Places the manuals on the page, from the lowest to the highest one. Pedalboards have no place.
#[utoipa::path(
    put, path = "/console/manuals/order", tag = "Console",
    request_body = OrderRequest,
    responses((status = 200), (status = 400))
)]
async fn set_manual_order(
    body: web::Json<OrderRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    to_response(state.set_manual_order(body.into_inner().order))
}

/// Places the swell pedals on the page, from left to right.
#[utoipa::path(
    put, path = "/console/pedals/order", tag = "Console",
    request_body = OrderRequest,
    responses((status = 200), (status = 400))
)]
async fn set_pedal_order(
    body: web::Json<OrderRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    to_response(state.set_pedal_order(body.into_inner().order))
}

/// What is missing stays as it is.
#[derive(Deserialize, ToSchema)]
pub struct ChangePedalRequest {
    name: Option<String>,
    /// New steps sound like the last one.
    step_count: Option<u8>,
}

/// Either a stop or a coupler.
#[derive(Deserialize, ToSchema)]
pub struct ChangeStepRequest {
    /// ID of a stop, also of one on an added manual
    stop: Option<String>,
    /// ID of a coupler
    coupler: Option<String>,
    active: bool,
}

/// Adds a crescendo pedal, which plays more stops the further it is open.
#[utoipa::path(
    post, path = "/console/pedals", tag = "Console",
    request_body = AddManualRequest,
    responses((status = 200, body = AddManualResponse), (status = 400))
)]
async fn add_pedal(body: web::Json<AddManualRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let name = body.name.trim().to_string();
    if !is_manual_name(&name) {
        return HttpResponse::BadRequest().body("The pedal needs a name");
    }
    let mut state = play.app_state.lock().unwrap();
    let id = state.add_pedal(name, &play.audio_tx);
    HttpResponse::Ok().json(AddManualResponse { id })
}

/// Renames an added pedal or changes the number of steps of a crescendo pedal.
#[utoipa::path(
    patch, path = "/console/pedals/{id}", tag = "Console",
    params(("id" = String, Path, description = "ID of the added pedal")),
    request_body = ChangePedalRequest,
    responses((status = 200), (status = 400))
)]
async fn change_pedal(
    path: web::Path<String>,
    body: web::Json<ChangePedalRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let ChangePedalRequest { name, step_count } = body.into_inner();
    let name = name.map(|name| name.trim().to_string());
    if name.as_ref().is_some_and(|name| !is_manual_name(name)) {
        return HttpResponse::BadRequest().body("The pedal needs a name");
    }
    if step_count.is_some_and(|count| !(1..=MAX_STEPS).contains(&count)) {
        return HttpResponse::BadRequest().body(format!("A pedal has 1 to {} steps", MAX_STEPS));
    }
    let mut state = play.app_state.lock().unwrap();
    to_response(state.change_pedal(&path, name, step_count, &play.audio_tx))
}

/// Removes an added pedal with its steps.
#[utoipa::path(
    delete, path = "/console/pedals/{id}", tag = "Console",
    params(("id" = String, Path, description = "ID of the added pedal")),
    responses((status = 200), (status = 400))
)]
async fn remove_pedal(path: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    to_response(state.remove_pedal(&path, &play.audio_tx))
}

/// Switches a stop or coupler of a crescendo pedal on or off from a step on: until the end, or
/// until the step from which it already is.
#[utoipa::path(
    put, path = "/console/pedals/{id}/steps/{step}", tag = "Console",
    params(
        ("id" = String, Path, description = "ID of the added pedal"),
        ("step" = u8, Path, description = "From 1")
    ),
    request_body = ChangeStepRequest,
    responses((status = 200), (status = 400))
)]
async fn change_step(
    path: web::Path<(String, u8)>,
    body: web::Json<ChangeStepRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let (id, step) = path.into_inner();
    let target = match (&body.stop, &body.coupler) {
        (Some(stop), None) => StepTarget::Stop(stop),
        (None, Some(coupler)) => StepTarget::Coupler(coupler),
        _ => return HttpResponse::BadRequest().body("Either a stop or a coupler is needed"),
    };
    let mut state = play.app_state.lock().unwrap();
    to_response(state.set_step(&id, step, target, body.active, &play.audio_tx))
}

/// Takes the drawn stops and couplers into a step of a crescendo pedal.
#[utoipa::path(
    post, path = "/console/pedals/{id}/steps/{step}/take", tag = "Console",
    params(
        ("id" = String, Path, description = "ID of the added pedal"),
        ("step" = u8, Path, description = "From 1")
    ),
    responses((status = 200), (status = 400))
)]
async fn take_step(path: web::Path<(String, u8)>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let (id, step) = path.into_inner();
    let mut state = play.app_state.lock().unwrap();
    to_response(state.take_step(&id, step, &play.audio_tx))
}

/// Replaces all steps of a crescendo pedal by the stops of the organ from soft to loud. Their
/// samples are measured for it, which takes a moment.
#[utoipa::path(
    post, path = "/console/pedals/{id}/fill", tag = "Console",
    params(("id" = String, Path, description = "ID of the pedal")),
    responses((status = 200), (status = 400), (status = 409))
)]
async fn fill_steps(path: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let organ = Arc::clone(&play.app_state.lock().unwrap().organ);
    let ranked = match web::block(move || rank_stops(&organ)).await {
        Ok(Ok(ranked)) => ranked,
        Ok(Err(e)) => return HttpResponse::InternalServerError().body(e.to_string()),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };
    if ranked.is_empty() {
        return HttpResponse::BadRequest().body("The stops can't be measured");
    }
    // The organ may have been closed or loaded again in the meantime
    let current = require_play!(data);
    if !Arc::ptr_eq(&current.app_state, &play.app_state) {
        return HttpResponse::Conflict().body("Another organ has been loaded");
    }
    let mut state = play.app_state.lock().unwrap();
    to_response(state.fill_steps(&path, &ranked, &play.audio_tx))
}

/// Gives a crescendo pedal the steps back that came with the organ.
#[utoipa::path(
    post, path = "/console/pedals/{id}/reset", tag = "Console",
    params(("id" = String, Path, description = "ID of the pedal")),
    responses((status = 200), (status = 400))
)]
async fn reset_steps(path: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    to_response(state.reset_steps(&path, &play.audio_tx))
}

fn to_response(result: anyhow::Result<()>) -> HttpResponse {
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

// --- Audio & Config Handlers ---

/// Get current audio settings.
#[utoipa::path(
    get, path = "/audio/settings", tag = "Audio",
    responses((status = 200, body = AudioSettingsResponse))
)]
async fn get_audio_settings(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let reverb_files = play.reverb_files.lock().unwrap();
    let resp = AudioSettingsResponse {
        gain: state.gain,
        polyphony: state.polyphony,
        reverb_mix: state.reverb_mix,
        active_reverb_index: state
            .reverb_file
            .as_ref()
            .and_then(|file| reverb_files.iter().position(|(_, path)| path == file)),
        reverb_dir: config::get_reverb_directory()
            .map_or_else(|_| String::new(), |dir| dir.display().to_string()),
        is_recording_midi: state.is_recording_midi,
        is_recording_audio: state.is_recording_audio,
        recording_secs: state.recording_since().map(|start| start.elapsed().as_secs_f64()),
        recording_format: state.recording_format,
    };
    HttpResponse::Ok().json(resp)
}

/// Set Master Gain (0.0 - 2.0).
#[utoipa::path(
    post, path = "/audio/gain", tag = "Audio",
    request_body = ValueRequest,
    responses((status = 200))
)]
async fn set_gain(body: web::Json<ValueRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let gain = {
        let mut state = play.app_state.lock().unwrap();
        state.gain = body.value.clamp(0.0, 2.0);
        let _ = play.audio_tx.send(AppMessage::SetGain(state.gain));
        state.persist_settings();
        state.gain
    };
    broadcast(&data, WsMessage::AudioChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "gain": gain}))
}

/// Set Polyphony limit (minimum 1).
#[utoipa::path(
    post, path = "/audio/polyphony", tag = "Audio",
    request_body = ValueRequest,
    responses((status = 200))
)]
async fn set_polyphony(body: web::Json<ValueRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let polyphony = {
        let mut state = play.app_state.lock().unwrap();
        state.polyphony = (body.value as usize).max(1);
        let _ = play
            .audio_tx
            .send(AppMessage::SetPolyphony(state.polyphony));
        state.persist_settings();
        state.polyphony
    };
    broadcast(&data, WsMessage::AudioChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "polyphony": polyphony}))
}

/// Start or Stop MIDI Recording.
#[utoipa::path(
    post, path = "/record/midi", tag = "Recording",
    request_body = ChannelUpdateRequest, 
    responses((status = 200))
)]
async fn start_stop_midi_recording(
    body: web::Json<ChannelUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let active = body.active;
    {
        let mut state = play.app_state.lock().unwrap();
        state.set_midi_recording(active, &play.audio_tx);
        let change = if active { "Started" } else { "Stopped" };
        state.add_midi_log(format!("API: {change} MIDI Recording"));
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "recording_midi": active}))
}

/// Start or Stop Audio Recording, in the chosen kind of file.
#[utoipa::path(
    post, path = "/record/audio", tag = "Recording",
    request_body = ChannelUpdateRequest, 
    responses((status = 200))
)]
async fn start_stop_audio_recording(
    body: web::Json<ChannelUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let active = body.active;
    {
        let mut state = play.app_state.lock().unwrap();
        state.set_audio_recording(active, &play.audio_tx);
        let change = if active { "Started" } else { "Stopped" };
        state.add_midi_log(format!("API: {change} Audio Recording"));
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "recording_audio": active}))
}

/// Choose the kind of file for audio recordings. Refused while one is running.
#[utoipa::path(
    post, path = "/record/format", tag = "Recording",
    request_body = RecordingFormatRequest,
    responses((status = 200), (status = 400, description = "A recording is running"))
)]
async fn choose_recording_format(
    body: web::Json<RecordingFormatRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    match state.set_recording_format(body.format) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// List the finished recordings, the latest first.
#[utoipa::path(
    get, path = "/recordings", tag = "Recording",
    responses((status = 200, body = Vec<Recording>))
)]
async fn get_recordings() -> impl Responder {
    match web::block(|| list_recordings(&get_recordings_dir()?)).await {
        Ok(Ok(recordings)) => HttpResponse::Ok().json(recordings),
        Ok(Err(e)) => HttpResponse::InternalServerError().body(format!("{:#}", e)),
        Err(e) => HttpResponse::InternalServerError().body(e.to_string()),
    }
}

/// Download a recording. Supports ranges, so that players can jump.
#[utoipa::path(
    get, path = "/recordings/{name}", tag = "Recording",
    params(("name" = String, Path, description = "File name")),
    responses((status = 200), (status = 404, description = "No such recording"))
)]
async fn download_recording(name: web::Path<String>, request: HttpRequest) -> impl Responder {
    let path = match get_recordings_dir().and_then(|dir| find_recording(&dir, &name)) {
        Ok(path) => path,
        Err(e) => return HttpResponse::NotFound().body(e.to_string()),
    };
    match NamedFile::open(path) {
        // Its file name would win over the title that the page gives the download
        Ok(file) => file.disable_content_disposition().into_response(&request),
        Err(e) => HttpResponse::NotFound().body(e.to_string()),
    }
}

/// Give a recording a title. The file keeps its name.
#[utoipa::path(
    post, path = "/recordings/{name}", tag = "Recording",
    params(("name" = String, Path, description = "File name")),
    request_body = RecordingTitleRequest,
    responses((status = 200), (status = 400, description = "No such recording"))
)]
async fn rename_recording(
    name: web::Path<String>,
    body: web::Json<RecordingTitleRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let renamed =
        get_recordings_dir().and_then(|dir| set_recording_title(&dir, &name, &body.title));
    if let Err(e) = renamed {
        return HttpResponse::BadRequest().body(e.to_string());
    }
    broadcast(&data, WsMessage::RecordingsChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

/// Delete a recording for good.
#[utoipa::path(
    delete, path = "/recordings/{name}", tag = "Recording",
    params(("name" = String, Path, description = "File name")),
    responses((status = 200), (status = 404, description = "No such recording"))
)]
async fn delete_recording(name: web::Path<String>, data: web::Data<ApiData>) -> impl Responder {
    let found = get_recordings_dir().and_then(|dir| Ok((find_recording(&dir, &name)?, dir)));
    let (path, dir) = match found {
        Ok(found) => found,
        Err(e) => return HttpResponse::NotFound().body(e.to_string()),
    };
    if let Some(play) = get_play(&data) {
        let mut state = play.app_state.lock().unwrap();
        state.forget_midi_file(&path, &play.audio_tx);
    }
    if let Err(e) = recordings::delete_recording(&dir, &name) {
        return HttpResponse::InternalServerError().body(e.to_string());
    }
    broadcast(&data, WsMessage::RecordingsChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

fn respond_to(result: anyhow::Result<()>) -> HttpResponse {
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "success"})),
        Err(e) => HttpResponse::BadRequest().body(format!("{:#}", e)),
    }
}

/// Get the open MIDI file with the manuals that play its channels, or null.
#[utoipa::path(
    get, path = "/midi-file", tag = "MIDI file",
    responses((status = 200, body = Option<MidiFileResponse>))
)]
async fn get_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let channels = state.list_file_channels().into_iter();
    let channels = channels.map(|(channel, manual)| MidiFileChannelResponse {
        channel: channel.channel,
        name: channel.name,
        note_count: channel.note_count,
        manual,
    });
    let file = state.midi_file_path.as_ref().map(|path| MidiFileResponse {
        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        path: path.to_string_lossy().into_owned(),
        is_playing: state.is_midi_file_playing(),
        position: state.midi_current_time_secs,
        duration: state.midi_total_time_secs,
        channels: channels.collect(),
    });
    HttpResponse::Ok().json(file)
}

/// Open a MIDI file that is on the computer the organ runs on.
#[utoipa::path(
    post, path = "/midi-file", tag = "MIDI file",
    request_body = MidiFileOpenRequest,
    responses((status = 200), (status = 400, description = "Not a readable MIDI file"))
)]
async fn open_midi_file(
    body: web::Json<MidiFileOpenRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let body = body.into_inner();
    let path = match (body.path, body.recording) {
        (Some(path), None) => PathBuf::from(path),
        (None, Some(name)) => {
            match get_recordings_dir().and_then(|dir| find_recording(&dir, &name)) {
                Ok(path) => path,
                Err(e) => return HttpResponse::BadRequest().body(e.to_string()),
            }
        }
        _ => return HttpResponse::BadRequest().body("Either a path or a recording is needed"),
    };
    let extension = path.extension().map(|e| e.to_ascii_lowercase());
    if !extension.is_some_and(|e| e == "mid" || e == "midi") {
        return HttpResponse::BadRequest().body("Not a MIDI file");
    }
    // Reading can take long, so nothing may wait for it
    let to_read = path.clone();
    let info = match web::block(move || read_midi_file(&to_read)).await {
        Ok(Ok(info)) => info,
        Ok(Err(e)) => return HttpResponse::BadRequest().body(format!("{:#}", e)),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };
    let mut state = play.app_state.lock().unwrap();
    state.open_midi_file(path, info, &play.audio_tx);
    let result = match body.play {
        true => state.play_midi_file(&play.tui_tx),
        false => Ok(()),
    };
    respond_to(result)
}

/// Close the MIDI file, also while it is played. The file itself stays.
#[utoipa::path(post, path = "/midi-file/close", tag = "MIDI file", responses((status = 200)))]
async fn close_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    play.app_state.lock().unwrap().close_midi_file(&play.audio_tx);
    respond_to(Ok(()))
}

/// Play the open MIDI file from its beginning.
#[utoipa::path(
    post, path = "/midi-file/play", tag = "MIDI file",
    responses((status = 200), (status = 400, description = "No MIDI file is open"))
)]
async fn play_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.play_midi_file(&play.tui_tx))
}

#[utoipa::path(post, path = "/midi-file/stop", tag = "MIDI file", responses((status = 200)))]
async fn stop_midi_file(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    play.app_state.lock().unwrap().stop_midi_file(&play.audio_tx);
    respond_to(Ok(()))
}

/// Jump to a position in the MIDI file that is played.
#[utoipa::path(
    post, path = "/midi-file/seek", tag = "MIDI file",
    request_body = MidiFileSeekRequest,
    responses((status = 200), (status = 400, description = "No MIDI file is played"))
)]
async fn seek_midi_file(
    body: web::Json<MidiFileSeekRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.seek_midi_file(body.position, &play.audio_tx))
}

/// Jump back or forward from the current position of the MIDI file that is played.
#[utoipa::path(
    post, path = "/midi-file/skip", tag = "MIDI file",
    request_body = MidiFileSkipRequest,
    responses((status = 200), (status = 400, description = "No MIDI file is played"))
)]
async fn skip_midi_file(
    body: web::Json<MidiFileSkipRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.skip_midi_file(body.seconds, &play.audio_tx))
}

/// Let a manual play a channel of the open MIDI file, or none.
#[utoipa::path(
    post, path = "/midi-file/channels/{channel}", tag = "MIDI file",
    request_body = MidiFileChannelRequest,
    params(("channel" = u8, Path, description = "Channel in the file (0-15)")),
    responses((status = 200), (status = 400))
)]
async fn set_midi_file_channel(
    channel: web::Path<u8>,
    body: web::Json<MidiFileChannelRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    respond_to(state.set_file_manual(channel.into_inner(), body.manual, &play.audio_tx))
}

/// Get available Impulse Response (Reverb) files.
#[utoipa::path(
    get, path = "/audio/reverbs", tag = "Audio",
    responses((status = 200, body = Vec<ReverbEntry>))
)]
async fn get_reverbs(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut files = config::get_available_ir_files();
    let active = play.app_state.lock().unwrap().reverb_file.clone();
    // It can be from another folder
    if let Some(path) = active
        && !files.iter().any(|(_, other)| *other == path)
    {
        let name = path.file_stem().unwrap_or_default();
        files.push((name.to_string_lossy().into_owned(), path));
    }
    let list: Vec<ReverbEntry> = files
        .iter()
        .enumerate()
        .map(|(i, (name, _))| ReverbEntry {
            index: i,
            name: name.clone(),
        })
        .collect();
    let previous = std::mem::replace(&mut *play.reverb_files.lock().unwrap(), files.clone());
    if previous != files {
        // The same index may be another file now
        broadcast(&data, WsMessage::ReverbsChanged);
    }
    HttpResponse::Ok().json(list)
}

/// The file at the index, unless another name was asked for.
fn find_reverb<'a>(
    files: &'a [(String, PathBuf)],
    index: usize,
    name: Option<&str>,
) -> Option<&'a (String, PathBuf)> {
    let is_wanted = |file: &&(String, PathBuf)| name.is_none_or(|name| file.0 == name);
    let wanted = files.get(index).filter(is_wanted);
    wanted.or_else(|| files.iter().find(|file| name == Some(file.0.as_str())))
}

/// Set active Reverb by index (-1 to disable).
#[utoipa::path(
    post, path = "/audio/reverbs/select", tag = "Audio",
    request_body = ReverbRequest,
    responses((status = 200))
)]
async fn set_reverb(body: web::Json<ReverbRequest>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let idx = body.index;

    if idx < 0 {
        let mut state = play.app_state.lock().unwrap();
        state.choose_reverb(None, &play.audio_tx);
        return HttpResponse::Ok().json(serde_json::json!({"status": "disabled"}));
    }

    let chosen = {
        let files = play.reverb_files.lock().unwrap();
        find_reverb(&files, idx as usize, body.name.as_deref()).cloned()
    };
    let Some((name, path)) = chosen else {
        return HttpResponse::BadRequest().body("Invalid reverb index");
    };
    {
        let mut state = play.app_state.lock().unwrap();
        state.choose_reverb(Some(path), &play.audio_tx);
        state.add_midi_log(format!("API: Reverb set to '{}'", name));
    }
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "reverb": name}))
}

/// Set Reverb Mix (0.0 - 1.0).
#[utoipa::path(
    post, path = "/audio/reverbs/mix", tag = "Audio",
    request_body = ReverbMixRequest,
    responses((status = 200))
)]
async fn set_reverb_mix(
    body: web::Json<ReverbMixRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mix = {
        let mut state = play.app_state.lock().unwrap();
        state.reverb_mix = body.mix.clamp(0.0, 1.0);
        let _ = play
            .audio_tx
            .send(AppMessage::SetReverbWetDry(state.reverb_mix));
        state.persist_settings();
        state.reverb_mix
    };
    broadcast(&data, WsMessage::AudioChanged);
    HttpResponse::Ok().json(serde_json::json!({"status": "success", "mix": mix}))
}

// --- Console ---

/// Get the console: manuals with their stops, couplers, tremulants and
/// divisional combinations, plus generals, enclosures and perspectives.
#[utoipa::path(
    get, path = "/console", tag = "Console",
    responses((status = 200, description = "Console state. `available` is false when the organ definition has no console information."))
)]
async fn get_console(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    HttpResponse::Ok().json(state.console_view())
}

/// Apply one console action.
///
/// The body is a JSON object tagged by `action`, for example
/// `{"action":"toggle_stop","index":3}`, `{"action":"set_coupler","index":0,"on":true}`,
/// `{"action":"toggle_tremulant","id":"001"}`, `{"action":"combination","index":2}`,
/// `{"action":"set_capture","on":true}`, `{"action":"cancel"}`,
/// `{"action":"set_enclosure","index":0,"position":0.5}`,
/// `{"action":"set_perspective_pair","index":1,"pair":2}`,
/// `{"action":"set_perspective_enabled","index":1,"on":true}` or
/// `{"action":"set_manual_channel","index":0,"channel":2}`.
#[utoipa::path(
    post, path = "/console/action", tag = "Console",
    responses((status = 200, description = "The console state after the action"), (status = 400))
)]
async fn console_action(
    body: web::Json<crate::console_state::ConsoleAction>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.console_action(body.into_inner(), &play.audio_tx);
    HttpResponse::Ok().json(state.console_view())
}

#[derive(Deserialize, ToSchema)]
struct ConsoleKeyRequest {
    /// Index of the manual, as in the console state.
    manual: usize,
    /// MIDI note number of the key.
    note: u8,
    /// True to press the key, false to release it.
    on: bool,
}

/// Press or release a key of a manual, as the keys of the graphical console do.
#[utoipa::path(
    post, path = "/console/key", tag = "Console",
    request_body = ConsoleKeyRequest,
    responses((status = 200), (status = 400))
)]
async fn console_key(
    body: web::Json<ConsoleKeyRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    if body.note > 127 {
        return HttpResponse::BadRequest().body("Note out of range");
    }
    let mut state = play.app_state.lock().unwrap();
    state.play_manual_key(body.manual, body.note, if body.on { 100 } else { 0 }, &play.audio_tx);
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

/// Play a short sound on a pair of outputs, first left and then right.
#[utoipa::path(
    post, path = "/audio/outputs/{pair}/test", tag = "Audio",
    params(("pair" = usize, Path, description = "Index in `output_pairs` of the console state")),
    responses((status = 200), (status = 404))
)]
async fn test_outputs(path: web::Path<usize>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let pair = path.into_inner();
    if pair >= play.app_state.lock().unwrap().console.output_pair_count {
        return HttpResponse::NotFound().body("Outputs not found");
    }
    let _ = play.audio_tx.send(AppMessage::TestOutputPair(pair));
    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

/// Get the graphical console: the panels of the organ definition with all
/// their elements placed in panel pixels. Images are numbers to be fetched
/// from `/console/panels/image/{number}`. `available` is false when the
/// organ does not draw a console.
#[utoipa::path(
    get, path = "/console/panels", tag = "Console",
    responses((status = 200, description = "Panels of the graphical console"))
)]
async fn get_console_panels(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let (organ, organ_id) = {
        let state = play.app_state.lock().unwrap();
        (state.organ.clone(), state.organ_id.clone())
    };
    let mut view = match &organ.console_graphics {
        Some(graphics) => graphics.to_json(),
        None => serde_json::json!({"panels": [], "default_panel": 0}),
    };
    view["available"] = serde_json::json!(organ.console_graphics.is_some());
    // Lets clients tell the images of one organ from those of another.
    view["organ_id"] = serde_json::json!(organ_id);
    HttpResponse::Ok().json(view)
}

/// Get one image of the graphical console, with its transparency applied.
#[utoipa::path(
    get, path = "/console/panels/image/{number}", tag = "Console",
    params(("number" = usize, Path, description = "Image number from `/console/panels`")),
    responses((status = 200, description = "The image"), (status = 404))
)]
async fn get_console_panel_image(path: web::Path<usize>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let organ = play.app_state.lock().unwrap().organ.clone();
    let image = organ
        .console_graphics
        .as_ref()
        .and_then(|g| g.image_table().get(*path).map(|i| (*i).clone()));
    let Some(image) = image else {
        return HttpResponse::NotFound().body("No such image");
    };
    let loaded = web::block(move || -> Option<(&'static str, Vec<u8>)> {
        let extension = image
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let content_type = match extension.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "bmp" => Some("image/bmp"),
            "gif" => Some("image/gif"),
            _ => None,
        };
        // A file browsers can show is sent as it is; one with a mask, or in
        // another format, is turned into a PNG.
        if let (Some(content_type), None) = (content_type, &image.mask) {
            return std::fs::read(&image.path).ok().map(|bytes| (content_type, bytes));
        }
        let rgba = crate::console_graphics::load_rgba(&image, 16384).ok()?;
        let mut png = std::io::Cursor::new(Vec::new());
        rgba.write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(("image/png", png.into_inner()))
    })
    .await;
    match loaded {
        Ok(Some((content_type, bytes))) => HttpResponse::Ok()
            .content_type(content_type)
            .insert_header(("Cache-Control", "private, max-age=86400"))
            .body(bytes),
        _ => HttpResponse::NotFound().body("Image could not be read"),
    }
}

/// Reload the organ, which applies a changed perspective selection.
#[utoipa::path(
    post, path = "/console/reload", tag = "Console",
    responses((status = 200))
)]
async fn reload_console(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let file = play.app_state.lock().unwrap().organ_file.clone();
    if file.as_os_str().is_empty() {
        return HttpResponse::InternalServerError().body("Organ file unknown");
    }
    *play.exit_action.lock().unwrap() = MainLoopAction::ReloadOrgan { file };
    let _ = play.audio_tx.send(AppMessage::Quit);
    HttpResponse::Ok().json(serde_json::json!({"status": "reloading"}))
}

/// Get list of Tremulants and their status.
#[utoipa::path(
    get, path = "/tremulants", tag = "Tremulants",
    responses((status = 200, body = Vec<TremulantResponse>))
)]
async fn get_tremulants(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let mut list = Vec::new();

    let mut trem_ids: Vec<_> = state.organ.tremulants.keys().collect();
    trem_ids.sort();

    for id in trem_ids {
        let trem = &state.organ.tremulants[id];
        let active = state.is_tremulant_shown(id);
        list.push(TremulantResponse {
            id: id.clone(),
            name: trem.name.clone(),
            active,
        });
    }
    HttpResponse::Ok().json(list)
}

/// Enable/Disable a Tremulant by ID.
#[utoipa::path(
    post, path = "/tremulants/{trem_id}", tag = "Tremulants",
    request_body = TremulantSetRequest,
    params(
        ("trem_id" = String, Path, description = "Tremulant ID")
    ),
    responses((status = 200), (status = 404))
)]
async fn set_tremulant(
    path: web::Path<String>,
    body: web::Json<TremulantSetRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let trem_id = path.into_inner();
    let mut state = play.app_state.lock().unwrap();

    if !state.organ.tremulants.contains_key(&trem_id) {
        return HttpResponse::NotFound().body("Tremulant ID not found");
    }

    state.set_tremulant_active(trem_id.clone(), body.active, &play.audio_tx);

    let action = if body.active { "Enabled" } else { "Disabled" };
    state.add_midi_log(format!("API: {} Tremulant '{}'", action, trem_id));

    HttpResponse::Ok().json(serde_json::json!({"status": "success"}))
}

#[derive(Serialize, ToSchema)]
pub struct LearnedControlResponse {
    control: Control,
    /// The MIDI events that press it. If there are two, they switch it on and off.
    events: Vec<String>,
    /// The key of the computer that presses it
    key: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct LearnKeyRequest {
    /// "F1", "A" or "Home", as browsers name them
    key: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LearnedPart {
    Events,
    Key,
}

#[derive(Deserialize, ToSchema)]
pub struct ClearControlRequest {
    control: Control,
    /// Without it, both are cleared
    part: Option<LearnedPart>,
}

/// Lists what was learned for the stops, couplers, tremulants and buttons.
#[utoipa::path(
    get, path = "/controls", tag = "MIDI Learn",
    responses((status = 200, body = Vec<LearnedControlResponse>))
)]
async fn get_controls(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let state = play.app_state.lock().unwrap();
    let controls = state.midi_control_map.list_controls().into_iter();
    let controls = controls.map(|learned| LearnedControlResponse {
        control: learned.control,
        events: learned.events.iter().map(|e| e.describe()).collect(),
        key: learned.key,
    });
    HttpResponse::Ok().json(controls.collect::<Vec<_>>())
}

/// Presses a control: a stop, coupler or tremulant changes to the other state.
#[utoipa::path(
    post, path = "/controls/press", tag = "MIDI Learn",
    request_body = Control,
    responses((status = 200), (status = 400), (status = 404))
)]
async fn press_control(body: web::Json<Control>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let control = body.into_inner();
    if !state.is_control_known(&control) {
        return HttpResponse::NotFound().body("Control not found");
    }
    match state.press_control(control, &play.audio_tx) {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "pressed"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Waits for a MIDI event or a key, and lets it press the control from then on. The progress
/// is sent to the WebSocket clients as `ControlLearning`.
#[utoipa::path(
    post, path = "/controls/learn", tag = "MIDI Learn",
    request_body = Control,
    responses((status = 200), (status = 404))
)]
async fn learn_control(body: web::Json<Control>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    let control = body.into_inner();
    if !state.is_control_known(&control) {
        return HttpResponse::NotFound().body("Control not found");
    }
    state.start_control_learning(control);
    HttpResponse::Ok().json(serde_json::json!({"status": "waiting"}))
}

/// A key was pressed for the control that is being learned.
#[utoipa::path(
    post, path = "/controls/learn/key", tag = "MIDI Learn",
    request_body = LearnKeyRequest,
    responses((status = 200), (status = 400))
)]
async fn learn_control_key(
    body: web::Json<LearnKeyRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let result = play.app_state.lock().unwrap().learn_control_key(&body.key);
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "received"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Takes the MIDI event or key although it is used already, and away from there.
#[utoipa::path(
    post, path = "/controls/learn/confirm", tag = "MIDI Learn",
    responses((status = 200), (status = 400))
)]
async fn confirm_control(data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let result = play.app_state.lock().unwrap().confirm_control_learning();
    match result {
        Ok(()) => HttpResponse::Ok().json(serde_json::json!({"status": "learned"})),
        Err(e) => HttpResponse::BadRequest().body(e.to_string()),
    }
}

/// Stops waiting for a MIDI event or key for this control.
#[utoipa::path(
    post, path = "/controls/learn/cancel", tag = "MIDI Learn",
    request_body = Control,
    responses((status = 200))
)]
async fn cancel_control(body: web::Json<Control>, data: web::Data<ApiData>) -> impl Responder {
    let play = require_play!(data);
    let mut state = play.app_state.lock().unwrap();
    state.cancel_learning_of(&body);
    HttpResponse::Ok().json(serde_json::json!({"status": "cancelled"}))
}

/// Forgets the MIDI events of a control, its key, or both.
#[utoipa::path(
    delete, path = "/controls", tag = "MIDI Learn",
    request_body = ClearControlRequest,
    responses((status = 200))
)]
async fn clear_control(
    body: web::Json<ClearControlRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let play = require_play!(data);
    let ClearControlRequest { control, part } = body.into_inner();
    let mut state = play.app_state.lock().unwrap();
    if !matches!(part, Some(LearnedPart::Key)) {
        state.midi_control_map.clear_events(&control);
    }
    if !matches!(part, Some(LearnedPart::Events)) {
        state.midi_control_map.clear_key(&control);
    }
    state.controls_changed();
    HttpResponse::Ok().json(serde_json::json!({"status": "cleared"}))
}

// =========================================================================
// CONFIG-MODE HANDLERS
// =========================================================================
// These handlers are mirrors of the former api_config.rs endpoints. Each
// requires the server to be in `Mode::Config(...)`; otherwise it returns
// 503 Service Unavailable.

// --- Config response/request models ---

#[derive(Serialize)]
struct ConfigStateResponse {
    settings: crate::config::AppSettings,
    midi_file: Option<String>,
    available_audio_devices: Vec<String>,
    selected_audio_device_name: Option<String>,
    available_sample_rates: Vec<u32>,
    available_output_counts: Vec<u16>,
    available_ir_files: Vec<ConfigIrFileEntry>,
    system_midi_ports: Vec<ConfigMidiPortEntry>,
    organ_library: Vec<ConfigOrganLibraryEntry>,
    last_used_organ: Option<String>,
    error_msg: Option<String>,
    /// The temperaments that `settings.temperament` can be, in the order they are offered.
    temperaments: Vec<ConfigTemperamentEntry>,
}

#[derive(Serialize)]
struct ConfigTemperamentEntry {
    name: &'static str,
    title: &'static str,
}

#[derive(Serialize)]
struct ConfigIrFileEntry {
    name: String,
    path: String,
}

#[derive(Serialize)]
struct ConfigMidiPortEntry {
    name: String,
}

#[derive(Serialize)]
struct ConfigOrganLibraryEntry {
    name: String,
    path: String,
}

#[derive(Deserialize)]
struct ConfigAudioDeviceRequest {
    name: Option<String>,
}

#[derive(Deserialize)]
struct ConfigOutputsRequest {
    count: u16,
}

#[derive(Deserialize)]
struct ConfigSampleRateRequest {
    rate: u32,
}

#[derive(Deserialize)]
struct ConfigIrFileRequest {
    path: Option<String>,
}

#[derive(Deserialize)]
struct ConfigOrganRequest {
    path: String,
}

#[derive(Deserialize)]
struct ConfigAudioSettingsRequest {
    gain: Option<f32>,
    polyphony: Option<usize>,
    reverb_mix: Option<f32>,
    audio_buffer_frames: Option<usize>,
    max_ram_gb: Option<f32>,
    precache: Option<bool>,
    compress_precache: Option<bool>,
    convert_to_16bit: Option<bool>,
    original_tuning: Option<bool>,
    /// One of equal, werckmeister3, kirnberger3, vallotti, young, kellner,
    /// meantone6, meantone4 and pythagorean.
    temperament: Option<String>,
}

#[derive(Deserialize)]
struct ConfigMidiDeviceUpdateRequest {
    name: String,
    enabled: Option<bool>,
    mapping_mode: Option<String>,
    simple_target_channel: Option<u8>,
    complex_mapping: Option<Vec<u8>>,
}

#[derive(Deserialize)]
struct ConfigLocaleRequest {
    /// Null to follow the system. It can't be left out.
    #[serde(deserialize_with = "Option::deserialize")]
    locale: Option<String>,
}

#[derive(Deserialize)]
struct BrowseQuery {
    path: Option<String>,
    exts: Option<String>,
}

#[derive(Serialize)]
struct BrowseEntry {
    name: String,
    path: String,
    is_dir: bool,
    size: Option<u64>,
}

#[derive(Serialize)]
struct BrowseResponse {
    current_path: String,
    parent_path: Option<String>,
    entries: Vec<BrowseEntry>,
    /// Set when `entries` contains the synthetic list of Windows drive
    /// roots rather than directory contents. The web UI uses this to
    /// label the breadcrumb with a localized "Drives" rather than the
    /// internal sentinel path.
    is_drives_view: bool,
}

/// Sentinel `path` value the client posts back to request the synthetic
/// drives view. It's also returned as `parent_path` for any drive root so
/// the "Up" button gives Windows users a way to switch drives. (Only
/// referenced in `#[cfg(windows)]` code paths, but kept platform-agnostic
/// so the JS contract is identical everywhere.)
#[allow(dead_code)]
const DRIVES_SENTINEL: &str = "::drives";

/// On Windows, the parent of a drive root (e.g. `C:\`) is `None` and
/// would leave the user stuck on that drive. We return the drives sentinel
/// instead so the Up button takes them back to the drive list. On other
/// platforms there's no such concept; `/`'s parent really is `None`.
fn root_navigation_target() -> Option<String> {
    #[cfg(windows)]
    {
        Some(DRIVES_SENTINEL.to_string())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// `Path::canonicalize` on Windows returns extended-length verbatim paths
/// (e.g. `\\?\C:\Users`). Strip the `\\?\` prefix for nicer display in
/// the breadcrumb and entry list. No-op everywhere else.
fn pretty_path(s: &str) -> String {
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s.to_string()
    }
}

#[cfg(windows)]
fn list_drive_roots() -> Vec<PathBuf> {
    // Walk A..Z and keep the ones the OS reports as directories. This is
    // simpler than calling `GetLogicalDrives` directly and avoids pulling
    // in winapi just for this.
    let mut drives = Vec::new();
    for c in b'A'..=b'Z' {
        let drive = format!("{}:\\", c as char);
        let path = PathBuf::from(&drive);
        if path.is_dir() {
            drives.push(path);
        }
    }
    drives
}

#[cfg(windows)]
fn drives_browse_response() -> HttpResponse {
    let entries: Vec<BrowseEntry> = list_drive_roots()
        .into_iter()
        .map(|d| {
            // Use the full drive path (e.g. `C:\`) as both the visible name
            // and the navigable path so the next browse request lands on
            // that drive's root directory.
            let s = d.to_string_lossy().to_string();
            BrowseEntry {
                name: s.clone(),
                path: s,
                is_dir: true,
                size: None,
            }
        })
        .collect();
    HttpResponse::Ok().json(BrowseResponse {
        current_path: DRIVES_SENTINEL.to_string(),
        parent_path: None,
        entries,
        is_drives_view: true,
    })
}

#[derive(Deserialize)]
struct AddOrganRequest {
    path: String,
    name: Option<String>,
}

#[derive(Deserialize)]
struct RemoveOrganRequest {
    path: String,
}

// --- Config handlers ---

async fn get_config_state(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let s = cfg.lock().unwrap();
    let st = &s.state;

    let library = load_organ_library().unwrap_or_default();
    let organ_library: Vec<ConfigOrganLibraryEntry> = library
        .organs
        .iter()
        .map(|p: &OrganProfile| ConfigOrganLibraryEntry {
            name: p.name.clone(),
            path: p.path.to_string_lossy().to_string(),
        })
        .collect();

    let last_used_organ = st
        .settings
        .organ_file
        .as_ref()
        .map(|p| p.to_string_lossy().to_string());

    let resp = ConfigStateResponse {
        settings: st.settings.clone(),
        midi_file: st.midi_file.as_ref().map(|p| p.to_string_lossy().to_string()),
        available_audio_devices: st.available_audio_devices.clone(),
        selected_audio_device_name: st.selected_audio_device_name.clone(),
        available_sample_rates: st.available_sample_rates.clone(),
        available_output_counts: st.available_output_counts.clone(),
        available_ir_files: st
            .available_ir_files
            .iter()
            .map(|(name, path)| ConfigIrFileEntry {
                name: name.clone(),
                path: path.to_string_lossy().to_string(),
            })
            .collect(),
        system_midi_ports: st
            .system_midi_ports
            .iter()
            .map(|(_, name)| ConfigMidiPortEntry { name: name.clone() })
            .collect(),
        organ_library,
        last_used_organ,
        error_msg: st.error_msg.clone(),
        temperaments: crate::temperament::TEMPERAMENTS
            .iter()
            .map(|(name, title)| ConfigTemperamentEntry { name, title })
            .collect(),
    };
    HttpResponse::Ok().json(resp)
}

async fn config_set_audio_device(
    body: web::Json<ConfigAudioDeviceRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let st = &mut s.state;

    if let Some(name) = body.name.clone() {
        if !st.available_audio_devices.contains(&name) {
            return HttpResponse::BadRequest().body("Unknown audio device");
        }
        st.selected_audio_device_name = Some(name);
    } else {
        st.selected_audio_device_name = None;
    }

    if let Ok(rates) = get_supported_sample_rates(st.selected_audio_device_name.clone()) {
        st.available_sample_rates = rates;
        if !st.available_sample_rates.contains(&st.settings.sample_rate) {
            if let Some(&first) = st.available_sample_rates.first() {
                st.settings.sample_rate = first;
            }
        }
    }
    st.refresh_output_counts();
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_sample_rate(
    body: web::Json<ConfigSampleRateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if !s.state.available_sample_rates.contains(&body.rate) {
        return HttpResponse::BadRequest().body("Unsupported sample rate for selected device");
    }
    s.state.settings.sample_rate = body.rate;
    s.state.refresh_output_counts();
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_outputs(
    body: web::Json<ConfigOutputsRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if !s.state.available_output_counts.contains(&body.count) {
        return HttpResponse::BadRequest().body("The selected device has fewer outputs");
    }
    s.state.settings.output_channels = body.count;
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_ir_file(
    body: web::Json<ConfigIrFileRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let st = &mut s.state;
    match &body.path {
        None => st.settings.ir_file = None,
        Some(p) => {
            let matched = st
                .available_ir_files
                .iter()
                .find(|(_, path)| path.to_string_lossy() == *p)
                .cloned();
            if let Some((_, path)) = matched {
                st.settings.ir_file = Some(path);
            } else {
                let path = PathBuf::from(p);
                if !path.exists() || !path.is_file() {
                    return HttpResponse::BadRequest().body("File not found");
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_lowercase());
                let ok = matches!(ext.as_deref(), Some("wav") | Some("flac") | Some("mp3"));
                if !ok {
                    return HttpResponse::BadRequest().body("Unsupported IR file extension");
                }
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Custom")
                    .to_string();
                if !st.available_ir_files.iter().any(|(_, p2)| p2 == &path) {
                    st.available_ir_files.push((name, path.clone()));
                }
                st.settings.ir_file = Some(path);
            }
        }
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_organ(
    body: web::Json<ConfigOrganRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let library = match load_organ_library() {
        Ok(l) => l,
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    };
    let profile = library
        .organs
        .iter()
        .find(|o| o.path.to_string_lossy() == body.path);
    let profile = match profile {
        Some(p) => p,
        None => return HttpResponse::NotFound().body("Organ not in library"),
    };

    let mut s = cfg.lock().unwrap();
    s.state.settings.organ_file = Some(profile.path.clone());
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_set_audio_settings(
    body: web::Json<ConfigAudioSettingsRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let st = &mut s.state.settings;
    if let Some(v) = body.gain {
        st.gain = v.clamp(0.0, 1.0);
    }
    if let Some(v) = body.polyphony {
        st.polyphony = v.max(1);
    }
    if let Some(v) = body.reverb_mix {
        st.reverb_mix = v.clamp(0.0, 1.0);
    }
    if let Some(v) = body.audio_buffer_frames {
        st.audio_buffer_frames = v.clamp(32, 4096);
    }
    if let Some(v) = body.max_ram_gb {
        st.max_ram_gb = v.max(0.0);
    }
    if let Some(v) = body.precache {
        st.precache = v;
    }
    if let Some(v) = body.compress_precache {
        st.compress_precache = v;
    }
    if let Some(v) = body.convert_to_16bit {
        st.convert_to_16bit = v;
    }
    if let Some(v) = body.original_tuning {
        st.original_tuning = v;
    }
    if let Some(name) = &body.temperament {
        if crate::temperament::offsets(name).is_some() {
            st.temperament = name.clone();
        }
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_update_midi_device(
    body: web::Json<ConfigMidiDeviceUpdateRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    let dev = s
        .state
        .settings
        .midi_devices
        .iter_mut()
        .find(|d| d.name == body.name);
    let dev = match dev {
        Some(d) => d,
        None => {
            s.state.settings.midi_devices.push(MidiDeviceConfig {
                name: body.name.clone(),
                enabled: false,
                ..Default::default()
            });
            s.state.settings.midi_devices.last_mut().unwrap()
        }
    };

    if let Some(v) = body.enabled {
        dev.enabled = v;
    }
    if let Some(mode) = body.mapping_mode.as_deref() {
        match mode {
            "Simple" => dev.mapping_mode = MidiMappingMode::Simple,
            "Complex" => dev.mapping_mode = MidiMappingMode::Complex,
            _ => return HttpResponse::BadRequest().body("mapping_mode must be Simple or Complex"),
        }
    }
    if let Some(ch) = body.simple_target_channel {
        if ch > 15 {
            return HttpResponse::BadRequest().body("simple_target_channel must be 0..=15");
        }
        dev.simple_target_channel = ch;
    }
    if let Some(map) = &body.complex_mapping {
        if map.len() != 16 || map.iter().any(|&c| c > 15) {
            return HttpResponse::BadRequest()
                .body("complex_mapping must be a length-16 array with values 0..=15");
        }
        let mut arr = [0u8; 16];
        arr.copy_from_slice(map);
        dev.complex_mapping = arr;
    }
    s.revision = s.revision.wrapping_add(1);
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_rescan_midi(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if let Err(e) = s.rescan_midi_ports() {
        return HttpResponse::InternalServerError().body(e.to_string());
    }
    drop(s);
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_start(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    if s.state.settings.organ_file.is_none() {
        return HttpResponse::BadRequest().body("No organ selected");
    }
    let rc = build_runtime_config(&s.state);
    s.web_start_request = Some(rc);
    s.revision = s.revision.wrapping_add(1);
    HttpResponse::Ok().json(serde_json::json!({"status": "starting"}))
}

async fn config_quit(data: web::Data<ApiData>) -> impl Responder {
    let cfg = require_config!(data);
    let mut s = cfg.lock().unwrap();
    s.web_quit_request = true;
    s.revision = s.revision.wrapping_add(1);
    HttpResponse::Ok().json(serde_json::json!({"status": "quitting"}))
}

async fn config_set_locale(
    body: web::Json<ConfigLocaleRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    // Locale is a global setting, allowed in either mode
    let locale = body.into_inner().locale;
    let mut languages = crate::i18n_web::SUPPORTED_LANGUAGES.iter();
    if let Some(locale) = &locale
        && !languages.any(|(code, _, _)| code == locale)
    {
        return HttpResponse::BadRequest().body("Unsupported locale");
    }
    crate::i18n_web::use_language(locale.clone());
    log::info!("Locale switched to {}", rust_i18n::locale().to_string());

    // Persist immediately, as the configuration UI only saves it with Start
    let saved = locale.clone();
    if let Err(e) = config::update_settings(|settings| settings.locale = saved) {
        log::warn!("Failed to persist locale: {}", e);
    }

    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok", "locale": locale}))
}

async fn config_browse(query: web::Query<BrowseQuery>) -> impl Responder {
    let raw = query
        .path
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    // Windows-only: serve the synthetic drives view when the client sends
    // the sentinel path. (`::drives` isn't a valid filesystem path so it
    // can never collide with a real directory.)
    #[cfg(windows)]
    if raw == Some(DRIVES_SENTINEL) {
        return drives_browse_response();
    }

    let path: PathBuf = match raw {
        Some(p) => PathBuf::from(p),
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")),
    };

    let path = match path.canonicalize() {
        Ok(p) => p,
        Err(e) => {
            return HttpResponse::BadRequest().body(format!("Invalid path: {}", e));
        }
    };

    if !path.is_dir() {
        return HttpResponse::BadRequest().body("Path is not a directory");
    }

    let exts: Option<Vec<String>> = query.exts.as_deref().map(|s| {
        s.split(',')
            .map(|e| e.trim().trim_start_matches('.').to_lowercase())
            .filter(|e| !e.is_empty())
            .collect()
    });

    let mut entries: Vec<BrowseEntry> = Vec::new();
    let read = match std::fs::read_dir(&path) {
        Ok(rd) => rd,
        Err(e) => {
            return HttpResponse::InternalServerError()
                .body(format!("Failed to read directory: {}", e));
        }
    };

    for entry in read.flatten() {
        let entry_path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = metadata.is_dir();
        if !is_dir {
            if let Some(ref filter_exts) = exts {
                let ext = entry_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_lowercase());
                let matches = ext.as_ref().is_some_and(|e| filter_exts.contains(e));
                if !matches {
                    continue;
                }
            }
        }
        entries.push(BrowseEntry {
            name,
            path: pretty_path(&entry_path.to_string_lossy()),
            is_dir,
            size: if is_dir { None } else { Some(metadata.len()) },
        });
    }

    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    // If the path has no parent (a drive root on Windows, `/` on Unix),
    // fall back to the platform-specific root navigation target — on
    // Windows that's the drives view, on Unix it's just None.
    let parent_path = path
        .parent()
        .map(|p| pretty_path(&p.to_string_lossy()))
        .filter(|s| !s.is_empty())
        .or_else(root_navigation_target);

    HttpResponse::Ok().json(BrowseResponse {
        current_path: pretty_path(&path.to_string_lossy()),
        parent_path,
        entries,
        is_drives_view: false,
    })
}

async fn config_add_organ(
    body: web::Json<AddOrganRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let path = PathBuf::from(&body.path);
    if !path.exists() || !path.is_file() {
        return HttpResponse::BadRequest().body("File not found");
    }
    let name = body.name.clone().filter(|s| !s.trim().is_empty());
    let added = update_organ_library(|library| {
        if library.find(&path).is_some() {
            return false;
        }
        let id = library.register(&path);
        if let (Some(name), Some(organ)) = (name, library.organs.iter_mut().find(|o| o.id == id)) {
            organ.name = name;
        }
        true
    });
    match added {
        Ok(true) => {}
        Ok(false) => return HttpResponse::Conflict().body("Organ already in library"),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    }
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

async fn config_remove_organ(
    body: web::Json<RemoveOrganRequest>,
    data: web::Data<ApiData>,
) -> impl Responder {
    let path = PathBuf::from(&body.path);
    let removed = update_organ_library(|library| {
        let id = library.organs.iter().find(|o| o.path == path)?.id.clone();
        library.remove(&id);
        Some(())
    });
    match removed {
        Ok(Some(())) => {}
        Ok(None) => return HttpResponse::NotFound().body("Organ not found in library"),
        Err(e) => return HttpResponse::InternalServerError().body(e.to_string()),
    }
    // If we're in config mode and the removed organ was the selection,
    // clear it so the user has to make a fresh choice.
    if let Some(cfg) = get_config(&data) {
        let mut s = cfg.lock().unwrap();
        if s.state.settings.organ_file.as_ref() == Some(&path) {
            s.state.settings.organ_file = None;
        }
        s.revision = s.revision.wrapping_add(1);
    }
    broadcast(&data, WsMessage::Refetch);
    HttpResponse::Ok().json(serde_json::json!({"status": "ok"}))
}

// --- WebSocket ---

/// What a client can send over the WebSocket.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum WsCommand {
    /// All keys that this client holds now as (index of the manual, MIDI note). Has to be
    /// repeated while there are any, see `KEYS_TIMEOUT`.
    SetKeys { keys: BTreeSet<(usize, u8)> },
}

/// Keys are released if a client that holds them is silent for longer, e.g. because a tablet
/// has lost its network.
const KEYS_TIMEOUT: Duration = Duration::from_secs(3);

/// Tells the clients apart that hold keys.
static CLIENT_COUNT: AtomicU64 = AtomicU64::new(0);

/// Browsers let every website open a WebSocket to the organ, but they say which one it was.
/// Other programs don't send an origin. Pages of this computer can come from `trunk serve`.
fn is_own_page(req: &HttpRequest) -> bool {
    let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok());
    let Some(origin) = header("Origin") else {
        return true;
    };
    let Some((_, host)) = origin.split_once("://") else {
        return false;
    };
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    [header("Host"), header("X-Forwarded-Host")].contains(&Some(host))
        || ["localhost", "127.0.0.1", "[::1]"].contains(&name)
}

/// Releases the keys that are not in `keys` any more and presses the new ones.
fn set_client_keys(
    data: &web::Data<ApiData>,
    client: u64,
    held: &mut BTreeSet<(usize, u8)>,
    keys: BTreeSet<(usize, u8)>,
) {
    if *held == keys {
        return;
    }
    if let Some(play) = get_play(data) {
        let mut state = play.app_state.lock().unwrap();
        state.change_client_keys(client, held, &keys, &play.audio_tx);
    }
    *held = keys;
}

/// WebSocket endpoint that streams state-change hints to the connected
/// client. Each broadcast message is forwarded as a single JSON text frame.
/// Clients can send a `WsCommand` as a JSON text frame.
async fn ws_handler(
    req: HttpRequest,
    stream: web::Payload,
    data: web::Data<ApiData>,
) -> Result<HttpResponse, actix_web::Error> {
    let (response, mut session, mut msg_stream) = actix_ws::handle(&req, stream)?;
    let can_play = is_own_page(&req);
    let mut rx = data.ws_tx.subscribe();
    let mut held_keys_rx = data.held_keys_tx.subscribe();
    // Keys can already be held
    held_keys_rx.mark_changed();
    // If a load is in flight, capture a snapshot to send right after Refetch
    // so the freshly-connected client sees the loading modal immediately.
    let initial_loading = {
        let ls = data.loading_state.lock().unwrap();
        if ls.active {
            Some(WsMessage::LoadingProgress {
                percent: ls.percent,
                message: ls.message.clone(),
            })
        } else {
            None
        }
    };

    actix_web::rt::spawn(async move {
        // Immediately tell this client to reload everything. This is the
        // authoritative signal: "the data behind the REST endpoints is
        // whatever the server has now." Sent on every new connection so
        // reconnect-after-mode-change refreshes the UI cleanly.
        if let Ok(json) = serde_json::to_string(&WsMessage::Refetch) {
            if session.text(json).await.is_err() {
                return;
            }
        }
        if let Some(msg) = initial_loading {
            if let Ok(json) = serde_json::to_string(&msg) {
                if session.text(json).await.is_err() {
                    return;
                }
            }
        }

        let client = CLIENT_COUNT.fetch_add(1, Ordering::Relaxed);
        let mut client_keys = BTreeSet::new();
        let mut last_command = Instant::now();
        loop {
            tokio::select! {
                () = sleep_until(last_command + KEYS_TIMEOUT), if !client_keys.is_empty() => {
                    set_client_keys(&data, client, &mut client_keys, BTreeSet::new());
                }
                ws_msg = msg_stream.next() => match ws_msg {
                    Some(Ok(actix_ws::Message::Ping(b))) => {
                        if session.pong(&b).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(actix_ws::Message::Close(reason))) => {
                        let _ = session.close(reason).await;
                        break;
                    }
                    Some(Ok(actix_ws::Message::Text(text))) if can_play => {
                        last_command = Instant::now();
                        match serde_json::from_str(&text) {
                            Ok(WsCommand::SetKeys { keys }) => {
                                let keys = keys.into_iter().filter(|(_, note)| *note < 128);
                                set_client_keys(&data, client, &mut client_keys, keys.collect());
                            }
                            Err(e) => log::warn!("Unknown WebSocket command: {}", e),
                        }
                    }
                    Some(Err(_)) | None => break,
                    _ => {}
                },
                Ok(()) = held_keys_rx.changed() => {
                    let held = held_keys_rx.borrow_and_update().clone();
                    if let Ok(json) = serde_json::to_string(&WsMessage::KeysChanged { held }) {
                        if session.text(json).await.is_err() {
                            break;
                        }
                    }
                }
                bcast = rx.recv() => match bcast {
                    Ok(msg) => {
                        // Server lives across mode changes now, so we no
                        // longer treat ServerRestarting specially — the
                        // client just hides the loading modal on
                        // LoadingComplete or on a Refetch.
                        if let Ok(json) = serde_json::to_string(&msg) {
                            if session.text(json).await.is_err() {
                                break;
                            }
                        }
                    }
                    // If we lagged, just keep going — the client refetches state.
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
            }
        }
        set_client_keys(&data, client, &mut client_keys, BTreeSet::new());
    });

    Ok(response)
}

// --- Listen-address discovery ---

/// Returns the list of IP addresses the web UI can be reached at, with
/// loopback (127.0.0.1) first followed by the addresses of every up
/// network interface. Sorted so IPv4 comes before IPv6 within each group.
fn list_listen_addresses() -> Vec<std::net::IpAddr> {
    use std::net::{IpAddr, Ipv4Addr};
    let mut out: Vec<IpAddr> = vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))];
    if let Ok(addrs) = local_ip_address::list_afinet_netifas() {
        let mut iface: Vec<IpAddr> = addrs
            .into_iter()
            .map(|(_name, ip)| ip)
            .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
            .filter(|ip| match ip {
                // Drop link-local IPv6 (fe80::) — they need a scope id
                // and aren't useful for connecting to the web UI.
                IpAddr::V6(v6) => {
                    let s = v6.segments();
                    !(s[0] & 0xffc0 == 0xfe80)
                }
                IpAddr::V4(_) => true,
            })
            .collect();
        iface.sort_by_key(|ip| match ip {
            IpAddr::V4(_) => 0,
            IpAddr::V6(_) => 1,
        });
        iface.dedup();
        out.extend(iface);
    }
    out
}

/// Format an IP address for inclusion in a URL (wraps IPv6 in brackets).
fn format_host(ip: &std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => v4.to_string(),
        std::net::IpAddr::V6(v6) => format!("[{}]", v6),
    }
}

// --- Embedded Web UI ---

/// The files of the web UI by their names under `/ui/`, with their types.
/// They are built from `web/` with Trunk, see `web/README.md`.
const WEB_UI_FILES: &[(&str, &str, &[u8])] = &[
    ("", "text/html; charset=utf-8", include_bytes!("../assets/web/index.html")),
    ("style.css", "text/css; charset=utf-8", include_bytes!("../assets/web/style.css")),
    (
        "rusty-pipes-web.js",
        "text/javascript; charset=utf-8",
        include_bytes!("../assets/web/rusty-pipes-web.js"),
    ),
    (
        "rusty-pipes-web_bg.wasm",
        "application/wasm",
        include_bytes!("../assets/web/rusty-pipes-web_bg.wasm"),
    ),
];

async fn web_ui(req: HttpRequest) -> HttpResponse {
    let name = req.match_info().get("file").unwrap_or("");
    let Some((_, content_type, bytes)) = WEB_UI_FILES.iter().find(|(file, ..)| *file == name) else {
        return HttpResponse::NotFound().body("No such file");
    };
    // Browsers keep the files, but ask each time whether they are still the
    // same: after an update of the program they are not.
    let tag = format!("\"{:08x}\"", crc32fast::hash(bytes));
    let known = req.headers().get("If-None-Match").and_then(|tag| tag.to_str().ok());
    if known == Some(tag.as_str()) {
        return HttpResponse::NotModified().finish();
    }
    HttpResponse::Ok()
        .content_type(*content_type)
        .insert_header(("ETag", tag))
        .insert_header(("Cache-Control", "no-cache"))
        .body(*bytes)
}

// --- Server Launcher ---

/// Start the unified API server. The server lives for the entire program
/// lifetime; mode transitions are made by the caller writing into the
/// `mode` mutex (and broadcasting `Refetch` so connected web clients
/// re-discover the new mode).
pub fn start_api_server(
    mode: Arc<Mutex<Mode>>,
    loading_state: Arc<Mutex<LoadingState>>,
    ws_tx: broadcast::Sender<WsMessage>,
    held_keys_tx: HeldKeysSender,
    port: u16,
) -> ApiServerHandle {
    // Background ticker: ends learning that nobody answered. With the unified
    // long-lived server, the ticker also lives for the program lifetime —
    // when the server isn't in play mode it simply finds no app_state and
    // sleeps.
    let ticker_stop = Arc::new(AtomicBool::new(false));
    {
        let ticker_mode = Arc::clone(&mode);
        let ticker_stop = ticker_stop.clone();
        std::thread::spawn(move || {
            while !ticker_stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(100));
                if ticker_stop.load(Ordering::Acquire) {
                    break;
                }
                // Pull a clone of the current play app_state if any, then
                // drop the mode guard before locking app_state so we don't
                // hold both locks at once.
                let app_state = {
                    let mode = ticker_mode.lock().unwrap();
                    match &*mode {
                        Mode::Play(ctx) => Some(Arc::clone(&ctx.app_state)),
                        _ => None,
                    }
                };
                let Some(app_state) = app_state else { continue };
                app_state.lock().unwrap().expire_control_learning();
            }
            log::info!("[ApiTicker] Stop signal received. Exiting.");
        });
    }

    // Create a channel to send the ServerHandle from the background thread back to here
    let (tx, rx) = mpsc::channel();

    std::thread::spawn(move || {
        let sys = actix_web::rt::System::new();

        let server_data = web::Data::new(ApiData {
            mode,
            loading_state,
            ws_tx,
            held_keys_tx,
        });

        let openapi = ApiDoc::openapi();

        let server = HttpServer::new(move || {
            App::new()
                .app_data(server_data.clone())
                .service(
                    SwaggerUi::new("/swagger-ui/{_:.*}")
                        .url("/api-docs/openapi.json", openapi.clone()),
                )
                .route("/", web::get().to(index))
                // Embedded Web UI
                .route("/ui", web::get().to(web_ui))
                // Compressed, the WebAssembly file is a third of its size.
                .service(
                    web::resource(["/ui/", "/ui/{file}"])
                        .wrap(actix_web::middleware::Compress::default())
                        .route(web::get().to(web_ui)),
                )
                // Mode discovery
                .route("/mode", web::get().to(get_mode))
                .route("/i18n", web::get().to(i18n))
                // Live updates
                .route("/ws", web::get().to(ws_handler))
                // General
                .route("/organ", web::get().to(get_organ_info))
                .route("/organs", web::get().to(get_organ_library))
                .route("/organs/load", web::post().to(load_organ))
                .route("/panic", web::post().to(panic))
                // Stops
                // Presets
                .route("/combinations", web::get().to(get_combinations))
                .route(
                    "/combinations/press",
                    web::post().to(press_combination_button),
                )
                .route("/combinations/generals", web::put().to(set_general_count))
                .route(
                    "/combinations/divisionals/{manual}",
                    web::put().to(set_divisional_count),
                )
                .route("/combinations/{number}", web::put().to(rename_combination))
                .route(
                    "/combinations/{number}",
                    web::delete().to(delete_combination),
                )
                // Concerts
                .route("/concerts", web::get().to(get_concerts))
                .route("/concerts", web::post().to(add_concert))
                .route("/concerts/{concert_id}", web::put().to(change_concert))
                .route("/concerts/{concert_id}", web::delete().to(remove_concert))
                .route(
                    "/concerts/{concert_id}/start",
                    web::post().to(start_concert),
                )
                .route("/concert-place", web::put().to(go_to_section))
                .route("/concert-place", web::delete().to(end_concert))
                .route("/pieces", web::post().to(add_piece))
                .route("/pieces/{piece_id}", web::put().to(change_piece))
                .route("/pieces/{piece_id}", web::delete().to(remove_piece))
                // Audio
                .route("/audio/settings", web::get().to(get_audio_settings))
                .route("/audio/gain", web::post().to(set_gain))
                .route("/audio/polyphony", web::post().to(set_polyphony))
                .route("/audio/reverbs", web::get().to(get_reverbs))
                .route("/audio/reverbs/select", web::post().to(set_reverb))
                .route("/audio/reverbs/mix", web::post().to(set_reverb_mix))
                // Recording
                .route("/record/midi", web::post().to(start_stop_midi_recording))
                .route("/record/audio", web::post().to(start_stop_audio_recording))
                .route("/record/format", web::post().to(choose_recording_format))
                .route("/recordings", web::get().to(get_recordings))
                .route("/recordings/{name}", web::get().to(download_recording))
                .route("/recordings/{name}", web::post().to(rename_recording))
                .route("/recordings/{name}", web::delete().to(delete_recording))
                // MIDI file
                .route("/midi-file", web::get().to(get_midi_file))
                .route("/midi-file", web::post().to(open_midi_file))
                .route("/midi-file/close", web::post().to(close_midi_file))
                .route("/midi-file/play", web::post().to(play_midi_file))
                .route("/midi-file/stop", web::post().to(stop_midi_file))
                .route("/midi-file/seek", web::post().to(seek_midi_file))
                .route("/midi-file/skip", web::post().to(skip_midi_file))
                .route("/midi-file/channels/{channel}", web::post().to(set_midi_file_channel))
                // Tremulants
                .route("/console", web::get().to(get_console))
                .route("/console/manuals", web::post().to(add_manual))
                .route("/console/manuals/order", web::put().to(set_manual_order))
                .route("/console/manuals/{id}", web::patch().to(change_manual))
                .route("/console/manuals/{id}", web::delete().to(remove_manual))
                .route("/console/pedals/order", web::put().to(set_pedal_order))
                .route("/console/pedals", web::post().to(add_pedal))
                .route("/console/pedals/{id}", web::patch().to(change_pedal))
                .route("/console/pedals/{id}", web::delete().to(remove_pedal))
                .route(
                    "/console/pedals/{id}/steps/{step}",
                    web::put().to(change_step),
                )
                .route(
                    "/console/pedals/{id}/steps/{step}/take",
                    web::post().to(take_step),
                )
                .route("/console/pedals/{id}/fill", web::post().to(fill_steps))
                .route("/console/pedals/{id}/reset", web::post().to(reset_steps))
                .route("/console/action", web::post().to(console_action))
                .route("/console/key", web::post().to(console_key))
                .route("/audio/outputs/{pair}/test", web::post().to(test_outputs))
                .route("/console/panels", web::get().to(get_console_panels))
                .route(
                    "/console/panels/image/{number}",
                    web::get().to(get_console_panel_image),
                )
                .route("/console/reload", web::post().to(reload_console))
                .route("/tremulants", web::get().to(get_tremulants))
                .route("/tremulants/{trem_id}", web::post().to(set_tremulant))
                // MIDI Learn (web flow)
                .route("/controls", web::get().to(get_controls))
                .route("/controls", web::delete().to(clear_control))
                .route("/controls/press", web::post().to(press_control))
                .route("/controls/learn", web::post().to(learn_control))
                .route("/controls/learn/key", web::post().to(learn_control_key))
                .route("/controls/learn/confirm", web::post().to(confirm_control))
                .route("/controls/learn/cancel", web::post().to(cancel_control))
                // Config-mode routes (return 503 outside config mode)
                .route("/config", web::get().to(get_config_state))
                .route("/config/audio-device", web::post().to(config_set_audio_device))
                .route("/config/sample-rate", web::post().to(config_set_sample_rate))
                .route("/config/outputs", web::post().to(config_set_outputs))
                .route("/config/ir-file", web::post().to(config_set_ir_file))
                .route("/config/organ", web::post().to(config_set_organ))
                .route(
                    "/config/audio-settings",
                    web::post().to(config_set_audio_settings),
                )
                .route(
                    "/config/midi-device",
                    web::post().to(config_update_midi_device),
                )
                .route("/config/midi/rescan", web::post().to(config_rescan_midi))
                .route("/config/start", web::post().to(config_start))
                .route("/config/quit", web::post().to(config_quit))
                .route("/config/locale", web::post().to(config_set_locale))
                .route("/config/browse", web::get().to(config_browse))
                .route(
                    "/config/library/add-organ",
                    web::post().to(config_add_organ),
                )
                .route(
                    "/config/library/remove-organ",
                    web::post().to(config_remove_organ),
                )
        })
        .bind(("0.0.0.0", port));

        match server {
            Ok(bound_server) => {
                let addrs = list_listen_addresses();
                println!("REST API server listening on port {}.", port);
                println!("Web UI available at:");
                for addr in &addrs {
                    println!("  http://{}:{}/ui/", format_host(addr), port);
                }
                println!("Swagger UI available at:");
                for addr in &addrs {
                    println!("  http://{}:{}/swagger-ui/", format_host(addr), port);
                }
                let server = bound_server.run();
                let handle = server.handle();
                let _ = tx.send(handle);
                if let Err(e) = sys.block_on(server) {
                    eprintln!("API Server Error: {}", e);
                }
            }
            Err(e) => eprintln!("Failed to bind API server to port {}: {}", port, e),
        }
    });
    // Wait for the server to start up and give us the handle
    let handle = rx
        .recv()
        .expect("Failed to start API server or receive handle");

    ApiServerHandle {
        handle,
        ticker_stop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::test::TestRequest;

    #[test]
    fn only_our_own_page_can_play() {
        let can_play = |origin: Option<&str>| {
            let request = TestRequest::default().insert_header(("Host", "organ:8080"));
            let request = origin
                .into_iter()
                .fold(request, |r, o| r.insert_header(("Origin", o)));
            is_own_page(&request.to_http_request())
        };
        assert!(can_play(None) && can_play(Some("http://organ:8080")));
        assert!(can_play(Some("http://localhost:3000")) && can_play(Some("http://[::1]:3000")));
        assert!(!can_play(Some("https://example.com")) && !can_play(Some("null")));
        assert!(!can_play(Some("http://localhost.example.com")));
    }

    #[test]
    fn a_reverb_from_an_older_list_is_found_by_its_name() {
        let files = ["Abbey", "Hall"].map(|name| (name.to_string(), PathBuf::from(name)));
        let find = |index, name| find_reverb(&files, index, name).map(|file| file.0.as_str());
        assert_eq!(find(0, None), Some("Abbey"));
        assert_eq!(find(1, Some("Hall")), Some("Hall"));
        assert_eq!(find(0, Some("Hall")), Some("Hall"));
        assert_eq!(find(7, Some("Hall")), Some("Hall"));
        assert_eq!(find(0, Some("Removed")), None);
        assert_eq!(find(7, None), None);
    }
}
