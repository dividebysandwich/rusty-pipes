use anyhow::{Context, Result, anyhow};
use bytemuck::{cast_slice, cast_slice_mut};
use rayon::prelude::*;
use rust_i18n::t;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::SystemTime;

use crate::wav::read_sample_info;
use crate::wav_converter;
use crate::wav_converter::SampleMetadata;

use crate::console_graphics::ConsoleGraphics;
use crate::organ_cache;
use crate::organ_flac::{self, FlacSample};
use crate::organ_grandorgue;
use crate::organ_hauptwerk;
use crate::organ_library;
use crate::organ_manuals;
use crate::organ_switches::{Switch, SwitchLogic, find_knobs, find_shared_switches, needs_switch};
use crate::switch_network::SwitchNetwork;
use crate::crescendo::AddedPedal;
use crate::organ_crescendo::add_crescendos;
use crate::stop_sound::{SoundProbe, pick_probes};

/// Top-level structure for the entire organ definition.
#[derive(Debug, Default)]
pub struct Organ {
    pub name: String,
    pub stops: Vec<Stop>,
    pub ranks: HashMap<String, Rank>, // Keyed by rank ID (e.g., "013")
    pub windchest_groups: HashMap<String, WindchestGroup>, // Keyed by group ID (e.g. "001")
    pub tremulants: HashMap<String, Tremulant>, // Keyed by tremulant ID (e.g. "001")
    pub base_path: PathBuf,           // The directory containing the .organ file
    pub cache_path: PathBuf,          // The directory for cached converted samples
    pub sample_cache: Option<HashMap<PathBuf, Arc<Vec<f32>>>>, // Cache for loaded samples
    pub metadata_cache: Option<HashMap<PathBuf, Arc<SampleMetadata>>>, // Cache for loop points etc.

    // --- Console model (may be empty) ---
    pub manuals: Vec<Manual>,
    pub divisions: Vec<Division>,
    pub couplers: Vec<Coupler>,
    pub switches: Vec<Switch>,
    /// How the switches act on each other, if they do so at the moment they
    /// change and not as functions of each other (Hauptwerk).
    pub switch_network: Option<SwitchNetwork>,
    /// The switches of that network that are on while keys are held, by the
    /// index of the division and the note. Other things can follow them.
    pub key_switches: HashMap<(usize, u8), usize>,
    /// Switches that the player operates apart from the knobs, e.g. the blower.
    pub shared_switches: Vec<usize>,
    /// The one of them that turns the wind on.
    pub blower: Option<usize>,
    /// What the definition keeps out of generals and divisionals.
    pub unstored_in_generals: HashSet<ConsoleElement>,
    pub unstored_in_divisionals: HashSet<ConsoleElement>,
    pub enclosures: Vec<Enclosure>,
    /// The steps of the crescendo pedals among them, as they come with the organ.
    pub crescendos: Vec<AddedPedal>,
    /// Levels of ranks that sliders of the console set (`Organ::switch_network`).
    pub voicing: Voicing,
    /// The buttons that step through registrations, if the organ has a
    /// stepper. They step through the numbered combinations.
    pub stepper: Option<Stepper>,
    /// The blower, bellows and chests, if the organ describes them.
    pub wind: Option<Arc<crate::wind::WindModel>>,
    pub perspectives: Vec<Perspective>,
    pub combinations: Vec<Combination>,
    /// The console as the definition draws it, if it describes one.
    pub console_graphics: Option<ConsoleGraphics>,
}

/// Represents a single stop (a button on the TUI).
#[derive(Debug, Clone, Default)]
pub struct Stop {
    pub name: String,
    pub id_str: String,        // e.g., "013"
    pub rank_ids: Vec<String>, // IDs of ranks it triggers
    /// Division/register prefix for grouping (e.g. "HW", "SW", "P").
    /// Empty when the organ format doesn't carry division metadata.
    pub division_id: String,
    /// Whether it only makes the sound of the keys.
    pub is_key_noise: bool,
    /// How this stop's keys map onto rank pipes. When empty, every rank in
    /// `rank_ids` is played at the key's own MIDI note over the whole compass.
    pub links: Vec<StopRankLink>,
    /// Whether the definition wants this stop drawn when the organ loads.
    pub default_engaged: bool,
    /// The switches it follows, or `None` if the player operates it directly.
    pub follows: Option<SwitchLogic>,
    /// The switch (index into `Organ::switches`) that the player uses for it.
    pub knob: Option<usize>,
    /// The stop of the organ that it plays, if it is a second knob on a manual that the player
    /// has added.
    pub copy_of: Option<usize>,
}

/// One rank sounded by a stop, over part or all of the keyboard.
#[derive(Debug, Clone, PartialEq)]
pub struct StopRankLink {
    pub rank_id: String,
    /// Added to the key's MIDI note to find the rank's pipe.
    pub note_offset: i16,
    /// First key (MIDI note) this link responds to.
    pub first_note: u8,
    /// Number of keys from `first_note`; 0 means "no upper limit".
    pub key_count: u8,
    /// Rank played instead while the given tremulant is engaged
    /// (sample sets that ship separately recorded tremulant ranks).
    pub alt: Option<AltRank>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AltRank {
    pub rank_id: String,
    pub tremulant_id: String,
}

impl StopRankLink {
    /// A link that plays `rank_id` at pitch over the whole compass.
    pub fn simple(rank_id: &str) -> Self {
        Self {
            rank_id: rank_id.to_string(),
            note_offset: 0,
            first_note: 0,
            key_count: 0,
            alt: None,
        }
    }

    /// The pipe (MIDI note within the rank) sounded by `key`, if in range.
    pub fn pipe_for_key(&self, key: u8) -> Option<u8> {
        if key < self.first_note {
            return None;
        }
        if self.key_count > 0 && (key - self.first_note) >= self.key_count {
            return None;
        }
        let pipe = key as i16 + self.note_offset;
        (0..=127).contains(&pipe).then_some(pipe as u8)
    }
}

/// Drops the word that all stops of a manual start with: it only says which manual it is, as
/// in "II Gedackt 8'". A few stops can have a word in common by chance.
pub fn drop_shared_word(names: &[&str]) -> Option<Vec<String>> {
    let is_separator = |c: char| c.is_whitespace() || matches!(c, '.' | ':');
    let split = |name: &str| {
        let (word, rest) = name.trim_start().split_once(is_separator)?;
        let rest = rest.trim_start_matches(is_separator);
        // "Flute 8'" and "Flute 4'" only differ in their length
        let has_name = rest.starts_with(char::is_alphabetic);
        has_name.then(|| (word.to_string(), rest.to_string()))
    };
    let parts: Vec<(String, String)> = names
        .iter()
        .map(|name| split(name))
        .collect::<Option<_>>()?;
    let is_shared = parts.len() > 2 && parts.iter().all(|(word, _)| *word == parts[0].0);
    is_shared.then(|| parts.into_iter().map(|(_, rest)| rest).collect())
}

impl Stop {
    /// The name without the division in front of it, as in "HW Principal 8'".
    pub fn name_in_division(&self) -> &str {
        let name = self.name.trim_start();
        let is_separator = |c: char| c.is_whitespace() || matches!(c, '.' | ':');
        name.strip_prefix(self.division_id.as_str())
            .filter(|rest| !self.division_id.is_empty() && rest.starts_with(is_separator))
            .map(|rest| rest.trim_start_matches(is_separator))
            .filter(|rest| !rest.is_empty())
            .unwrap_or(&self.name)
    }

    /// The rank links of this stop; falls back to `rank_ids` played at pitch.
    pub fn effective_links(&self) -> Vec<StopRankLink> {
        if self.links.is_empty() {
            self.rank_ids
                .iter()
                .map(|id| StopRankLink::simple(id))
                .collect()
        } else {
            self.links.clone()
        }
    }
}

/// A keyboard (manual or pedalboard) of the console.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Manual {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub is_pedal: bool,
    /// By the player, see `Organ::with_additions`.
    pub is_added: bool,
    pub first_midi_note: u8,
    pub key_count: u8,
    /// Divisions played directly (without couplers) by this keyboard.
    pub division_indices: Vec<usize>,
    /// MIDI channel (0-15) suggested by the definition, if any.
    pub midi_channel_hint: Option<u8>,
}

/// A group of stops that is played as a unit (usually one per manual).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Division {
    pub id: String,
    pub name: String,
    /// Indices into `Organ::stops`.
    pub stop_indices: Vec<usize>,
    /// Tremulant ids belonging to this division (for display grouping).
    pub tremulant_ids: Vec<String>,
}

/// Which of the held keys a coupler passes on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CouplerKind {
    #[default]
    Normal,
    /// Only the lowest key
    Bass,
    /// Only the highest key
    Melody,
}

/// Which couplers act on notes that come from another coupler, by the
/// direction they transpose to and whether they lead to another manual.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChainFilter {
    pub unison: bool,
    pub upward_intermanual: bool,
    pub downward_intermanual: bool,
    pub upward_intramanual: bool,
    pub downward_intramanual: bool,
}

/// Plays the keys of one manual on another division, optionally transposed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Coupler {
    pub id: String,
    pub name: String,
    pub source_manual: usize,
    pub dest_division: usize,
    pub key_shift: i16,
    /// Range of source keys the coupler acts on (`key_count` 0 = all).
    pub first_note: u8,
    pub key_count: u8,
    pub kind: CouplerKind,
    /// When set, coupled notes also pass through the couplers of this manual.
    pub chain_manual: Option<usize>,
    /// Which couplers of `chain_manual` these are (GrandOrgue). Without it all
    /// of them are, but no manual is passed twice.
    pub chain_filter: Option<ChainFilter>,
    /// "Unison off": silences the source manual's own divisions while engaged.
    pub unison_off: bool,
    pub default_engaged: bool,
    /// The switches it follows, or `None` if the player operates it directly.
    pub follows: Option<SwitchLogic>,
    /// The switch (index into `Organ::switches`) that the player uses for it.
    pub knob: Option<usize>,
}

impl Coupler {
    /// Whether the coupler acts on this key of its source manual.
    pub fn covers(&self, note: i16) -> bool {
        let first = self.first_note as i16;
        note >= first && (self.key_count == 0 || note < first + self.key_count as i16)
    }
}

/// A swell box. Ranks inside it are attenuated as it closes. Other pedals and
/// sliders of a console are kept as boxes without ranks, e.g. the crescendo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Enclosure {
    pub id: String,
    pub name: String,
    /// Linear gain when fully closed (1.0 = no effect).
    pub min_level: f32,
    /// The control of `Organ::switch_network` that moves with it.
    pub control: Option<usize>,
    /// IDs of the ranks that get their wind through a valve that it opens.
    pub blown_ranks: BTreeSet<String>,
    /// Whether it is only found on a page of the graphical console, not in the
    /// lists, like the sliders of a page with settings.
    pub is_unlisted: bool,
    /// Set if it is no pedal but a setting of the organ, like the volume of some recordings.
    pub setting: Option<Setting>,
    /// Whether only the console moves it, like an indicator.
    pub is_fixed: bool,
    /// By the player: a crescendo pedal, see `Organ::with_additions`.
    pub is_added: bool,
}

/// A control that the definition of the organ wants to be as it was left, unlike a pedal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Setting {
    /// Name of the page of the console that it is on.
    pub page: String,
    /// Where it is when the organ is new, from 0 to 1.
    pub default_position: f32,
}

/// How sliders of the console set the levels of ranks, e.g. the volume of the
/// noises on a page with settings. Each level is kept as a box of its own that
/// the ranks stand in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voicing {
    pub levels: Vec<VoicedLevel>,
    /// Indices of the enclosures that are the sliders.
    pub sliders: Vec<usize>,
    /// The controls of the network that retune pipes, each with its value
    /// while no slider has been touched. See `PipeVoicing::pitch`.
    /// The knobs of the tremulants. A rank that was recorded with one has its
    /// level while that knob is drawn.
    pub tremulant_knobs: Vec<usize>,
    pub pitches: Vec<(usize, f32)>,
    /// The same for those that make the overtones of pipes stronger or weaker.
    pub tones: Vec<(usize, f32)>,
    /// Whether pipes take their time to speak, see `PipeVoicing::speech_delay_ms`.
    pub has_delays: bool,
    /// The switch that turns these delays on and off, if the console has one.
    pub delay_switch: Option<usize>,
}

/// What sliders and switches of the console do to a single pipe.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PipeVoicing {
    /// Index into `Voicing::pitches`, and the part of its frequency that the
    /// pipe gets higher by with each step of that control.
    pub pitch: Option<(usize, f32)>,
    /// Index into `Voicing::tones`, and the frequency above which a step of
    /// that control adds a decibel.
    pub tone: Option<(usize, f32)>,
    /// How long after its key the pipe starts to speak, in milliseconds.
    pub speech_delay_ms: f32,
    /// How long after its key it stops.
    pub release_delay_ms: f32,
    /// The part of its frequency that the pipe is out of tune by, as no organ
    /// is tuned perfectly.
    pub detune: f32,
    /// The note of its key, if the pipe is tuned to a temperament. A pipe
    /// that sounds an overtone of its key is tuned pure to that key.
    pub tempered_note: Option<u8>,
    /// What the pipe takes from the wind of `Organ::wind`, and what it sounds
    /// like when that gets weak.
    pub wind: Option<crate::wind::PipeWind>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VoicedLevel {
    /// The control of the network that gives the level.
    pub control: usize,
    /// Its value while all sliders are fully up.
    pub full: f32,
    /// Index of the enclosure that is the level.
    pub enclosure: usize,
}

/// A recording position (e.g. close, front, rear) that a sample set offers
/// as separate ranks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Perspective {
    pub name: String,
    /// False when the user has not enabled this perspective: its samples
    /// are not loaded and it cannot sound until the organ is reloaded.
    pub loaded: bool,
}

impl Manual {
    /// The name without the number that some organs put in front.
    pub fn plain_name(&self) -> &str {
        match self.name.split_once('.') {
            Some((number, rest))
                if !rest.trim().is_empty() && number.chars().all(|c| c.is_ascii_digit()) =>
            {
                rest.trim()
            }
            _ => &self.name,
        }
    }
}

/// Something a combination can switch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConsoleElement {
    Stop(usize),
    Coupler(usize),
    Tremulant(String),
    Switch(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CombinationKind {
    General,
    /// Acts on one manual (index into `Organ::manuals`).
    Divisional(usize),
}

/// The buttons of a registration stepper (indices into `Organ::switches`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stepper {
    pub previous: usize,
    pub next: usize,
}

/// A fixed registration defined by the organ file.
#[derive(Debug, Clone, PartialEq)]
pub struct Combination {
    pub id: String,
    pub name: String,
    pub kind: CombinationKind,
    /// Elements the combination controls and the state it sets them to.
    /// Elements not listed are left alone.
    pub elements: Vec<(ConsoleElement, bool)>,
}

/// Which perspectives to load.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum PerspectiveSelection {
    /// Only the primary perspective (the pre-2.0 behaviour).
    #[default]
    Primary,
    /// The named perspectives; unknown names are ignored, and if none
    /// match the primary perspective is used.
    Named(Vec<String>),
}

impl PerspectiveSelection {
    /// Resolves the selection against the perspectives an organ offers,
    /// returning one flag per perspective. `primary` is always a valid index
    /// unless `names` is empty.
    pub fn resolve(&self, names: &[String], primary: usize) -> Vec<bool> {
        let mut enabled = vec![false; names.len()];
        if let PerspectiveSelection::Named(wanted) = self {
            for (i, name) in names.iter().enumerate() {
                enabled[i] = wanted.iter().any(|w| w.eq_ignore_ascii_case(name));
            }
        }
        if !enabled.iter().any(|e| *e) {
            if let Some(slot) = enabled.get_mut(primary) {
                *slot = true;
            }
        }
        enabled
    }
}

/// Represents a rank (a set of pipes).
#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct Rank {
    pub name: String,
    pub id_str: String,      // e.g., "013"
    pub division_id: String, // e.g., "SW"
    pub first_midi_note: u8,
    pub pipe_count: usize,
    pub gain_db: f32,
    pub tracker_delay_ms: u32,
    pub windchest_group_id: Option<String>, // Link to a WindchestGroup
    /// Keyed by MIDI note number (e.g., 36)
    pub pipes: HashMap<u8, Pipe>,
    pub is_percussive: bool,
    /// Index into `Organ::perspectives` (0 when the organ has only one).
    pub perspective: usize,
    /// Indices into `Organ::enclosures` of the swell boxes this rank sits in.
    /// Each of them makes it softer.
    pub enclosures: Arc<[usize]>,
    /// Of the lowest pipe in feet, if the organ definition says so
    pub length: Option<f32>,
    /// To find out how the rank sounds
    pub probes: Arc<[SoundProbe]>,
}

/// The length in feet for a harmonic number of an organ definition, which counts from 64'.
pub fn parse_length(harmonic_number: &str) -> Option<f32> {
    let number: f32 = harmonic_number.trim().parse().ok()?;
    (number > 0.0).then(|| 64.0 / number)
}

/// Represents a Windchest Group (defines shared tremulants/enclosures).
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct WindchestGroup {
    pub name: String,
    pub id_str: String,
    pub tremulant_ids: Vec<String>, // IDs of tremulants attached to this group
}

/// Represents a Tremulant definitions.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct Tremulant {
    pub name: String,
    pub id_str: String,
    pub period: f32, // Period in ms
    pub start_rate: f32,
    pub stop_rate: f32,
    pub amp_mod_depth: f32,      // Amplitude modulation depth
    pub switch_ids: Vec<String>, // Switches that activate this tremulant
    /// The switches it follows, or `None` if the player operates it directly.
    pub follows: Option<SwitchLogic>,
    /// The switch (index into `Organ::switches`) that the player uses for it.
    pub knob: Option<usize>,
    /// How held keys change over to the ranks that were recorded with it.
    /// Without this they only do so when they are pressed again.
    pub fades: Option<TremulantFades>,
    /// How its speed and its depth waver by themselves.
    pub rate_flutter: Option<crate::wind::Flutter>,
    pub depth_flutter: Option<crate::wind::Flutter>,
}

/// How long the ranks that are recorded with and without a tremulant take to
/// come and go when it is switched: the milliseconds that the new one fades
/// in for, and those that the old one fades out for.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TremulantFades {
    pub on: (f32, f32),
    pub off: (f32, f32),
}

/// What a closed swell box takes off a pipe in addition to its level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwellFilter {
    /// Only higher frequencies get weaker.
    pub corner_hz: f32,
    /// What is left of them when the box is fully closed.
    pub closed_gain: f32,
}

impl SwellFilter {
    /// For a box that takes nothing extra off at `max_hz` and `closed_db` at
    /// `min_hz`, so that the slope lies in the middle between them.
    pub fn new(max_hz: f32, min_hz: f32, closed_db: f32) -> Self {
        Self {
            corner_hz: (max_hz * min_hz).sqrt() * 10f32.powf(-closed_db / 40.0),
            closed_gain: 10f32.powf(-closed_db / 20.0),
        }
    }

    /// Takes the same off all frequencies.
    pub fn plain(closed_db: f32) -> Self {
        Self {
            corner_hz: 0.0,
            closed_gain: 10f32.powf(-closed_db / 20.0),
        }
    }
}

/// Represents a single pipe with its attack and release samples.
#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct Pipe {
    pub attack_sample_path: PathBuf,
    pub gain_db: f32,
    pub pitch_tuning_cents: f32,
    /// The swell boxes that change the tone of the pipe (indices into
    /// `Organ::enclosures`).
    pub swell_filters: Arc<[(usize, SwellFilter)]>,
    pub voicing: PipeVoicing,
    pub releases: Vec<ReleaseSample>,
    pub preloaded_bytes: Option<Arc<PreloadedSample>>,
}

/// Represents a release sample and its trigger condition.
#[derive(Debug)]
pub struct ReleaseSample {
    pub path: PathBuf,
    /// Max key press time in ms. -1 means "default".
    pub max_key_press_time_ms: i64,
    pub preloaded_bytes: Option<Arc<PreloadedSample>>,
}

/// The start of a sample is always converted to stereo when it is preloaded
const PRELOADED_CHANNELS: usize = 2;

/// The part of a sample that is kept in memory, shared by all voices that play it.
/// This is either the start of the sample or all of it.
pub struct PreloadedSample {
    /// Interleaved samples
    data: Arc<Vec<f32>>,
    /// The whole sample as FLAC, if `data` is only the start of it and the rest isn't
    /// streamed from disk
    compressed: Option<Arc<FlacSample>>,
    channels: usize,
    /// Length of the whole sample
    total_frames: usize,
    /// First frame of the loop and first frame after it
    loop_range: Option<(usize, usize)>,
}

impl PreloadedSample {
    pub fn new(
        data: Arc<Vec<f32>>,
        channels: usize,
        total_frames: usize,
        loop_info: Option<(u32, u32)>,
    ) -> Self {
        Self {
            data,
            compressed: None,
            channels: channels.max(1),
            total_frames,
            loop_range: valid_loop_range(loop_info, total_frames),
        }
    }

    /// Creates a sample that is completely in memory, but only its start is uncompressed.
    pub fn new_compressed(
        head: Vec<f32>,
        flac: Arc<FlacSample>,
        total_frames: usize,
        loop_info: Option<(u32, u32)>,
    ) -> Self {
        let mut sample = Self::new(Arc::new(head), PRELOADED_CHANNELS, total_frames, loop_info);
        if !sample.is_complete(false) {
            sample.compressed = Some(flac);
        }
        sample
    }

    pub fn compressed(&self) -> Option<&Arc<FlacSample>> {
        self.compressed.as_ref()
    }

    pub fn loop_range(&self) -> Option<(usize, usize)> {
        self.loop_range
    }

    /// Size in bytes
    pub fn size_in_memory(&self) -> usize {
        size_of_val(self.data.as_slice()) + self.compressed.as_ref().map_or(0, |c| c.size_in_memory())
    }

    pub fn frames_in_memory(&self) -> usize {
        self.data.len() / self.channels
    }

    /// The frame where playback ends or jumps back to the start of the loop
    fn end_frame(&self, is_looping: bool) -> usize {
        match self.loop_range {
            Some((_, loop_end)) if is_looping => loop_end,
            _ => self.total_frames,
        }
    }

    /// True if the sample can be played without a loader thread.
    pub fn is_complete(&self, is_looping: bool) -> bool {
        self.frames_in_memory() >= self.end_frame(is_looping)
    }

    /// Number of frames that can be read from the given position on.
    pub fn frames_after(&self, position: usize, is_looping: bool) -> usize {
        if is_looping && self.loop_range.is_some() && self.is_complete(true) {
            usize::MAX
        } else {
            self.frames_in_memory()
                .min(self.end_frame(is_looping))
                .saturating_sub(position)
        }
    }

    /// Appends up to `frames` stereo frames to `out` and advances the position.
    pub fn read(
        &self,
        position: &mut usize,
        is_looping: bool,
        mut frames: usize,
        out: &mut Vec<f32>,
    ) {
        let end = self.frames_in_memory().min(self.end_frame(is_looping));
        while frames > 0 {
            if *position >= end {
                match self.loop_range {
                    Some((loop_start, _)) if is_looping && self.is_complete(true) => {
                        *position = loop_start
                    }
                    _ => return,
                }
            }
            let count = frames.min(end - *position);
            let source = &self.data[*position * self.channels..(*position + count) * self.channels];
            if self.channels == 2 {
                out.extend_from_slice(source);
            } else {
                // Mono is played on both sides, and only the first two of more channels are used
                for frame in source.chunks_exact(self.channels) {
                    out.extend([frame[0], frame[1.min(self.channels - 1)]]);
                }
            }
            *position += count;
            frames -= count;
        }
    }
}

impl std::fmt::Debug for PreloadedSample {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Leaves out the audio data
        f.debug_struct("PreloadedSample")
            .field("frames_in_memory", &self.frames_in_memory())
            .field("total_frames", &self.total_frames)
            .field("loop_range", &self.loop_range)
            .finish_non_exhaustive()
    }
}

/// Converts loop points from a file to a range of frames, if they fit the sample.
pub fn valid_loop_range(
    loop_info: Option<(u32, u32)>,
    total_frames: usize,
) -> Option<(usize, usize)> {
    let (start, end) = loop_info?;
    let start = start as usize;
    let end = if end == 0 { total_frames } else { end as usize };
    (start < end && end <= total_frames).then_some((start, end))
}

/// Internal struct to track unique conversion jobs for parallel processing
#[derive(Hash, Eq, PartialEq, Clone, Debug)]
pub struct ConversionTask {
    pub relative_path: PathBuf,
    // We store cents as an integer (x100) to allow hashing/equality checks
    pub tuning_cents_int: i32,
    pub to_16bit: bool,
}

impl Organ {
    /// Finds the knobs of everything that follows switches, and the switches left over.
    pub fn assign_knobs(&mut self) {
        let mut tremulants: Vec<&mut Tremulant> = self.tremulants.values_mut().collect();
        tremulants.sort_by(|a, b| a.id_str.cmp(&b.id_str));
        let stops = self.stops.iter_mut().map(|s| (&s.follows, &mut s.knob));
        let couplers = self.couplers.iter_mut().map(|c| (&c.follows, &mut c.knob));
        let tremulants = tremulants.into_iter().map(|t| (&t.follows, &mut t.knob));
        let (logics, knobs): (Vec<_>, Vec<_>) = stops
            .chain(couplers)
            .chain(tremulants)
            .map(|(follows, knob)| (follows.as_ref(), knob))
            .unzip();
        let found = find_knobs(&self.switches, &logics);
        self.shared_switches = find_shared_switches(&self.switches, &logics, &found);
        for (knob, found) in knobs.into_iter().zip(found) {
            *knob = found;
        }
        self.blower = self.find_blower();
    }

    /// Finds the switch of the wind: no stop sounds without it. Hauptwerk organs don't tell it
    /// from other switches, so there it is known by its name.
    pub fn find_blower(&self) -> Option<usize> {
        let silences_all = |index: usize| {
            let mut stops = self
                .stops
                .iter()
                .filter(|stop| !stop.is_key_noise)
                .peekable();
            stops.peek().is_some()
                && stops.all(|stop| {
                    let logic = stop.follows.as_ref();
                    logic.is_some_and(|logic| needs_switch(&self.switches, logic, index))
                })
        };
        let is_called_so = |index: usize| {
            let name = self.switches[index].name.to_lowercase();
            name.contains("blower") && !name.contains("noise") && !name.contains("sound")
        };
        let mut shared = self.shared_switches.iter().copied();
        let by_effect = shared.clone().find(|&index| silences_all(index));
        by_effect.or_else(|| shared.find(|&index| is_called_so(index)))
    }

    /// What a button that operates a switch stands for: the first element whose
    /// knob it is, else the switch itself.
    pub fn switch_element(&self, index: usize) -> ConsoleElement {
        let is_knob = |knob: Option<usize>| knob == Some(index);
        if let Some(i) = self.stops.iter().position(|s| is_knob(s.knob)) {
            return ConsoleElement::Stop(i);
        }
        if let Some(i) = self.couplers.iter().position(|c| is_knob(c.knob)) {
            return ConsoleElement::Coupler(i);
        }
        let tremulants = self.tremulants.iter().filter(|(_, t)| is_knob(t.knob));
        match tremulants.map(|(id, _)| id).min() {
            Some(id) => ConsoleElement::Tremulant(id.clone()),
            None => ConsoleElement::Switch(index),
        }
    }

    /// The ranks of the manual. The noises of all keys can stand in the box of one manual, so
    /// they don't count.
    fn list_rank_ids<'a>(&'a self, manual: &'a Manual) -> impl Iterator<Item = String> + 'a {
        let divisions = manual.division_indices.iter();
        divisions
            .filter_map(|&d| self.divisions.get(d))
            .flat_map(|d| &d.stop_indices)
            .map(|&s| &self.stops[s])
            .filter(|stop| !stop.is_key_noise)
            .flat_map(|stop| stop.effective_links())
            .map(|link| link.rank_id.clone())
    }

    /// The boxes that each rank of the manual stands in.
    fn boxes_of_ranks<'a>(&'a self, manual: &'a Manual) -> impl Iterator<Item = Vec<usize>> + 'a {
        self.list_rank_ids(manual)
            .filter_map(|id| Some(&self.ranks.get(&id)?.enclosures))
            .map(|enclosures| {
                // Levels that sliders set are kept as enclosures as well
                let is_box = |e: &usize| !self.enclosures[*e].is_fixed;
                enclosures.iter().copied().filter(is_box).collect()
            })
    }

    /// The boxes that the first enclosed rank of the manual stands in.
    pub fn list_boxes_of(&self, manual: &Manual) -> Vec<usize> {
        let mut boxes = self.boxes_of_ranks(manual);
        boxes.find(|boxes| !boxes.is_empty()).unwrap_or_default()
    }

    /// The boxes that any rank of the manual stands in, and the pedals that let wind to one.
    pub fn list_all_boxes_of(&self, manual: &Manual) -> BTreeSet<usize> {
        let ranks: HashSet<String> = self.list_rank_ids(manual).collect();
        let pedals = self.enclosures.iter().enumerate();
        let pedals = pedals.filter(|(_, e)| e.blown_ranks.iter().any(|id| ranks.contains(id)));
        let boxes = self.boxes_of_ranks(manual).flatten();
        boxes.chain(pedals.map(|(index, _)| index)).collect()
    }

    /// What the coupler adds to its manual, such as "+ Swell 4'".
    pub fn coupler_label(&self, coupler: &Coupler) -> String {
        if coupler.unison_off {
            return t!("gui.coupler_unison_off").to_string();
        }
        let shift = match coupler.key_shift {
            0 => String::new(),
            12 => " 4'".to_string(),
            -12 => " 16'".to_string(),
            keys => format!(" {:+}", keys),
        };
        let kind = match coupler.kind {
            CouplerKind::Normal => String::new(),
            CouplerKind::Bass => format!(" ({})", t!("gui.coupler_bass")),
            CouplerKind::Melody => format!(" ({})", t!("gui.coupler_melody")),
        };
        let is_wanted = |m: &&Manual| m.division_indices.contains(&coupler.dest_division);
        match self.manuals.iter().find(is_wanted) {
            Some(manual) => format!("+ {}{shift}{kind}", manual.plain_name()),
            None => coupler.name.clone(),
        }
    }

    /// The swell boxes that pedals move, apart from the other pedals and the
    /// levels that are kept as enclosures.
    pub fn list_swell_boxes(&self) -> Vec<usize> {
        let is_box = |index: &usize| {
            let has_ranks = self.ranks.values().any(|r| r.enclosures.contains(index));
            has_ranks && !self.enclosures[*index].is_fixed
        };
        (0..self.enclosures.len()).filter(is_box).collect()
    }

    /// True when the definition carried enough information to play the
    /// organ through its own manuals.
    /// Retunes the pipes that are in equal temperament to another one.
    /// Those that keep the tuning of their recording are left alone.
    pub fn apply_temperament(&mut self, name: &str) {
        let Some(offsets) = crate::temperament::offsets(name) else {
            log::warn!("Unknown temperament '{}'", name);
            return;
        };
        if name == crate::temperament::EQUAL {
            return;
        }
        let pipes = self.ranks.values_mut().flat_map(|rank| rank.pipes.values_mut());
        let mut count = 0;
        for pipe in pipes {
            if let Some(note) = pipe.voicing.tempered_note {
                let cents = offsets[note as usize % 12];
                pipe.voicing.detune = (1.0 + pipe.voicing.detune) * 2f32.powf(cents / 1200.0) - 1.0;
                count += 1;
            }
        }
        log::info!("Temperament {}: {} pipes retuned", name, count);
    }

    pub fn has_console(&self) -> bool {
        !self.manuals.is_empty() && self.divisions.iter().any(|d| !d.stop_indices.is_empty())
    }

    /// Loads and parses an organ file (either .organ or .Organ_Hauptwerk_xml).
    /// This function dispatches to the correct parser based on the file extension.
    ///
    /// `max_preload_ram_mb`: The maximum amount of RAM (in MB) to dedicate to preloading attack transients.
    pub fn load(
        path: &Path,
        convert_to_16_bit: bool,
        pre_cache: bool,
        compress_precache: bool,
        original_tuning: bool,
        target_sample_rate: u32,
        progress_tx: Option<mpsc::Sender<(f32, String)>>,
        max_preload_ram_mb: usize,
        perspectives: &PerspectiveSelection,
    ) -> Result<Self> {
        let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        let loader_tx = progress_tx.clone();

        // Dispatch to specific loader modules
        let mut organ = if extension == "organ" {
            organ_grandorgue::load_grandorgue_dir(
                path,
                convert_to_16_bit,
                original_tuning,
                target_sample_rate,
                &loader_tx,
                perspectives,
            )?
        } else if extension == "orgue" {
            organ_grandorgue::load_grandorgue_zip(
                path,
                convert_to_16_bit,
                original_tuning,
                target_sample_rate,
                &loader_tx,
                perspectives,
            )?
        } else if extension == "Organ_Hauptwerk_xml" || extension == "xml" {
            organ_hauptwerk::load_hauptwerk(
                path,
                convert_to_16_bit,
                false,
                original_tuning,
                target_sample_rate,
                &loader_tx,
                perspectives,
            )?
        } else {
            return Err(anyhow!("Unsupported organ file format: {:?}", path));
        };

        organ_manuals::add_missing_manuals(&mut organ);
        add_crescendos(&mut organ);
        let mut offsets: HashMap<String, BTreeSet<i16>> = HashMap::new();
        for link in organ.stops.iter().flat_map(|stop| stop.effective_links()) {
            let of_rank = offsets.entry(link.rank_id).or_default();
            of_rank.insert(link.note_offset);
        }
        for (id, rank) in &mut organ.ranks {
            if let Some(offsets) = offsets.get(id) {
                rank.probes = pick_probes(rank, offsets, target_sample_rate).into();
            }
        }

        let organ_id = &organ_library::register_organ(path);
        if compress_precache && !pre_cache {
            log::info!("[Organ] Compression is ignored, as pre-caching is off.");
        }
        if pre_cache && compress_precache {
            log::info!("[Organ] Pre-caching compressed samples. This may take a moment...");
            organ.precache_compressed(organ_id, target_sample_rate, &progress_tx);
        } else if pre_cache {
            log::info!("[Organ] Pre-caching mode enabled. This may take a moment...");

            // Initialize the caches
            organ.sample_cache = Some(HashMap::new());
            organ.metadata_cache = Some(HashMap::new());

            // Run the parallel loader
            organ.run_parallel_precache(target_sample_rate, progress_tx)?;
        } else {
            // Dynamically calculate frame count based on RAM budget
            organ.preload_attack_samples(
                organ_id,
                target_sample_rate,
                progress_tx,
                max_preload_ram_mb,
                original_tuning,
                convert_to_16_bit,
            )?;
        }
        Ok(organ)
    }

    /// Normalizes a path to an absolute path without resolving symlinks.
    pub fn normalize_path_preserve_symlinks(path: &Path) -> Result<PathBuf> {
        if path.is_absolute() {
            Ok(path.to_path_buf())
        } else {
            // Join with current directory to make absolute, but do NOT call canonicalize()
            Ok(std::env::current_dir()?.join(path))
        }
    }

    /// Helper that converts bytes to a string, trying UTF-8 first, then falling back to Latin-1.
    pub fn bytes_to_string_tolerant(bytes: Vec<u8>) -> String {
        match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => {
                // Recover the bytes from the error
                let bytes = e.into_bytes();
                // Manual ISO-8859-1 decoding: bytes map 1:1 to chars
                bytes.into_iter().map(|b| b as char).collect()
            }
        }
    }

    pub fn try_infer_midi_note_from_filename(path_str: &str) -> Option<f32> {
        let path = Path::new(path_str);
        let stem = path.file_stem().and_then(|s| s.to_str())?;
        let note_str = stem.split('-').next()?;
        match note_str.parse::<u8>() {
            Ok(midi_note) => Some(midi_note as f32),
            Err(_) => None,
        }
    }

    /// Helper to execute a set of unique audio conversion tasks in parallel
    pub fn process_tasks_parallel(
        base_path: &Path,
        cache_path: &Path,
        tasks: HashSet<ConversionTask>,
        target_sample_rate: u32,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) -> Result<()> {
        let task_list: Vec<ConversionTask> = tasks.into_iter().collect();
        let total = task_list.len();
        if total == 0 {
            return Ok(());
        }

        log::info!("Processing {} unique audio samples in parallel...", total);
        let completed = AtomicUsize::new(0);

        task_list.par_iter().for_each(|task| {
            let cents = task.tuning_cents_int as f32 / 100.0;

            match wav_converter::process_sample_file(
                &task.relative_path,
                base_path,
                cache_path,
                cents,
                task.to_16bit,
                target_sample_rate,
            ) {
                Ok(_) => {}
                Err(e) => {
                    log::error!(
                        "Failed to process audio file {:?}: {}",
                        task.relative_path,
                        e
                    );
                }
            }

            if let Some(tx) = progress_tx {
                let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
                if current % 5 == 0 || current == total {
                    let progress = current as f32 / total as f32;
                    let _ = tx.send((progress, t!("gui.progress_processing").to_string()));
                }
            }
        });

        Ok(())
    }

    /// Tries to load the consolidated cache from disk.
    /// Returns None if file doesn't exist, has invalid header, or frame count mismatches.
    fn load_transient_cache(
        &self,
        path: &Path,
        expected_frames: usize,
        expected_original_tuning: bool,
        expected_sample_rate: u32,
        expected_16bit: bool,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) -> Option<HashMap<PathBuf, Arc<PreloadedSample>>> {
        let file = fs::File::open(path).ok()?;
        let mut reader = BufReader::with_capacity(1_024 * 1_024, file);

        // Validate Magic Header
        let mut magic = [0u8; 4];
        if reader.read_exact(&mut magic).is_err() || &magic != b"TRN2" {
            log::warn!("[Cache] Cache file corrupted or invalid format.");
            return None;
        }

        // Validate Frame Count
        let mut frames_buf = [0u8; 8];
        reader.read_exact(&mut frames_buf).ok()?;
        let stored_frames = u64::from_le_bytes(frames_buf) as usize;

        if stored_frames != expected_frames {
            log::info!(
                "[Cache] RAM settings changed (old: {}, new: {}). Invalidating cache.",
                stored_frames,
                expected_frames
            );
            return None;
        }

        // Validate Tuning Setting
        let mut bool_buf = [0u8; 1];
        if reader.read_exact(&mut bool_buf).is_err() {
            return None;
        }
        let stored_tuning = bool_buf[0] != 0;

        if stored_tuning != expected_original_tuning {
            log::info!("[Cache] Tuning setting changed. Invalidating.");
            return None;
        }

        // Validate Sample Rate (New)
        let mut sr_buf = [0u8; 4];
        if reader.read_exact(&mut sr_buf).is_err() {
            return None;
        }
        let stored_sr = u32::from_le_bytes(sr_buf);

        if stored_sr != expected_sample_rate {
            log::info!(
                "[Cache] Sample rate changed (old: {}, new: {}). Invalidating.",
                stored_sr,
                expected_sample_rate
            );
            return None;
        }

        // Validate 16-bit Setting (New)
        if reader.read_exact(&mut bool_buf).is_err() {
            return None;
        }
        let stored_16bit = bool_buf[0] != 0;

        if stored_16bit != expected_16bit {
            log::info!("[Cache] 16-bit conversion setting changed. Invalidating.");
            return None;
        }

        // Read Item Count
        let mut count_buf = [0u8; 8];
        reader.read_exact(&mut count_buf).ok()?;
        let total_count = u64::from_le_bytes(count_buf) as usize;

        log::info!(
            "[Cache] Fast-loading {} samples from cache file...",
            total_count
        );

        let mut map = HashMap::with_capacity(total_count);
        let mut path_buffer = Vec::new();

        for i in 0..total_count {
            // Read Path Length
            let mut len_buf = [0u8; 8];
            if reader.read_exact(&mut len_buf).is_err() {
                break;
            }
            let path_len = u64::from_le_bytes(len_buf) as usize;

            // Read Path String
            path_buffer.resize(path_len, 0);
            if reader.read_exact(&mut path_buffer).is_err() {
                break;
            }

            // Use lossy utf8 conversion to avoid crashing on random bytes
            let path_str = String::from_utf8_lossy(&path_buffer).to_string();
            let path = PathBuf::from(path_str);

            // Read Sample Length and Loop (an empty range means no loop)
            let mut info_buf = [0u8; 24];
            if reader.read_exact(&mut info_buf).is_err() {
                break;
            }
            let info: Vec<usize> = info_buf
                .chunks_exact(8)
                .map(|bytes| u64::from_le_bytes(bytes.try_into().unwrap()) as usize)
                .collect();
            let (total_frames, loop_start, loop_end) = (info[0], info[1], info[2]);

            // Read Data Length (number of f32s)
            if reader.read_exact(&mut len_buf).is_err() {
                break;
            }
            let data_len = u64::from_le_bytes(len_buf) as usize;

            // Allocate the memory as f32s (ensures correct alignment)
            let mut samples = vec![0.0f32; data_len];

            // Safely cast the f32 slice to a mutable u8 slice
            // bytemuck checks that f32 is "Pod" (Plain Old Data) and safe to write bytes into.
            let byte_slice: &mut [u8] = cast_slice_mut(&mut samples);

            // Read directly from file into the vector's memory
            if reader.read_exact(byte_slice).is_err() {
                break;
            }

            let sample = PreloadedSample {
                data: Arc::new(samples),
                compressed: None,
                channels: PRELOADED_CHANNELS,
                total_frames,
                loop_range: (loop_start < loop_end).then_some((loop_start, loop_end)),
            };
            map.insert(path, Arc::new(sample));

            if let Some(tx) = progress_tx {
                if i % 1000 == 0 || i == total_count - 1 {
                    let progress = i as f32 / total_count as f32;
                    let _ = tx.send((progress, t!("gui.progress_cache_read").to_string()));
                }
            }
        }

        if map.len() != total_count {
            log::warn!("[Cache] Truncated cache file. Rebuilding.");
            return None;
        }

        Some(map)
    }

    /// Writes the loaded chunks to a single binary file.
    fn save_transient_cache(
        &self,
        path: &Path,
        data: &HashMap<PathBuf, Arc<PreloadedSample>>,
        frames_per_sample: usize,
        original_tuning: bool,
        sample_rate: u32,
        to_16bit: bool,
        read_since: SystemTime,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) -> Result<()> {
        let file = fs::File::create(path)?;
        let mut writer = BufWriter::with_capacity(1_024 * 1_024, file);

        // Write Magic Header
        writer.write_all(b"TRN2")?;
        // Write Frames Per Sample
        writer.write_all(&(frames_per_sample as u64).to_le_bytes())?;

        // Config: Tuning (1 byte)
        writer.write_all(&[if original_tuning { 1u8 } else { 0u8 }])?;

        // Config: Sample Rate (4 bytes)
        writer.write_all(&sample_rate.to_le_bytes())?;

        // Config: 16-bit (1 byte)
        writer.write_all(&[if to_16bit { 1u8 } else { 0u8 }])?;

        // Write Item Count
        let total_count = data.len();
        writer.write_all(&(total_count as u64).to_le_bytes())?;

        let mut i = 0;
        for (path_buf, sample) in data {
            let samples = sample.data.as_slice();
            let path_str = path_buf.to_string_lossy();
            let path_bytes = path_str.as_bytes();
            writer.write_all(&(path_bytes.len() as u64).to_le_bytes())?;
            writer.write_all(path_bytes)?;

            let (loop_start, loop_end) = sample.loop_range.unwrap_or((0, 0));
            for value in [sample.total_frames, loop_start, loop_end] {
                writer.write_all(&(value as u64).to_le_bytes())?;
            }

            writer.write_all(&(samples.len() as u64).to_le_bytes())?;

            // Safely cast the f32 slice to a u8 slice for writing
            let byte_slice: &[u8] = cast_slice(samples);
            writer.write_all(byte_slice)?;

            if let Some(tx) = progress_tx {
                i += 1;
                if i % 1000 == 0 || i == total_count {
                    let progress = i as f32 / total_count as f32;
                    let _ = tx.send((progress, t!("gui.progress_cache_write").to_string()));
                }
            }
        }

        writer.flush()?;
        organ_cache::set_made_time(writer.get_ref(), read_since);
        log::info!(
            "[Cache] Wrote {} samples to transient cache at {:?}",
            total_count,
            path
        );
        Ok(())
    }

    fn preload_attack_samples(
        &mut self,
        organ_id: &str,
        target_sample_rate: u32,
        progress_tx: Option<mpsc::Sender<(f32, String)>>,
        max_preload_ram_mb: usize,
        original_tuning: bool,
        convert_to_16bit: bool,
    ) -> Result<()> {
        let read_since = SystemTime::now();
        log::info!(
            "[Cache] Calculating pre-load budget based on {} MB limit...",
            max_preload_ram_mb
        );

        // Collect all paths that need loading
        let mut paths = HashSet::new();
        for rank in self.ranks.values() {
            for pipe in rank.pipes.values() {
                paths.insert(pipe.attack_sample_path.clone());
                for r in &pipe.releases {
                    paths.insert(r.path.clone());
                }
            }
        }
        let unique_paths: Vec<PathBuf> = paths.into_iter().collect();
        let total_files = unique_paths.len();

        if total_files == 0 {
            log::debug!("[Cache] No samples found to preload.");
            return Ok(());
        }

        // Calculate frames per file based on RAM budget
        // Total bytes available
        let total_bytes_budget = max_preload_ram_mb as usize * 1024 * 1024;

        // Bytes available per unique file
        let bytes_per_file = total_bytes_budget / total_files;

        // Size of one f32 sample
        let bytes_per_float = std::mem::size_of::<f32>();

        // Heuristic: Assume Stereo (2 channels) to be safe.
        // If files are mono, we simply load less duration than we could have, but we won't crash RAM.
        // If files are stereo, we hit the target exactly.
        let bytes_per_frame = bytes_per_float * PRELOADED_CHANNELS;

        let frames_to_preload = bytes_per_file / bytes_per_frame;

        // Convert to milliseconds for logging (just for user info)
        let ms_preload = (frames_to_preload as f32 / target_sample_rate as f32) * 1000.0;

        log::info!(
            "[Cache] Found {} unique samples. RAM Budget: {} MB.",
            total_files,
            max_preload_ram_mb
        );
        log::info!(
            "[Cache] Allocation: ~{} bytes/file -> Preloading {} frames (~{:.1} ms) per sample.",
            bytes_per_file,
            frames_to_preload,
            ms_preload
        );

        if frames_to_preload == 0 {
            log::warn!("[Cache] RAM budget is too low to preload any meaningful data per file.");
            return Ok(());
        }

        // Check transient cache first
        let mut chunks_map: HashMap<PathBuf, Arc<PreloadedSample>> = HashMap::new();
        let cache_path_result = organ_cache::prepare_preload_file(organ_id, &self.name);

        if let Ok(cache_path) = &cache_path_result {
            if cache_path.exists() {
                if let Some(cached_data) = self.load_transient_cache(
                    cache_path,
                    frames_to_preload,
                    original_tuning,
                    target_sample_rate,
                    convert_to_16bit,
                    &progress_tx,
                ) {
                    if let Some(tx) = &progress_tx {
                        let _ = tx.send((1.0, t!("gui.progress_cache_done").to_string()));
                    }
                    chunks_map = cached_data;
                }
            }
        }

        // The cache may come from another organ, or have the paths from before the samples were
        // moved. Those entries have to go first, the RAM is only enough for one set. The same goes
        // for samples that were replaced.
        let needed: HashSet<&PathBuf> = unique_paths.iter().collect();
        chunks_map.retain(|path, _| {
            let is_current = |cache: &PathBuf| organ_cache::is_up_to_date(cache, path);
            needed.contains(path) && cache_path_result.as_ref().is_ok_and(is_current)
        });

        // Load the wav files that aren't in the cache
        let missing: Vec<&PathBuf> = unique_paths
            .iter()
            .filter(|path| !chunks_map.contains_key(*path))
            .collect();
        if !missing.is_empty() {
            // Load them in parallel
            let loaded_count = AtomicUsize::new(0);
            let new_chunks: HashMap<PathBuf, Arc<PreloadedSample>> = missing
                .par_iter()
                .filter_map(|&path| {
                    // Load just the start using a helper from wav_converter
                    let sample = wav_converter::load_sample_head(
                        path,
                        target_sample_rate,
                        frames_to_preload,
                    )
                    .and_then(|data| {
                        let (total_frames, loop_info) = read_sample_info(path)?;
                        Ok(PreloadedSample::new(
                            Arc::new(data),
                            PRELOADED_CHANNELS,
                            total_frames,
                            loop_info,
                        ))
                    });
                    match sample {
                        Ok(sample) => {
                            let current = loaded_count.fetch_add(1, Ordering::Relaxed);
                            if let Some(tx) = &progress_tx {
                                if current % 50 == 0 {
                                    let _ = tx.send((
                                        current as f32 / missing.len() as f32,
                                        t!("gui.progress_load_transients").to_string(),
                                    ));
                                }
                            }
                            Some((path.clone(), Arc::new(sample)))
                        }
                        Err(e) => {
                            log::warn!("Failed to preload {:?}: {}", path, e);
                            None
                        }
                    }
                })
                .collect();

            // Save to cache for next time
            if !new_chunks.is_empty() {
                chunks_map.extend(new_chunks);
                if let Ok(cache_path) = &cache_path_result
                    && let Err(e) = self.save_transient_cache(
                        cache_path,
                        &chunks_map,
                        frames_to_preload,
                        original_tuning,
                        target_sample_rate,
                        convert_to_16bit,
                        read_since,
                        &progress_tx,
                    )
                {
                    log::error!("Failed to save transient cache: {}", e);
                }
            }
        }

        // Assign the loaded chunks back to the pipes
        self.assign_preloaded_samples(&chunks_map);

        log::info!(
            "[Cache] Successfully pre-loaded {} attack headers.",
            chunks_map.len()
        );
        Ok(())
    }

    /// Gives all pipes access to their preloaded samples.
    fn assign_preloaded_samples(&mut self, samples: &HashMap<PathBuf, Arc<PreloadedSample>>) {
        for rank in self.ranks.values_mut() {
            for pipe in rank.pipes.values_mut() {
                pipe.preloaded_bytes = samples.get(&pipe.attack_sample_path).cloned();
                for release in &mut pipe.releases {
                    release.preloaded_bytes = samples.get(&release.path).cloned();
                }
            }
        }
    }

    fn get_all_unique_sample_paths(&self) -> HashSet<PathBuf> {
        let mut paths = HashSet::new();
        for rank in self.ranks.values() {
            for pipe in rank.pipes.values() {
                paths.insert(pipe.attack_sample_path.clone());
                for release in &pipe.releases {
                    paths.insert(release.path.clone());
                }
            }
        }
        paths
    }

    /// Runs the pre-caching in parallel after the organ struct is built.
    fn precache_compressed(
        &mut self,
        organ_id: &str,
        target_sample_rate: u32,
        progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    ) {
        let paths: Vec<PathBuf> = self.get_all_unique_sample_paths().into_iter().collect();
        let cache_path = organ_cache::prepare_preload_file(organ_id, &self.name)
            .map(|path| path.with_extension("flac.bin"))
            .inspect_err(|e| log::warn!("[Cache] No place for compressed samples: {}", e))
            .ok();
        let samples = organ_flac::load_samples(
            &paths,
            target_sample_rate,
            cache_path.as_deref(),
            progress_tx,
        );
        self.assign_preloaded_samples(&samples);
    }

    fn run_parallel_precache(
        &mut self,
        target_sample_rate: u32,
        progress_tx: Option<mpsc::Sender<(f32, String)>>,
    ) -> Result<()> {
        let paths_to_load: Vec<PathBuf> = self.get_all_unique_sample_paths().into_iter().collect();
        let total_samples = paths_to_load.len();
        if total_samples == 0 {
            log::warn!("[Cache] Pre-cache enabled, but no sample paths were found.");
            return Ok(());
        }

        let loaded_sample_count = AtomicUsize::new(0);
        log::info!("[Cache] Loading {} unique samples...", total_samples);

        let results: Vec<Result<(PathBuf, Arc<Vec<f32>>, Arc<SampleMetadata>)>> = paths_to_load
            .par_iter()
            .map(|path| {
                // This closure runs on a different thread
                let (samples, metadata) =
                    wav_converter::load_sample_as_f32(path, target_sample_rate)
                        .with_context(|| format!("Failed to load sample {:?}", path))?;

                // Report progress atomically
                let count = loaded_sample_count.fetch_add(1, Ordering::SeqCst) + 1;
                if let Some(tx) = &progress_tx {
                    let progress = count as f32 / total_samples as f32;
                    // Only update every few files
                    if count % 10 == 0 || count == total_samples {
                        let _ = tx.send((progress, t!("gui.progress_load_ram").to_string()));
                    }
                }
                Ok((path.clone(), Arc::new(samples), Arc::new(metadata)))
            })
            .collect();

        let mut preloaded = HashMap::with_capacity(total_samples);
        let sample_cache = self.sample_cache.as_mut().unwrap();
        let metadata_cache = self.metadata_cache.as_mut().unwrap();

        for result in results {
            if let Ok((path, samples, metadata)) = result {
                let channels = metadata.channel_count.max(1) as usize;
                let sample = PreloadedSample::new(
                    samples.clone(),
                    channels,
                    samples.len() / channels,
                    metadata.loop_info,
                );
                preloaded.insert(path.clone(), Arc::new(sample));
                sample_cache.insert(path.clone(), samples);
                metadata_cache.insert(path, metadata);
            }
        }
        self.assign_preloaded_samples(&preloaded);
        Ok(())
    }
}

/// Prints a structural summary of real organ definitions so two builds can
/// be compared. `RUSTY_PIPES_TEST_ORGANS=a.organ:b.Organ_Hauptwerk_xml`
#[cfg(test)]
mod real_parse_tests {
    use crate::organ::PerspectiveSelection;
    #[test]
    #[ignore]
    fn real_organ_summaries() {
        let Ok(list) = std::env::var("RUSTY_PIPES_TEST_ORGANS") else {
            return;
        };
        for path in list.split(':') {
            let p = std::path::Path::new(path);
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
            let organ = if ext == "organ" {
                crate::organ_grandorgue::load_grandorgue_dir(
                    p,
                    false,
                    true,
                    48000,
                    &None,
                    &PerspectiveSelection::Primary,
                )
            } else {
                crate::organ_hauptwerk::load_hauptwerk(
                    p,
                    false,
                    false,
                    true,
                    48000,
                    &None,
                    &PerspectiveSelection::Primary,
                )
            }
            .unwrap();
            println!("SUMMARY organ {} stops {} ranks {}", organ.name, organ.stops.len(), organ.ranks.len());
            for s in &organ.stops {
                println!("SUMMARY stop {} | {} | {} | {:?}", s.id_str, s.name, s.division_id, s.rank_ids);
            }
            let mut ids: Vec<&String> = organ.ranks.keys().collect();
            ids.sort();
            for id in ids {
                let r = &organ.ranks[id];
                let mut notes: Vec<u8> = r.pipes.keys().copied().collect();
                notes.sort();
                let rel: usize = r.pipes.values().map(|p| p.releases.len()).sum();
                let mut paths: Vec<String> = r.pipes.values().map(|p| p.attack_sample_path.to_string_lossy().to_string()).collect();
                paths.sort();
                println!("SUMMARY rank {} | {} | gain {:.3} | wc {:?} | pipes {} {:?}-{:?} | rel {} | {:?}", id, r.name, r.gain_db, r.windchest_group_id, notes.len(), notes.first(), notes.last(), rel, paths.first());
            }
            let mut t: Vec<_> = organ.tremulants.values().map(|t| format!("{} {} {} {} {} {}", t.id_str, t.name, t.period, t.start_rate, t.stop_rate, t.amp_mod_depth)).collect();
            t.sort();
            println!("SUMMARY trems {:?}", t);
            let mut w: Vec<_> = organ.windchest_groups.values().map(|w| format!("{} {} {:?}", w.id_str, w.name, w.tremulant_ids)).collect();
            w.sort();
            println!("SUMMARY wc {:?}", w);
            println!("CONSOLE has_console {}", organ.has_console());
            let played = organ.manuals.iter().flat_map(|m| &m.division_indices);
            let played: std::collections::HashSet<usize> = played
                .flat_map(|&d| organ.divisions[d].stop_indices.clone())
                .collect();
            let unplayed = (0..organ.stops.len()).filter(|i| !played.contains(i));
            println!(
                "CONSOLE stops without a manual {:?}",
                unplayed.map(|i| &organ.stops[i].name).collect::<Vec<_>>()
            );
            for (i, m) in organ.manuals.iter().enumerate() {
                println!("CONSOLE manual {} {:?}", i, m);
            }
            for (i, d) in organ.divisions.iter().enumerate() {
                let names: Vec<&str> = d.stop_indices.iter().map(|&s| organ.stops[s].name.as_str()).collect();
                println!("CONSOLE division {} {} trem {:?} stops {} {:?}", i, d.name, d.tremulant_ids, names.len(), &names[..names.len().min(4)]);
            }
            for c in &organ.couplers {
                println!("CONSOLE coupler {:?}", c);
            }
            println!("CONSOLE enclosures {:?}", organ.enclosures);
            let enclosed: Vec<&str> = organ
                .ranks
                .values()
                .filter(|r| !r.enclosures.is_empty())
                .map(|r| r.name.as_str())
                .take(3)
                .collect();
            println!(
                "CONSOLE enclosed ranks {} e.g. {:?}",
                organ
                    .ranks
                    .values()
                    .filter(|r| !r.enclosures.is_empty())
                    .count(),
                enclosed
            );
            println!("CONSOLE perspectives {:?}", organ.perspectives);
            for c in &organ.combinations {
                let on = c.elements.iter().filter(|e| e.1).count();
                println!("CONSOLE combination {} {:?} {:?} elements {} on {} first {:?}", c.id, c.name, c.kind, c.elements.len(), on, c.elements.iter().find(|e| e.1));
            }
            let odd: Vec<String> = organ.stops.iter().filter(|s| s.links.iter().any(|l| l.note_offset != 0 || l.alt.is_some()) || s.links.len() > 1).map(|s| format!("{} {:?}", s.name, s.links)).take(6).collect();
            println!("CONSOLE non-trivial links {:?}", odd);
            println!("CONSOLE sample links {:?} default-on {:?}", organ.stops.first().map(|s| &s.links), organ.stops.iter().filter(|s| s.default_engaged).map(|s| s.name.as_str()).collect::<Vec<_>>());
        }
    }
}

/// Result of sorting an organ's ranks into perspectives.
#[derive(Debug, Default)]
pub struct PerspectivePlan {
    pub perspectives: Vec<Perspective>,
    /// Perspective index per rank id. Ranks that carry no perspective tag
    /// belong to every perspective and are mapped to the primary one.
    pub rank_perspective: HashMap<String, usize>,
    /// Rank ids recorded with the tremulant running ("tremmed" ranks).
    pub tremmed_ranks: HashSet<String>,
}

impl PerspectivePlan {
    /// True when the rank's samples should be loaded.
    pub fn is_loaded(&self, rank_id: &str) -> bool {
        match self.rank_perspective.get(rank_id) {
            Some(&p) => self.perspectives.get(p).is_none_or(|p| p.loaded),
            None => true,
        }
    }

    pub fn perspective_of(&self, rank_id: &str) -> usize {
        self.rank_perspective.get(rank_id).copied().unwrap_or(0)
    }
}

/// Words that sample-set authors use to label recording positions.
const PERSPECTIVE_WORDS: &[&str] = &[
    "front", "rear", "close", "direct", "diffuse", "surround", "distant", "far", "near", "wet",
    "dry", "main", "ambient",
];

/// Extracts (perspective tag, is recorded-tremulant rank) from a rank name
/// such as "012. SW Oboe 8' (rear, tremmed)" or "Principal 8 Rear".
pub fn perspective_tag(rank_name: &str) -> (Option<String>, bool) {
    let lower = rank_name.to_lowercase();
    let tremmed = lower.contains("tremmed") || lower.contains("tremulated");
    // Prefer an explicit "(tag, ...)" suffix.
    if let (Some(open), Some(close)) = (lower.rfind('('), lower.rfind(')')) {
        if open < close {
            for part in lower[open + 1..close].split(',') {
                let part = part.trim();
                if PERSPECTIVE_WORDS.contains(&part) {
                    return (Some(part.to_string()), tremmed);
                }
            }
        }
    }
    for word in lower.split(|c: char| !c.is_alphanumeric()) {
        if PERSPECTIVE_WORDS.contains(&word) {
            return (Some(word.to_string()), tremmed);
        }
    }
    (None, tremmed)
}

/// A rank name with its numbering, perspective tag and tremulant marker
/// removed, for matching the same stop across perspectives.
pub fn rank_base_name(rank_name: &str) -> String {
    let mut name = rank_name.trim();
    // Leading "012." style numbering.
    if let Some(dot) = name.find('.') {
        if dot <= 4 && name[..dot].chars().all(|c| c.is_ascii_digit()) {
            name = name[dot + 1..].trim();
        }
    }
    let mut out = name.to_string();
    if let (Some(open), Some(close)) = (out.rfind('('), out.rfind(')')) {
        if open < close && close == out.trim_end().len() - 1 {
            out.truncate(open);
        }
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn perspective_priority(tag: &str) -> i32 {
    match tag {
        "front" | "direct" | "main" | "dry" => 100,
        "rear" | "diffuse" | "surround" | "wet" | "distant" | "far" | "ambient" => -100,
        _ => 0,
    }
}

/// Groups ranks into perspectives by their names and applies the user's
/// selection. Organs whose ranks carry fewer than two distinct tags get an
/// empty plan (a single implicit perspective).
pub fn plan_perspectives<'a>(
    ranks: impl Iterator<Item = (&'a str, &'a str)>,
    selection: &PerspectiveSelection,
) -> PerspectivePlan {
    plan_perspectives_preferring(ranks, selection, None)
}

/// Like [`plan_perspectives`], but `preferred_primary` (a perspective tag)
/// becomes the primary perspective when the organ has it. Loaders use this
/// to keep the perspective an organ has always been played with.
pub fn plan_perspectives_preferring<'a>(
    ranks: impl Iterator<Item = (&'a str, &'a str)>,
    selection: &PerspectiveSelection,
    preferred_primary: Option<&str>,
) -> PerspectivePlan {
    let mut tags: Vec<String> = Vec::new();
    let mut tagged: Vec<(String, Option<String>)> = Vec::new();
    let mut tremmed_ranks = HashSet::new();
    for (id, name) in ranks {
        let (tag, tremmed) = perspective_tag(name);
        if tremmed {
            tremmed_ranks.insert(id.to_string());
        }
        if let Some(t) = &tag {
            if !tags.contains(t) {
                tags.push(t.clone());
            }
        }
        tagged.push((id.to_string(), tag));
    }
    if tags.len() < 2 {
        return PerspectivePlan {
            tremmed_ranks,
            ..Default::default()
        };
    }
    // Primary first, then by name for a stable order.
    let priority = |tag: &str| {
        if preferred_primary == Some(tag) {
            i32::MAX
        } else {
            perspective_priority(tag)
        }
    };
    tags.sort_by(|a, b| priority(b).cmp(&priority(a)).then(a.cmp(b)));
    let enabled = selection.resolve(&tags, 0);
    let mut rank_perspective = HashMap::new();
    for (id, tag) in tagged {
        if let Some(tag) = tag {
            let index = tags.iter().position(|t| *t == tag).unwrap_or(0);
            rank_perspective.insert(id, index);
        }
    }
    PerspectivePlan {
        perspectives: tags
            .into_iter()
            .zip(enabled)
            .map(|(name, loaded)| Perspective { name, loaded })
            .collect(),
        rank_perspective,
        tremmed_ranks,
    }
}

#[cfg(test)]
mod console_model_tests {
    use super::*;

    #[test]
    fn noises_of_the_keys_do_not_put_a_manual_into_a_box() {
        let rank = Rank {
            enclosures: [0].into(),
            ..Default::default()
        };
        let mut organ = Organ {
            stops: vec![Stop {
                rank_ids: vec!["1".to_string()],
                ..Default::default()
            }],
            ranks: HashMap::from([("1".to_string(), rank)]),
            divisions: vec![Division {
                stop_indices: vec![0],
                ..Default::default()
            }],
            manuals: vec![Manual {
                division_indices: vec![0],
                ..Default::default()
            }],
            enclosures: vec![Enclosure::default()],
            ..Default::default()
        };
        assert_eq!(organ.list_boxes_of(&organ.manuals[0]), [0]);
        organ.stops[0].is_key_noise = true;
        assert!(organ.list_boxes_of(&organ.manuals[0]).is_empty());
        assert!(organ.list_all_boxes_of(&organ.manuals[0]).is_empty());
        // A pedal that lets wind to the rank is no box, but belongs to the manual as well
        organ.stops[0].is_key_noise = false;
        organ.enclosures.push(Enclosure {
            blown_ranks: ["1".to_string()].into(),
            ..Default::default()
        });
        assert_eq!(organ.list_boxes_of(&organ.manuals[0]), [0]);
        assert_eq!(organ.list_all_boxes_of(&organ.manuals[0]), [0, 1].into());
    }

    #[test]
    fn manuals_have_a_name_without_their_number() {
        let plain = |name: &str| {
            let name = name.to_string();
            Manual {
                name,
                ..Default::default()
            }
            .plain_name()
            .to_string()
        };
        assert_eq!(plain("2. Hauptwerk"), "Hauptwerk");
        assert_eq!(plain("Great"), "Great");
        assert_eq!(plain("2."), "2.");
        assert_eq!(plain("St. Cecilia"), "St. Cecilia");
    }

    #[test]
    fn stops_have_a_name_without_their_division() {
        let name = |name: &str, division: &str| {
            let stop = Stop {
                name: name.to_string(),
                division_id: division.to_string(),
                ..Default::default()
            };
            stop.name_in_division().to_string()
        };
        assert_eq!(name("HW Principal 8'", "HW"), "Principal 8'");
        assert_eq!(name("P. Subbass", "P"), "Subbass");
        // Not the division, or nothing else
        assert_eq!(name("Principal 8'", "P"), "Principal 8'");
        assert_eq!(name("HW", "HW"), "HW");
        assert_eq!(name("Flute 4'", ""), "Flute 4'");
    }

    #[test]
    fn a_word_that_all_stops_share_is_dropped() {
        let drop = |names: &[&str]| drop_shared_word(names).map(|names| names.join(", "));
        let second = ["II Gedackt 8'", "II  Viola 8'", "II. Aeoline"];
        assert_eq!(drop(&second).unwrap(), "Gedackt 8', Viola 8', Aeoline");
        assert_eq!(drop(&["I Gedackt", "II Viola", "I Aeoline"]), None);
        assert_eq!(drop(&["Flute 8'", "Flute 4'", "Flute 2'"]), None);
        assert_eq!(drop(&["Viola", "Viola", "Viola"]), None);
        assert_eq!(drop(&["Vox humana", "Vox coelestis"]), None);
        assert_eq!(drop(&[]), None);
    }

    #[test]
    fn link_key_mapping() {
        let link = StopRankLink {
            first_note: 48,
            key_count: 12,
            note_offset: -12,
            ..StopRankLink::simple("1")
        };
        assert_eq!(link.pipe_for_key(47), None);
        assert_eq!(link.pipe_for_key(48), Some(36));
        assert_eq!(link.pipe_for_key(59), Some(47));
        assert_eq!(link.pipe_for_key(60), None);
        let open = StopRankLink::simple("1");
        assert_eq!(open.pipe_for_key(0), Some(0));
        assert_eq!(open.pipe_for_key(127), Some(127));
        let up = StopRankLink {
            note_offset: 12,
            ..StopRankLink::simple("1")
        };
        assert_eq!(up.pipe_for_key(120), None);
    }

    #[test]
    fn perspective_tags_and_base_names() {
        assert_eq!(
            perspective_tag("001. P  Principal 16' (close)"),
            (Some("close".into()), false)
        );
        assert_eq!(
            perspective_tag("275. PO  Scharff 5f. (rear, tremmed)"),
            (Some("rear".into()), true)
        );
        assert_eq!(perspective_tag("Principal 8 Front"), (Some("front".into()), false));
        assert_eq!(perspective_tag("01.  P  Principalbass 16'"), (None, false));
        assert_eq!(
            rank_base_name("275. PO  Scharff 5f. (rear, tremmed)"),
            rank_base_name("083. PO Scharff 5f. (close)")
        );
        assert_eq!(rank_base_name("01.  P  Principalbass 16'"), "p principalbass 16'");
    }

    #[test]
    fn perspective_planning() {
        let ranks = [
            ("1", "Principal (close)"),
            ("2", "Principal (front)"),
            ("3", "Principal (rear)"),
            ("4", "Oboe (rear, tremmed)"),
            ("5", "Blower noise"),
        ];
        let plan = plan_perspectives(ranks.iter().copied(), &PerspectiveSelection::Primary);
        let names: Vec<&str> = plan.perspectives.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["front", "close", "rear"]);
        let loaded: Vec<bool> = plan.perspectives.iter().map(|p| p.loaded).collect();
        assert_eq!(loaded, [true, false, false]);
        assert!(plan.is_loaded("2"));
        assert!(!plan.is_loaded("1"));
        assert!(plan.is_loaded("5"), "untagged ranks always load");
        assert!(plan.tremmed_ranks.contains("4"));

        let sel = PerspectiveSelection::Named(vec!["Rear".into(), "close".into()]);
        let plan = plan_perspectives(ranks.iter().copied(), &sel);
        let loaded: Vec<bool> = plan.perspectives.iter().map(|p| p.loaded).collect();
        assert_eq!(loaded, [false, true, true]);

        // A selection that matches nothing falls back to the primary.
        let sel = PerspectiveSelection::Named(vec!["nowhere".into()]);
        let plan = plan_perspectives(ranks.iter().copied(), &sel);
        assert!(plan.perspectives[0].loaded);

        // A loader can name the perspective that must stay the default.
        let plan = plan_perspectives_preferring(
            ranks.iter().copied(),
            &PerspectiveSelection::Primary,
            Some("close"),
        );
        let names: Vec<&str> = plan.perspectives.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["close", "front", "rear"]);
        assert!(plan.is_loaded("1") && !plan.is_loaded("2"));

        // One tag only: no perspectives at all.
        let plan = plan_perspectives(
            [("1", "A (front)"), ("2", "B")].into_iter(),
            &PerspectiveSelection::Primary,
        );
        assert!(plan.perspectives.is_empty());
        assert!(plan.is_loaded("1"));
    }
}
