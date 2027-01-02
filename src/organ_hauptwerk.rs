use anyhow::{Context, Result, anyhow};
use quick_xml::de::Deserializer;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use rust_i18n::t;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{File, canonicalize};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use crate::organ::{
    AltRank, Combination, CombinationKind, ConsoleElement, ConversionTask, Coupler, Division,
    Enclosure, Manual, Organ, PerspectiveSelection, Pipe, Rank, ReleaseSample, Stepper, Stop,
    StopRankLink, SwellFilter, Tremulant, WindchestGroup, parse_length, rank_base_name,
    rank_full_name, rank_words_without_tremulant,
};
use crate::organ_cache;
use crate::organ_hauptwerk_display::{DisplayRefs, build_display};
use crate::organ_hauptwerk_switches::{Outputs, PipeOutputs, build_switch_network};
use crate::organ_pallets::{Link, Pallets, split_by_key};
use crate::organ_perspectives::{PerspectivePlan, VolumeSliders};
use crate::wind::Flutter;
use crate::wav_converter;

// XML Helper Definitions

fn default_string() -> String {
    "".to_string()
}
fn default_i64() -> i64 {
    -1
}
fn default_u8() -> u8 {
    0
}

/// Reads an integer, treating an empty or malformed value like a missing one
/// so that a blank optional field doesn't discard the whole element.
fn i64_or_default<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    let value = String::deserialize(deserializer)?;
    Ok(value.trim().parse().unwrap_or_else(|_| default_i64()))
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlV7Object {
    a: Option<String>,
    b: Option<String>,
    c: Option<String>,
    d: Option<String>,
    e: Option<String>,
    f: Option<String>,
    g: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlDivision {
    #[serde(rename = "DivisionID", alias = "a", default = "default_string")]
    id: String,
    #[serde(rename = "Name", alias = "b", default = "default_string")]
    name: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlGeneral {
    #[serde(
        rename = "Name",
        alias = "Identification_Name",
        default = "default_string"
    )]
    name: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlStop {
    #[serde(rename = "StopID")]
    id: String,
    #[serde(rename = "Name", default = "default_string")]
    name: String,
    #[serde(rename = "DivisionID", default = "default_string")]
    division_id: String,
    #[serde(rename = "ControllingSwitchID", default)]
    controlling_switch: Option<String>,
    #[serde(rename = "Hint_PrimaryAssociatedRankID", default)]
    main_rank: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq, Default, Clone)]
struct XmlStopRank {
    #[serde(rename = "StopID")]
    stop_id: String,
    #[serde(rename = "RankID")]
    rank_id: String,
    #[serde(rename = "MIDINoteNumOfFirstMappedDivisionInputNode", default)]
    first_note: Option<String>,
    #[serde(rename = "NumberOfMappedDivisionInputNodes", default)]
    key_count: Option<String>,
    #[serde(rename = "MIDINoteNumIncrementFromDivisionToRank", default)]
    note_increment: Option<String>,
    #[serde(rename = "AlternateRankID", default)]
    alternate_rank: Option<String>,
    #[serde(rename = "SwitchIDToSwitchToAlternateRank", default)]
    alternate_switch: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlRank {
    #[serde(rename = "RankID")]
    id: String,
    #[serde(rename = "Name", default = "default_string")]
    name: String,
    #[serde(rename = "DivisionID", default = "default_string")]
    division_id: String,
}

#[derive(Debug, Default, Deserialize, PartialEq)]
struct XmlPipe {
    #[serde(rename = "PipeID", default = "default_string")]
    id: String,
    #[serde(rename = "RankID", default = "default_string")]
    rank_id: String,
    #[serde(rename = "NormalMIDINoteNumber", default = "default_u8")]
    midi_note: u8,
    /// Opens the pipe
    #[serde(rename = "ControllingPalletSwitchID", default)]
    pallet_switch: Option<String>,
    #[serde(rename = "Pitch_OriginalOrgan_PitchHz", default)]
    pitch_hz: Option<String>,
    /// 8 for a pipe that sounds the note of its key, 16 for the octave above
    #[serde(rename = "Pitch_Tempered_RankBasePitch64ftHarmonicNum", default)]
    harmonic: Option<String>,
    /// Where it takes its wind from, and how much
    #[serde(rename = "WindSupply_SourceWindCompartmentID", default)]
    wind_compartment: Option<String>,
    #[serde(rename = "WindSupply_MassFlowRateKilogramsPerSecAtReferencePressureDiff", default)]
    wind_flow: Option<String>,
    #[serde(rename = "WindSupply_ReferencePressureDifferenceInches", default)]
    wind_reference: Option<String>,
    /// How far it may be out of tune once it has been tuned to a temperament:
    /// in cents and in Hz, whichever is less
    #[serde(rename = "Pitch_Tempered_RandomTuningError_MaxDetuningPctSemitones", default)]
    tuning_error_cents: Option<String>,
    #[serde(rename = "Pitch_Tempered_RandomTuningError_MaxDetuningHz", default)]
    tuning_error_hz: Option<String>,
    #[serde(rename = "Pitch_Tempered_RandomTuningError_IndexGeneratingProbabilityFn", default)]
    tuning_error_index: Option<String>,
    /// How the speed of its key lets the wind in
    #[serde(rename = "WindSupply_KeyVelocityResp_RespondToVelocity", default)]
    key_responds: Option<String>,
    #[serde(rename = "WindSupply_KeyVelocityResp_InitialFlowScalingPct", default)]
    key_initial_flow: Option<String>,
    #[serde(rename = "WindSupply_KeyVelocityResp_TimeToReachMaxFlowMsWithMinVel", default)]
    key_slow_ms: Option<String>,
    #[serde(rename = "WindSupply_KeyVelocityResp_TimeToReachMaxFlowMsWithMaxVel", default)]
    key_fast_ms: Option<String>,
    /// How its wind wavers
    #[serde(rename = "WindSupply_FlowRandomisation_RandomiseFlow", default)]
    flow_wavers: Option<String>,
    #[serde(rename = "WindSupply_FlowRandomisation_PositiveAcceleratingCoeff", default)]
    flow_pull: Option<String>,
    #[serde(rename = "WindSupply_FlowRandomisation_PositiveDampingCoeff", default)]
    flow_damping: Option<String>,
    #[serde(rename = "WindSupply_FlowRandomisation_IndexGeneratingProbabilityFn", default)]
    flow_index: Option<String>,
    #[serde(rename = "WindSupply_FlowRandomisation_MaxFlowFluctuationPct", default)]
    flow_max: Option<String>,
    /// How the depth of its tremulant wavers
    #[serde(rename = "TremulantDepthRandomisation_RandomiseTremDepth", default)]
    tremulant_wavers: Option<String>,
    #[serde(rename = "TremulantDepthRandomisation_PositiveAcceleratingCoeff", default)]
    tremulant_pull: Option<String>,
    #[serde(rename = "TremulantDepthRandomisation_PositiveDampingCoeff", default)]
    tremulant_damping: Option<String>,
    #[serde(rename = "TremulantDepthRandomisation_IndexGeneratingProbabilityFn", default)]
    tremulant_index: Option<String>,
    #[serde(rename = "TremulantDepthRandomisation_MaxDepthFluctuationPct", default)]
    tremulant_max: Option<String>,
}

impl XmlPipe {
    /// The frequency of the pipe in equal temperament, if it has a pitch.
    fn tempered_frequency(&self, base_hz: f32) -> Option<f32> {
        let harmonic = opt_num::<f32>(&self.harmonic).filter(|h| *h > 0.0)?;
        Some(base_hz * 2f32.powf((self.midi_note as f32 - 69.0) / 12.0) * harmonic / 8.0)
    }

    /// The part of its frequency that the pipe has to be raised by to be in
    /// tune in equal temperament, if its sample has the frequency `sample_hz`
    /// as it is played. On top of that comes the little error that the
    /// definition asks for. `None` if the pipe has no pitch, or if that is
    /// so far away that something must be wrong.
    fn tempering(&self, sample_hz: f32, base_hz: f32) -> Option<f32> {
        let tempered = self.tempered_frequency(base_hz)?;
        let raise = tempered / sample_hz * (1.0 + self.tuning_error(tempered)) - 1.0;
        (raise.is_finite() && raise.abs() < MAX_TEMPERING).then_some(raise)
    }

    /// The part of its frequency `hz` that the pipe is out of tune by. It is
    /// random, but the same every time the organ is loaded: a number from 0
    /// to 1 to the power of the index, to either side, times the most that
    /// the definition allows.
    fn tuning_error(&self, hz: f32) -> f32 {
        let number = |value: &Option<String>| opt_num::<f32>(value).filter(|v| v.is_finite() && *v > 0.0);
        let cents = number(&self.tuning_error_cents).map(|cents| 2f32.powf(cents / 1200.0) - 1.0);
        let beats = number(&self.tuning_error_hz).map(|beats| beats / hz);
        let most = match (cents, beats) {
            (Some(cents), Some(beats)) => cents.min(beats),
            (Some(most), None) | (None, Some(most)) => most,
            (None, None) => return 0.0,
        };
        // The same pipe always gets the same numbers
        let mut seed: u32 = 0x811C_9DC5;
        for byte in self.rank_id.bytes().chain([b'/', self.midi_note]) {
            seed = (seed ^ byte as u32).wrapping_mul(0x0100_0193);
        }
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let side = if random() < 0.5 { -1.0 } else { 1.0 };
        let index = number(&self.tuning_error_index).unwrap_or(1.0);
        side * random().powf(index) * most
    }
}

/// Something that wavers at random, if the definition turns that on.
fn read_flutter(
    is_on: Option<&str>,
    max_percent: Option<f32>,
    pull: Option<f32>,
    damping: Option<f32>,
    index: Option<f32>,
) -> Option<Flutter> {
    let flutter = Flutter {
        max: max_percent.filter(|m| m.is_finite())? / 100.0,
        pull: pull.filter(|p| p.is_finite())?,
        damping: damping.filter(|d| d.is_finite()).unwrap_or(0.0),
        index: index.filter(|i| i.is_finite()).unwrap_or(1.0),
    };
    (is_on == Some("Y") && flutter.max > 0.0 && flutter.pull > 0.0).then_some(flutter)
}

impl XmlPipe {
    /// The frequency that the pipe sounds at, roughly.
    fn frequency(&self, base_hz: f32) -> f32 {
        if let Some(hz) = opt_num::<f32>(&self.pitch_hz).filter(|hz| *hz > 0.0) {
            return hz;
        }
        let harmonic = opt_num::<f32>(&self.harmonic).filter(|h| *h > 0.0);
        let of_key = base_hz * 2f32.powf((self.midi_note as f32 - 69.0) / 12.0);
        of_key * harmonic.unwrap_or(8.0) / 8.0
    }
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlLayer {
    #[serde(rename = "LayerID")]
    id: String,
    #[serde(rename = "PipeID")]
    pipe_id: String,
    /// The control that scales its volume
    #[serde(rename = "AmpLvl_ScalingContinuousControlID", default)]
    level_control: Option<String>,
    /// The control that retunes it, by so many Hz per step
    #[serde(rename = "PitchLvl_IncrementingContinuousControlID", default)]
    pitch_control: Option<String>,
    #[serde(rename = "PitchLvl_IncrementingCtsCtrlSensitivityHzPerCtrlUnit", default)]
    pitch_sensitivity: Option<String>,
    /// The control that adds to the level of its overtones
    #[serde(rename = "HarmonicShaping_IncrementingContinuousControlID", default)]
    tone_control: Option<String>,
    /// What it does while the wind is weak
    #[serde(rename = "AmpLvl_PctOfReferenceAirFlowRateAtWhichPipeBeginsToSound", default)]
    wind_sounds_from: Option<String>,
    #[serde(rename = "PitchLvl_PercentageOfPipeReferenceAirMassFlowRate", default)]
    wind_pitch_percent: Option<String>,
    #[serde(rename = "PitchLvl_PitchDecrementPctSemitonesAtThisFlowRate", default)]
    wind_pitch_cents: Option<String>,
    #[serde(rename = "PitchLvl_WindModelModDepthAdjustPercent", default)]
    wind_pitch_depth: Option<String>,
    #[serde(rename = "HarmonicShaping_PercentageOfPipeReferenceAirMassFlowRate", default)]
    wind_tone_percent: Option<String>,
    #[serde(rename = "HarmonicShaping_ThirdAndUpperHarmonicsAttnAtThisFlowRateDecibls", default)]
    wind_tone_db: Option<String>,
}

impl XmlLayer {
    /// What a percent of missing wind does: the cents that the pitch drops
    /// by and the decibels that the overtones lose.
    fn per_missing_percent(percent: &Option<String>, amount: &Option<String>) -> f32 {
        let missing = 100.0 - opt_num::<f32>(percent).unwrap_or(100.0);
        let amount = opt_num::<f32>(amount).unwrap_or(0.0);
        if missing > 0.0 && amount.is_finite() { amount / missing } else { 0.0 }
    }
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlSample {
    #[serde(rename = "SampleID")]
    id: String,
    #[serde(rename = "SampleFilename", default = "default_string")]
    path: String,
    #[serde(rename = "InstallationPackageID", default = "default_string")]
    installation_package_id: String,
    pitch_exact_sample_pitch: Option<f32>,
    pitch_normal_midi_note_number: Option<u8>,
    /// The frequency that the sample was measured to have
    #[serde(rename = "Pitch_ExactSamplePitch", default)]
    exact_pitch: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlAttackSample {
    #[serde(rename = "LayerID")]
    layer_id: String,
    #[serde(rename = "SampleID")]
    sample_id: String,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlReleaseSample {
    #[serde(rename = "LayerID")]
    layer_id: String,
    #[serde(
        rename = "ReleaseSelCriteria_LatestKeyReleaseTimeMs",
        default = "default_i64",
        deserialize_with = "i64_or_default"
    )]
    latest_key_release_time_ms: i64,
    // Separate field instead of a serde alias, which rejects elements that have both
    #[serde(
        rename = "MaxKeypressTimeMilliseconds",
        default = "default_i64",
        deserialize_with = "i64_or_default"
    )]
    max_keypress_time_ms: i64,
    #[serde(rename = "SampleID")]
    sample_id: String,
}

impl XmlReleaseSample {
    /// Longest key press this release is meant for, or -1 for the default release.
    fn max_key_press_time_ms(&self) -> i64 {
        if self.latest_key_release_time_ms != default_i64() {
            self.latest_key_release_time_ms
        } else {
            self.max_keypress_time_ms
        }
    }
}

/// Determine the organ root directory by checking for the existence
/// of the 'OrganInstallationPackages' sibling directory.
fn detect_hauptwerk_organ_root(xml_path: &Path) -> Result<PathBuf> {
    // Helper to validate and resolve the Packages directory
    let resolve_packages = |root: &Path| -> Option<PathBuf> {
        let packages_link = root.join("OrganInstallationPackages");
        if packages_link.exists() {
            // Resolve the 'OrganInstallationPackages' directory itself.
            // If it is a symlink, this gets the physical path on the external drive.
            // If it is a real directory, it gets the absolute path.
            if let Ok(canonical_packages) = canonicalize(&packages_link) {
                // We return the parent of the physical packages folder as the true root.
                return canonical_packages.parent().map(|p| p.to_path_buf());
            }
            // Fallback for weird permissions, though unlikely if exists() returned true
            return Some(root.to_path_buf());
        }
        None
    };

    // Strategy 1: Check relative to the Logical Path
    let logical_path = Organ::normalize_path_preserve_symlinks(xml_path)?;
    if let Some(parent) = logical_path.parent() {
        if let Some(root) = parent.parent() {
            if let Some(valid_root) = resolve_packages(root) {
                log::info!("Located sample data root: {:?}", valid_root);
                return Ok(valid_root);
            }
        }
    }

    // Strategy 2: Check relative to the Canonical Path
    if let Ok(physical_path) = canonicalize(xml_path) {
        if let Some(parent) = physical_path.parent() {
            if let Some(root) = parent.parent() {
                if let Some(valid_root) = resolve_packages(root) {
                    log::info!(
                        "Located sample data root via canonical path: {:?}",
                        valid_root
                    );
                    return Ok(valid_root);
                }
            }
        }
    }

    // Failure: We can't find the data directory.
    Err(anyhow!(
        "Invalid Hauptwerk file structure. Could not locate 'OrganInstallationPackages' sibling directory for {:?}",
        xml_path
    ))
}

/// Deserializes a single XML element that was captured as a string.
fn parse_snippet<'a, T: Deserialize<'a>>(xml: &'a str) -> Result<T> {
    let mut reader = quick_xml::reader::NsReader::from_str(xml);
    // read_element_raw() already trimmed the values. Trimming here would also
    // strip the spaces around entities, which split a value into several events.
    reader.config_mut().trim_text(false);
    reader.config_mut().expand_empty_elements = true;
    let mut deserializer = Deserializer::borrowing(reader);
    T::deserialize(&mut deserializer).map_err(|e| anyhow::anyhow!("{}", e))
}

/// Copies the element opened by `start_event`, up to its end tag, into a string.
fn read_element_raw<R: BufRead>(
    reader: &mut Reader<R>,
    start_event: &BytesStart,
    tag_name: &[u8],
) -> Result<String> {
    let mut depth = 1;
    let mut xml = String::from("<");
    let name_str = String::from_utf8_lossy(tag_name);
    xml.push_str(&name_str);

    for attr in start_event.attributes() {
        let attr = attr?;
        xml.push(' ');
        xml.push_str(attr.key.as_ref());
        xml.push_str("=\"");
        xml.push_str(&attr.value);
        xml.push_str("\"");
    }
    xml.push('>');

    let mut buf = Vec::new();
    // Text and entities of the current value, trimmed once it is complete
    let mut value = String::new();
    loop {
        let event = reader.read_event_into(&mut buf)?;
        if !matches!(event, Event::Text(_) | Event::GeneralRef(_)) {
            xml.push_str(value.trim_ascii());
            value.clear();
        }
        match event {
            Event::Start(e) => {
                depth += 1;
                xml.push('<');
                xml.push_str(e.name().as_ref());
                for attr in e.attributes() {
                    let attr = attr?;
                    xml.push(' ');
                    xml.push_str(attr.key.as_ref());
                    xml.push_str("=\"");
                    xml.push_str(&attr.value);
                    xml.push_str("\"");
                }
                xml.push('>');
            }
            Event::End(e) => {
                depth -= 1;
                xml.push_str("</");
                xml.push_str(e.name().as_ref());
                xml.push('>');
                if depth == 0 {
                    return Ok(xml);
                }
            }
            Event::Empty(e) => {
                xml.push('<');
                xml.push_str(e.name().as_ref());
                for attr in e.attributes() {
                    let attr = attr?;
                    xml.push(' ');
                    xml.push_str(attr.key.as_ref());
                    xml.push_str("=\"");
                    xml.push_str(&attr.value);
                    xml.push_str("\"");
                }
                xml.push_str("/>");
            }
            Event::Text(e) => value.push_str(&e),
            // Entities such as "&#xDF;" arrive separately from the surrounding text
            Event::GeneralRef(e) => {
                let name: &str = &e;
                let is_known = match e.resolve_char_ref() {
                    Ok(Some(_)) => true,
                    Ok(None) => resolve_predefined_entity(&name).is_some(),
                    Err(_) => false,
                };
                // Escape unknown entities so they stay as text. Left as they
                // are, they would make the whole element fail to parse.
                value.push_str(if is_known { "&" } else { "&amp;" });
                value.push_str(&name);
                value.push(';');
            }
            Event::CData(e) => {
                xml.push_str("<![CDATA[");
                xml.push_str(&e);
                xml.push_str("]]>");
            }
            Event::Eof => return Err(anyhow!("Unexpected EOF while reading {}", name_str)),
            _ => {}
        }
        buf.clear();
    }
}

pub(crate) type Fields = HashMap<String, String>;

/// Object lists that describe the console. They are read as plain field
/// maps, since only a few of their many fields are needed.
const CONSOLE_OBJECT_TYPES: &[&str] = &[
    "Keyboard",
    "KeyAction",
    "Tremulant",
    "TremulantWaveform",
    "TremulantWaveformPipe",
    "Enclosure",
    "EnclosurePipe",
    "Combination",
    "CombinationElement",
    "SwitchLinkage",
    "DivisionInput",
    // The graphical console
    "Switch",
    "DisplayPage",
    "ImageSet",
    "ImageSetElement",
    "ImageSetInstance",
    "KeyImageSet",
    "KeyboardKey",
    "ContinuousControl",
    "ContinuousControlImageSetStage",
    "ContinuousControlLinkage",
    "ContinuousControlDoubleLinkage",
    "ContinuousControlStageSwitch",
    "WindCompartment",
    "WindCompartmentLinkage",
    "TextInstance",
    "TextStyle",
];

/// Collects the non-empty child elements of a captured element as text.
fn parse_fields(raw: &str) -> Fields {
    let mut fields = Fields::new();
    let mut reader = Reader::from_str(raw);
    let mut depth = 0;
    let mut current: Option<String> = None;
    let mut value = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth == 2 {
                    current = Some(e.name().as_ref().to_string());
                    value.clear();
                }
            }
            Ok(Event::Text(e)) if depth == 2 => value.push_str(&e),
            Ok(Event::GeneralRef(e)) if depth == 2 => {
                let name: &str = &e;
                match e.resolve_char_ref() {
                    Ok(Some(c)) => value.push(c),
                    _ => match resolve_predefined_entity(name) {
                        Some(text) => value.push_str(text),
                        None => {
                            value.push('&');
                            value.push_str(name);
                            value.push(';');
                        }
                    },
                }
            }
            Ok(Event::End(_)) => {
                if depth == 2 {
                    if let Some(name) = current.take() {
                        let text = value.trim();
                        if !text.is_empty() {
                            fields.insert(name, text.to_string());
                        }
                    }
                }
                depth -= 1;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    fields
}

pub(crate) fn field<'a>(fields: &'a Fields, name: &str) -> Option<&'a str> {
    fields.get(name).map(|s| s.as_str())
}

pub(crate) fn field_num<T: std::str::FromStr>(fields: &Fields, name: &str) -> Option<T> {
    field(fields, name)?.parse().ok()
}

/// The largest part of its frequency that a pipe is moved by to be in tune.
const MAX_TEMPERING: f32 = 0.09;

/// What a switch is assigned to by default if it steps Hauptwerk's own
/// registration stepper back or on.
const STEPPER_PREVIOUS: &str = "900369";
const STEPPER_NEXT: &str = "900366";

/// The ID of a control, if one is given.
fn control_id(id: &Option<String>) -> Option<&str> {
    id.as_deref().map(str::trim).filter(|id| !id.is_empty() && *id != "0")
}

fn opt_num<T: std::str::FromStr>(value: &Option<String>) -> Option<T> {
    value.as_deref()?.trim().parse().ok()
}

/// Rank links of a stop from its `StopRank` rows. The alternate rank's
/// tremulant is filled in later (`alt.tremulant_id` holds the switch id).
fn explicit_links(rows: &[XmlStopRank]) -> Vec<StopRankLink> {
    rows.iter()
        .map(|row| {
            let alt = match (&row.alternate_rank, &row.alternate_switch) {
                (Some(rank), Some(switch)) if !rank.is_empty() && !switch.is_empty() => {
                    Some(AltRank {
                        rank_id: rank.clone(),
                        tremulant_id: format!("switch:{}", switch),
                    })
                }
                _ => None,
            };
            StopRankLink {
                rank_id: row.rank_id.clone(),
                note_offset: opt_num::<i16>(&row.note_increment).unwrap_or(0),
                first_note: opt_num::<u8>(&row.first_note).unwrap_or(0),
                key_count: opt_num::<u16>(&row.key_count).unwrap_or(0).min(127) as u8,
                alt,
            }
        })
        .collect()
}

/// Rank links for a stop in sets without a stop-rank table: the matched rank
/// plus the ranks of the same name in the other perspectives. Ranks recorded
/// with the tremulant running become the alternate of their perspective
/// (`alt.tremulant_id` holds the division id until tremulants are known).
fn sibling_links(
    rank_ids: &[String],
    ranks: &HashMap<String, Rank>,
    plan: &PerspectivePlan,
    division_id: &str,
) -> Vec<StopRankLink> {
    let Some(primary) = rank_ids.first().and_then(|id| ranks.get(id)) else {
        return Vec::new();
    };
    if plan.perspectives.is_empty() && plan.tremmed_ranks.is_empty() {
        return Vec::new(); // single rank at pitch
    }
    let base = rank_base_name(&primary.name);
    let mut siblings: Vec<&Rank> = ranks
        .values()
        .filter(|r| rank_base_name(&r.name) == base)
        .collect();
    siblings.sort_by_key(|r| r.id_str.parse::<u32>().unwrap_or(u32::MAX));

    let mut links: Vec<StopRankLink> = Vec::new();
    for rank in siblings.iter().filter(|r| !plan.tremmed_ranks.contains(&r.id_str)) {
        links.push(StopRankLink {
            alt: find_tremmed_rank(&rank.id_str, ranks, plan, division_id),
            ..StopRankLink::simple(&rank.id_str)
        });
    }
    if links.is_empty() {
        links.push(StopRankLink::simple(&primary.id_str));
    }
    links
}

pub(crate) fn numeric(id: &str) -> u32 {
    id.parse().unwrap_or(u32::MAX)
}

/// Stops that only make the sound of the action, or have no name.
fn is_noise_stop(name: &str) -> bool {
    name.contains("Key action") || name.contains("noise") || name.is_empty()
}

/// The ranks of each stop with their notes, as pairs of a key and a pipe.
type PlayedRanks<'a> = HashMap<&'a str, HashMap<&'a str, Vec<(u8, u8)>>>;

/// Finds the pipes of each stop through the switches that open them. Some sets
/// have no stop-rank table, so their stops, keys and pipes are only connected
/// by switches. Returns nothing if no pipe is reached that way.
fn trace_ranks<'a>(
    stops: &'a [XmlStop],
    pipes: &'a [XmlPipe],
    extras: &'a HashMap<String, Vec<Fields>>,
) -> PlayedRanks<'a> {
    let list = |name: &str| extras.get(name).map(Vec::as_slice).unwrap_or_default();
    let is_off = |fields: &Fields, name: &str| field(fields, name) == Some("N");

    let always_on: HashSet<&str> = list("Switch")
        .iter()
        .filter(|s| field(s, "DefaultToEngaged") == Some("Y"))
        .filter_map(|s| field(s, "SwitchID"))
        .collect();
    let mut pallets = Pallets::default();
    for l in list("SwitchLinkage") {
        let (Some(source), Some(dest)) = (field(l, "SourceSwitchID"), field(l, "DestSwitchID"))
        else {
            continue;
        };
        if !matches!(field(l, "EngageLinkActionCode"), None | Some("1")) {
            continue;
        }
        let condition = field(l, "ConditionSwitchID");
        let source_is_off = is_off(l, "SourceSwitchLinkIfEngaged");
        let condition_is_off = is_off(l, "ConditionSwitchLinkIfEngaged");
        // A source that has to be off is off, unless it is on by default
        if source_is_off && always_on.contains(source) {
            continue;
        }
        // A condition that has to be off always counts as met. Some pipes are
        // only reached that way, for example while "pipe delays" are off.
        pallets.links.entry(dest).or_default().push(Link {
            source: (!source_is_off).then_some(source),
            condition: condition.filter(|_| !condition_is_off),
        });
    }
    for stop in stops.iter().filter(|stop| !is_noise_stop(&stop.name)) {
        if let Some(switch) = stop.controlling_switch.as_deref().filter(|s| !s.is_empty()) {
            let of_switch = pallets.stops.entry(switch).or_default();
            of_switch.push((&stop.id, &stop.division_id));
        }
    }
    for input in list("DivisionInput") {
        if let (Some(switch), Some(division), Some(note)) = (
            field(input, "SwitchID"),
            field(input, "DivisionID"),
            field_num::<u8>(input, "NormalMIDINoteNumber"),
        ) {
            pallets
                .keys
                .entry(switch)
                .or_default()
                .push((division, note));
        }
    }
    pallets.always_on = always_on;

    let mut search = pallets.search();
    let mut played = PlayedRanks::new();
    for pipe in pipes {
        let Some(pallet) = pipe.pallet_switch.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        for (stop, key) in search.find_players(pallet) {
            let of_stop = played.entry(stop).or_default();
            let notes = of_stop.entry(&pipe.rank_id).or_default();
            notes.push((key, pipe.midi_note));
        }
    }
    played
}

/// Turns the ranks that the switches lead to into links.
fn link_played_ranks(
    played: &PlayedRanks,
    stops: &[XmlStop],
    ranks: &HashMap<String, Rank>,
    plan: &PerspectivePlan,
) -> HashMap<String, Vec<StopRankLink>> {
    // Stops can borrow pipes, so a rank belongs to the division that plays most of it
    let mut home_of_rank: HashMap<&str, (usize, &str)> = HashMap::new();
    for stop in stops {
        for (rank, notes) in played.get(stop.id.as_str()).into_iter().flatten() {
            let home = home_of_rank.entry(rank).or_default();
            if notes.len() > home.0 {
                *home = (notes.len(), &stop.division_id);
            }
        }
    }

    let mut links_of_stop = HashMap::new();
    for stop in stops {
        let Some(of_stop) = played.get(stop.id.as_str()) else {
            continue;
        };
        let main_rank = stop.main_rank.as_deref().unwrap_or("");
        let mut rank_ids: Vec<&str> = of_stop.keys().copied().collect();
        rank_ids.retain(|id| ranks.contains_key(*id));
        // Ranks recorded with the tremulant are alternates, unless there is nothing else
        if rank_ids.iter().any(|id| !plan.tremmed_ranks.contains(*id)) {
            rank_ids.retain(|id| !plan.tremmed_ranks.contains(*id));
        }
        rank_ids.sort_by_key(|id| (*id != main_rank, numeric(id)));
        // Ranks of the same name and perspective are other recordings of the
        // same pipes, so they only fill in for keys that have none yet.
        let mut covered: HashMap<(Option<usize>, String), HashSet<u8>> = HashMap::new();
        let mut links = Vec::new();
        for id in rank_ids {
            let (perspective, name) = (plan.perspective_of(id), &ranks[id].name);
            let name = match perspective {
                Some(_) => rank_base_name(name),
                None => rank_full_name(name),
            };
            let recorded = (perspective, name);
            let covered = covered.entry(recorded).or_default();
            let mut notes = of_stop[id].clone();
            notes.retain(|(key, _)| !covered.contains(key));
            covered.extend(notes.iter().map(|(key, _)| *key));
            for of_key in split_by_key(&notes) {
                links.extend(links_to_rank(id, &of_key));
            }
        }
        for link in &mut links {
            let (_, division_id) = home_of_rank[link.rank_id.as_str()];
            link.alt = find_tremmed_rank(&link.rank_id, ranks, plan, division_id);
        }
        links_of_stop.insert(stop.id.clone(), links);
    }
    links_of_stop
}

/// One link for each run of keys that play the rank with the same offset.
fn links_to_rank(rank_id: &str, pipe_of_key: &BTreeMap<u8, u8>) -> Vec<StopRankLink> {
    let mut links: Vec<StopRankLink> = Vec::new();
    for (&key, &pipe) in pipe_of_key {
        let note_offset = pipe as i16 - key as i16;
        match links.last_mut() {
            Some(last)
                if last.note_offset == note_offset && last.first_note + last.key_count == key =>
            {
                last.key_count += 1;
            }
            _ => links.push(StopRankLink {
                note_offset,
                first_note: key,
                key_count: 1,
                ..StopRankLink::simple(rank_id)
            }),
        }
    }
    links
}

/// The rank of the same name and perspective that was recorded with the
/// tremulant running. One of the same division comes first.
fn find_tremmed_rank(
    rank_id: &str,
    ranks: &HashMap<String, Rank>,
    plan: &PerspectivePlan,
    division_id: &str,
) -> Option<AltRank> {
    let normal = ranks.get(rank_id)?;
    let base = rank_base_name(&normal.name);
    let tremmed = plan.tremmed_ranks.iter().filter_map(|id| ranks.get(id));
    let same = tremmed.filter(|rank| {
        rank.id_str != rank_id
            && plan.perspective_of(&rank.id_str) == plan.perspective_of(rank_id)
            && rank_base_name(&rank.name) == base
    });
    let words = rank_words_without_tremulant(&normal.name);
    // Another recording of the same pipes may have it for itself
    let is_taken = |tremmed: &&Rank| {
        let words_there = rank_words_without_tremulant(&tremmed.name);
        words_there != words
            && ranks.values().any(|rank| {
                !plan.tremmed_ranks.contains(&rank.id_str)
                    && rank.division_id == tremmed.division_id
                    && rank_words_without_tremulant(&rank.name) == words_there
            })
    };
    let best = same.filter(|rank| !is_taken(rank)).min_by_key(|rank| {
        // Without perspectives the rest of the name tells which ones belong together
        let other_name = rank_words_without_tremulant(&rank.name) != words;
        let other_division = rank.division_id != normal.division_id;
        (other_name, other_division, numeric(&rank.id_str))
    })?;
    Some(AltRank {
        rank_id: best.id_str.clone(),
        tremulant_id: format!("division:{}", division_id),
    })
}

/// Enclosure id -> index into `Organ::enclosures`.
fn list_enclosure_indices(extras: &HashMap<String, Vec<Fields>>) -> HashMap<&str, usize> {
    let enclosures = extras.get("Enclosure").into_iter().flatten();
    let ids = enclosures.filter_map(|e| field(e, "EnclosureID"));
    ids.enumerate().map(|(index, id)| (id, index)).collect()
}

/// What the swell box of an EnclosurePipe takes off the pipe in addition to the
/// level of the box. Usually that is more for the high frequencies.
fn read_swell_filter(enclosure_pipe: &Fields) -> SwellFilter {
    let number = |name: &str| field_num::<f32>(enclosure_pipe, name);
    let closed_db = number("FiltParamWhenClsd_ExtraAttnAtMinDb")
        .unwrap_or(6.0)
        .max(0.0);
    let max_hz = number("FiltParamWhenClsd_MaxFreqHz");
    let min_hz = number("FiltParamWhenClsd_MinFreqHz");
    match (max_hz, min_hz) {
        (Some(max_hz), Some(min_hz)) if max_hz > 0.0 && min_hz > max_hz => {
            SwellFilter::new(max_hz, min_hz, closed_db)
        }
        _ => SwellFilter::plain(closed_db),
    }
}

/// Builds manuals, divisions, couplers, tremulants, enclosures and
/// combinations from the high-level console objects. The low-level switch
/// graph is only followed to find what a combination controls.
fn build_console(
    organ: &mut Organ,
    extras: &HashMap<String, Vec<Fields>>,
    stop_meta: &HashMap<String, (String, Option<String>)>,
    division_names: &HashMap<String, String>,
    pipe_rank: &HashMap<String, String>,
    rank_levels: &HashMap<&str, &str>,
    pipes: PipeOutputs,
) {
    let list = |name: &str| extras.get(name).map(|v| v.as_slice()).unwrap_or(&[]);

    // --- Divisions (only those that have stops) ---
    let mut division_ids: Vec<&String> = division_names.keys().collect();
    division_ids.sort_by_key(|id| numeric(id));
    let mut division_index: HashMap<String, usize> = HashMap::new();
    for id in division_ids {
        let stop_indices: Vec<usize> = organ
            .stops
            .iter()
            .enumerate()
            .filter(|(_, s)| stop_meta.get(&s.id_str).is_some_and(|m| &m.0 == id))
            .map(|(i, _)| i)
            .collect();
        if stop_indices.is_empty() {
            continue;
        }
        division_index.insert(id.clone(), organ.divisions.len());
        organ.divisions.push(Division {
            id: id.clone(),
            name: division_names[id].clone(),
            stop_indices,
            tremulant_ids: Vec::new(),
        });
    }
    if organ.divisions.is_empty() {
        return;
    }

    // --- Tremulants ---
    let mut switch_tremulant: HashMap<String, String> = HashMap::new();
    let mut tremulant_ids: Vec<String> = Vec::new();
    for t in list("Tremulant") {
        let Some(id) = field(t, "TremulantID") else {
            continue;
        };
        let hz: f32 = field_num(t, "FrequencyWhenEngagedHz").unwrap_or(5.0);
        if let Some(switch) = field(t, "ControllingSwitchID") {
            switch_tremulant.insert(switch.to_string(), id.to_string());
        }
        tremulant_ids.push(id.to_string());
        organ.tremulants.insert(
            id.to_string(),
            Tremulant {
                name: field(t, "Name").unwrap_or("Tremulant").to_string(),
                id_str: id.to_string(),
                period: if hz > 0.0 { 1000.0 / hz } else { 200.0 },
                start_rate: field_num(t, "StartRatePercent").unwrap_or(30.0),
                stop_rate: field_num(t, "StopRatePercent").unwrap_or(30.0),
                amp_mod_depth: 8.0,
                switch_ids: field(t, "ControllingSwitchID")
                    .map(|s| vec![s.to_string()])
                    .unwrap_or_default(),
                rate_flutter: read_flutter(
                    field(t, "FrequencyRandomisation_RandomiseFrequency"),
                    field_num(t, "FrequencyRandomisation_MaxFreqFluctuationPct"),
                    field_num(t, "FrequencyRandomisation_PositiveAcceleratingCoeff"),
                    field_num(t, "FrequencyRandomisation_PositiveDampingCoeff"),
                    field_num(t, "FrequencyRandomisation_IndexGeneratingProbabilityFn"),
                ),
                depth_flutter: read_flutter(
                    field(t, "DepthRandomisation_RandomiseDepth"),
                    field_num(t, "DepthRandomisation_fMaxDepthFluctuationPct"),
                    field_num(t, "DepthRandomisation_PositiveAcceleratingCoeff"),
                    field_num(t, "DepthRandomisation_PositiveDampingCoeff"),
                    field_num(t, "DepthRandomisation_IndexGeneratingProbabilityFn"),
                ),
                ..Default::default()
            },
        );
    }
    tremulant_ids.sort_by_key(|id| numeric(id));

    // Ranks that a synthetic tremulant acts on (pipe -> waveform -> tremulant).
    let waveform_tremulant: HashMap<&str, &str> = list("TremulantWaveform")
        .iter()
        .filter_map(|w| Some((field(w, "TremulantWaveformID")?, field(w, "TremulantID")?)))
        .collect();
    for wp in list("TremulantWaveformPipe") {
        let (Some(pipe), Some(waveform)) = (field(wp, "PipeID"), field(wp, "TremulantWaveformID"))
        else {
            continue;
        };
        let (Some(rank_id), Some(tremulant)) = (pipe_rank.get(pipe), waveform_tremulant.get(waveform))
        else {
            continue;
        };
        if let Some(rank) = organ.ranks.get_mut(rank_id) {
            if rank.windchest_group_id.is_none() {
                let group_id = format!("T{}", tremulant);
                rank.windchest_group_id = Some(group_id.clone());
                organ
                    .windchest_groups
                    .entry(group_id.clone())
                    .or_insert_with(|| WindchestGroup {
                        name: format!("Tremulant {}", tremulant),
                        id_str: group_id,
                        tremulant_ids: vec![tremulant.to_string()],
                    });
            }
        }
    }

    // Recorded-tremulant ranks: which tremulant switches each of them in.
    // Explicit rows name a switch; name-matched ones only know their division,
    // and those divisions are paired with the tremulants in order.
    let mut alt_counts: HashMap<String, usize> = HashMap::new();
    for link in organ.stops.iter().flat_map(|s| s.links.iter()) {
        if let Some(division) = link
            .alt
            .as_ref()
            .and_then(|a| a.tremulant_id.strip_prefix("division:"))
        {
            *alt_counts.entry(division.to_string()).or_default() += 1;
        }
    }
    // A stop matched to the wrong rank by name can put a stray entry into a
    // division without tremulant, so only the divisions with the most
    // recorded-tremulant ranks are paired, one per tremulant.
    let mut alt_divisions: Vec<String> = alt_counts.keys().cloned().collect();
    alt_divisions.sort_by_key(|id| (std::cmp::Reverse(alt_counts[id]), numeric(id)));
    alt_divisions.truncate(tremulant_ids.len().max(1));
    alt_divisions.sort_by_key(|id| numeric(id));
    let division_tremulant = |division: &str| -> Option<String> {
        let position = alt_divisions.iter().position(|d| d == division)?;
        tremulant_ids.get(position).cloned()
    };
    for stop in &mut organ.stops {
        for link in &mut stop.links {
            let Some(alt) = &mut link.alt else { continue };
            let resolved = if let Some(switch) = alt.tremulant_id.strip_prefix("switch:") {
                switch_tremulant.get(switch).cloned()
            } else if let Some(division) = alt.tremulant_id.strip_prefix("division:") {
                division_tremulant(division)
            } else {
                Some(alt.tremulant_id.clone())
            };
            match resolved {
                Some(id) => alt.tremulant_id = id,
                None => link.alt = None,
            }
        }
    }
    // Tremulants shown with a division: those a good part of its stops
    // respond to (a single name-matched stray does not count).
    for division in &mut organ.divisions {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for &si in &division.stop_indices {
            let mut ids: Vec<String> = Vec::new();
            for link in organ.stops[si].effective_links() {
                if let Some(alt) = &link.alt {
                    ids.push(alt.tremulant_id.clone());
                }
                let group = organ
                    .ranks
                    .get(&link.rank_id)
                    .and_then(|r| r.windchest_group_id.as_ref())
                    .and_then(|id| organ.windchest_groups.get(id));
                if let Some(group) = group {
                    ids.extend(group.tremulant_ids.iter().cloned());
                }
            }
            ids.sort();
            ids.dedup();
            for id in ids {
                *counts.entry(id).or_default() += 1;
            }
        }
        let stop_count = division.stop_indices.len();
        let mut ids: Vec<String> = counts
            .into_iter()
            .filter(|(_, count)| count * 4 >= stop_count)
            .map(|(id, _)| id)
            .collect();
        ids.sort_by_key(|id| numeric(id));
        division.tremulant_ids = ids;
    }

    // --- Enclosures ---
    let enclosure_index = list_enclosure_indices(extras);
    for e in list("Enclosure") {
        let Some(id) = field(e, "EnclosureID") else {
            continue;
        };
        organ.enclosures.push(Enclosure {
            id: id.to_string(),
            name: field(e, "Name").unwrap_or("Enclosure").to_string(),
            min_level: 1.0,
            ..Default::default()
        });
    }
    let mut pipe_enclosures: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut closed_levels: HashMap<usize, f32> = HashMap::new();
    for ep in list("EnclosurePipe") {
        let (Some(pipe), Some(enclosure)) = (field(ep, "PipeID"), field(ep, "EnclosureID")) else {
            continue;
        };
        let (Some(rank_id), Some(&index)) = (pipe_rank.get(pipe), enclosure_index.get(enclosure))
        else {
            continue;
        };
        // The pipes of a rank are treated the same, like the last one listed
        let boxes = pipe_enclosures.entry(pipe).or_default();
        if !boxes.contains(&index) {
            boxes.push(index);
        }
        if let Some(rank) = organ.ranks.get_mut(rank_id) {
            rank.enclosures = boxes.as_slice().into();
        }
        let closed_db = field_num(ep, "FiltParamWhenClsd_OverallAttnDb")
            .filter(|db: &f32| db.is_finite())
            .unwrap_or(6.0);
        let level = 10f32.powf(-closed_db / 20.0).clamp(0.05, 1.0);
        let lowest = closed_levels.entry(index).or_insert(level);
        *lowest = lowest.min(level);
    }
    for (index, enclosure) in organ.enclosures.iter_mut().enumerate() {
        enclosure.min_level = closed_levels.get(&index).copied().unwrap_or(0.25);
    }

    // --- Manuals ---
    let mut keyboards: Vec<&Fields> = list("Keyboard").iter().collect();
    keyboards.sort_by_key(|k| numeric(field(k, "KeyboardID").unwrap_or("")));
    let mut manual_index: HashMap<String, usize> = HashMap::new();
    for k in keyboards {
        let Some(id) = field(k, "KeyboardID") else {
            continue;
        };
        let name = field(k, "Name").unwrap_or("Manual").to_string();
        let mut division_indices: Vec<usize> = Vec::new();
        let mut add_division = |division: Option<&str>| {
            if let Some(&index) = division.and_then(|d| division_index.get(d)) {
                if !division_indices.contains(&index) {
                    division_indices.push(index);
                }
            }
        };
        for hint in [
            "Hint_PrimaryAssociatedDivisionID",
            "Hint_SecondAssociatedDivisionID",
            "Hint_ThirdAssociatedDivisionID",
        ] {
            add_division(field(k, hint));
        }
        for action in list("KeyAction") {
            if field(action, "SourceKeyboardID") == Some(id)
                && field(action, "ConditionSwitchID").is_none()
            {
                add_division(field(action, "DestDivisionID"));
            }
        }
        if division_indices.is_empty() {
            continue; // a keyboard that plays nothing (e.g. a helper keyboard)
        }
        let key_count: u8 = field_num(k, "KeyGen_NumberOfKeys").unwrap_or(61);
        let code: u8 = field_num(k, "DefaultInputOutputKeyboardAsgnCode").unwrap_or(0);
        manual_index.insert(id.to_string(), organ.manuals.len());
        organ.manuals.push(Manual {
            id: id.to_string(),
            short_name: field(k, "ShortName").unwrap_or(&name).to_string(),
            is_pedal: name.to_lowercase().contains("ped"),
            is_added: false,
            name,
            first_midi_note: field_num(k, "KeyGen_MIDINoteNumberOfFirstKey").unwrap_or(36),
            key_count,
            division_indices,
            midi_channel_hint: (1..=16).contains(&code).then(|| code - 1),
        });
    }
    if organ.manuals.is_empty() {
        // No keyboard objects (e.g. the compact format): one manual per division.
        for (i, division) in organ.divisions.iter().enumerate() {
            let lower = division.name.to_lowercase();
            organ.manuals.push(Manual {
                id: division.id.clone(),
                name: division.name.clone(),
                short_name: division.name.clone(),
                is_pedal: lower.contains("ped"),
                is_added: false,
                first_midi_note: 36,
                key_count: 61,
                division_indices: vec![i],
                midi_channel_hint: None,
            });
        }
    }

    // --- Couplers (key actions with a condition switch) ---
    let mut switch_coupler: HashMap<String, usize> = HashMap::new();
    for action in list("KeyAction") {
        let Some(switch) = field(action, "ConditionSwitchID") else {
            continue;
        };
        let Some(&source) = field(action, "SourceKeyboardID").and_then(|k| manual_index.get(k))
        else {
            continue;
        };
        let dest_keyboard = field(action, "DestKeyboardID").and_then(|k| manual_index.get(k));
        let dest_division = match dest_keyboard {
            Some(&kb) => organ.manuals[kb].division_indices.first().copied(),
            None => field(action, "DestDivisionID")
                .and_then(|d| division_index.get(d))
                .copied(),
        };
        let Some(dest_division) = dest_division else {
            continue;
        };
        switch_coupler.insert(switch.to_string(), organ.couplers.len());
        organ.couplers.push(Coupler {
            id: switch.to_string(),
            name: field(action, "Name").unwrap_or("Coupler").to_string(),
            source_manual: source,
            dest_division,
            key_shift: field_num(action, "MIDINoteNumberIncrement").unwrap_or(0),
            first_note: field_num(action, "MIDINoteNumOfFirstSourceKey").unwrap_or(0),
            key_count: field_num::<u16>(action, "NumberOfKeys").unwrap_or(0).min(127) as u8,
            chain_manual: dest_keyboard.copied(),
            default_engaged: false,
            ..Default::default()
        });
    }

    // --- Switches between the knobs and what they turn on ---
    // Crescendo stages and internal helpers are not pistons.
    let is_piston = |c: &Fields| {
        let name = field(c, "Name").unwrap_or("");
        field(c, "ActivatingSwitchID").is_some()
            && field(c, "CombinationTypeCode") != Some("4")
            && !name.starts_with("__")
            && !name.to_lowercase().contains("crescendo")
    };
    // Those that the player stores registrations in. The others are recalled by
    // the switches of the console themselves.
    let captured: HashSet<&str> = list("Combination")
        .iter()
        .filter(|c| is_piston(c) && field(c, "AllowsCapture") == Some("Y"))
        .filter_map(|c| field(c, "CombinationID"))
        .collect();
    let stop_switches = organ.stops.iter().enumerate();
    let outputs = Outputs {
        stops: stop_switches
            .filter_map(|(i, s)| Some((i, stop_meta.get(&s.id_str)?.1.as_deref()?)))
            .collect(),
        couplers: switch_coupler.iter().map(|(s, i)| (*i, s.as_str())).collect(),
        tremulants: switch_tremulant
            .iter()
            .map(|(s, id)| (id.as_str(), s.as_str()))
            .collect(),
        enclosures: list("Enclosure")
            .iter()
            .filter_map(|e| {
                let index = enclosure_index.get(field(e, "EnclosureID")?)?;
                Some((field(e, "ShutterPositionContinuousControlID")?, *index))
            })
            .collect(),
        levels: rank_levels.iter().map(|(rank, control)| (*control, *rank)).collect(),
        pipes,
    };
    let network = build_switch_network(organ, extras, &outputs, &captured);
    for (division, note, switch) in network.iter().flat_map(|n| &n.keys) {
        if let Some(division) = division_index.get(division) {
            organ.key_switches.insert((*division, *note), *switch);
        }
    }

    // --- Combinations ---
    let mut switch_element: HashMap<String, ConsoleElement> = HashMap::new();
    for (i, stop) in organ.stops.iter().enumerate() {
        if let Some((_, Some(switch))) = stop_meta.get(&stop.id_str) {
            switch_element.insert(switch.clone(), ConsoleElement::Stop(i));
        }
    }
    for (switch, &i) in &switch_coupler {
        switch_element.insert(switch.clone(), ConsoleElement::Coupler(i));
    }
    for (switch, id) in &switch_tremulant {
        switch_element.insert(switch.clone(), ConsoleElement::Tremulant(id.clone()));
    }
    // The switch a combination drives is usually a few linkages away from
    // the switch that controls the stop, in either direction.
    let mut forward: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut backward: HashMap<&str, Vec<&str>> = HashMap::new();
    for l in list("SwitchLinkage") {
        if let (Some(src), Some(dst)) = (field(l, "SourceSwitchID"), field(l, "DestSwitchID")) {
            forward.entry(src).or_default().push(dst);
            backward.entry(dst).or_default().push(src);
        }
    }
    let resolve = |switch: &str| -> Option<ConsoleElement> {
        for graph in [&forward, &backward] {
            let mut frontier = vec![switch];
            let mut seen: HashSet<&str> = HashSet::from([switch]);
            for _ in 0..5 {
                if let Some(found) = frontier.iter().find_map(|s| switch_element.get(*s)) {
                    return Some(found.clone());
                }
                let mut next = Vec::new();
                for s in &frontier {
                    for n in graph.get(s).map(|v| v.as_slice()).unwrap_or(&[]) {
                        if seen.insert(n) {
                            next.push(*n);
                        }
                    }
                }
                if next.is_empty() || next.len() > 64 {
                    break;
                }
                frontier = next;
            }
        }
        None
    };
    let mut elements_by_combination: HashMap<&str, Vec<&Fields>> = HashMap::new();
    for e in list("CombinationElement") {
        if let Some(id) = field(e, "CombinationID") {
            elements_by_combination.entry(id).or_default().push(e);
        }
    }
    for c in list("Combination") {
        let (Some(id), Some(name)) = (field(c, "CombinationID"), field(c, "Name")) else {
            continue;
        };
        if !is_piston(c) || (network.is_some() && !captured.contains(id)) {
            continue;
        }
        let mut elements: Vec<(ConsoleElement, bool)> = Vec::new();
        for e in elements_by_combination.get(id).map(|v| v.as_slice()).unwrap_or(&[]) {
            let Some(element) = field(e, "ControlledSwitchID").and_then(&resolve) else {
                continue;
            };
            // What follows switches is stored as the state of its knob
            let knob = match &element {
                ConsoleElement::Stop(i) => organ.stops[*i].knob,
                ConsoleElement::Coupler(i) => organ.couplers[*i].knob,
                ConsoleElement::Tremulant(id) => organ.tremulants.get(id).and_then(|t| t.knob),
                ConsoleElement::Switch(_) => None,
            };
            let element = knob.map_or(element, ConsoleElement::Switch);
            let engaged = field(e, "InitialStoredStateIsEngaged") == Some("Y");
            if !elements.iter().any(|(el, _)| *el == element) {
                elements.push((element, engaged));
            }
        }
        if !elements.is_empty() {
            organ.combinations.push(Combination {
                id: id.to_string(),
                name: name.to_string(),
                kind: CombinationKind::General,
                elements,
            });
        }
    }

    // --- The stepper for registrations that Hauptwerk provides ---
    // A console can have buttons for it. If it has none, they are added.
    let general = list("_General").first();
    let template = general.and_then(|g| field(g, "SpecialObjects_RegistrationSeqTemplateCombinationID"));
    if template.is_some() && organ.has_console() {
        let own = |code: &str| {
            let has_code = |s: &&Fields| field(s, "DefaultInputOutputSwitchAsgnCode") == Some(code);
            let id = list("Switch").iter().find(has_code).and_then(|s| field(s, "SwitchID"))?;
            network.as_ref()?.switches.get(id).copied()
        };
        let mut button = |own: Option<usize>, id: &str, name: &str| {
            own.unwrap_or_else(|| {
                organ.switches.push(crate::organ_switches::Switch {
                    id: id.to_string(),
                    name: name.to_string(),
                    momentary: true,
                    ..Default::default()
                });
                organ.shared_switches.push(organ.switches.len() - 1);
                organ.switches.len() - 1
            })
        };
        organ.stepper = Some(Stepper {
            previous: button(own(STEPPER_PREVIOUS), "stepper previous", "Stepper previous"),
            next: button(own(STEPPER_NEXT), "stepper next", "Stepper next"),
        });
    }

    // --- Display pages of the graphical console ---
    let refs = DisplayRefs {
        extras,
        switch_element: &switch_element,
        network: network.as_ref(),
        manual_index: &manual_index,
        enclosure_index: enclosure_index
            .iter()
            .map(|(id, index)| (id.to_string(), *index))
            .collect(),
    };
    organ.console_graphics = build_display(organ, &refs);
}

/// Loads and parses a Hauptwerk (.Organ_Hauptwerk_xml) file.
pub fn load_hauptwerk(
    path: &Path,
    convert_to_16_bit: bool,
    pre_cache: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    perspectives: &PerspectiveSelection,
) -> Result<Organ> {
    load_hauptwerk_with_cache(
        path,
        || organ_cache::prepare_sample_folder(path),
        convert_to_16_bit,
        pre_cache,
        original_tuning,
        target_sample_rate,
        progress_tx,
        perspectives,
    )
}

fn organ_name_from_path(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .replace(".Organ_Hauptwerk_xml", "")
}

/// Parses a Hauptwerk definition. `prepare_cache` returns the folder for converted samples. It is
/// only called when the definition has been read, as it can replace the samples of another organ.
fn load_hauptwerk_with_cache(
    path: &Path,
    prepare_cache: impl FnOnce() -> Result<PathBuf>,
    convert_to_16_bit: bool,
    pre_cache: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    perspectives: &PerspectiveSelection,
) -> Result<Organ> {
    log::info!("Loading Hauptwerk organ from: {:?}", path);
    let organ_root_path = detect_hauptwerk_organ_root(path)?;

    let file = File::open(&path).with_context(|| format!("Failed to open {:?}", path))?;
    let mut reader = Reader::from_reader(BufReader::new(file));
    reader.config_mut().trim_text(false);
    reader.config_mut().expand_empty_elements = false;

    if let Some(tx) = progress_tx {
        let _ = tx.send((0.0, t!("gui.progress_parse_xml").to_string()));
    }

    let organ_name = organ_name_from_path(path);

    let mut organ = Organ {
        base_path: organ_root_path.to_path_buf(),
        name: organ_name.clone(),
        sample_cache: if pre_cache {
            Some(HashMap::new())
        } else {
            None
        },
        metadata_cache: if pre_cache {
            Some(HashMap::new())
        } else {
            None
        },
        ..Default::default()
    };

    let mut xml_stops = Vec::new();
    let mut xml_ranks = Vec::new();
    let mut xml_stop_ranks = Vec::new();
    let mut xml_pipes = Vec::new();
    let mut xml_layers = Vec::new();
    let mut xml_attack_samples = Vec::new();
    let mut xml_release_samples = Vec::new();
    let mut xml_samples = Vec::new();
    let mut xml_divisions = Vec::new();
    // Console objects, kept as plain field maps (verbose format only).
    let mut extras: HashMap<String, Vec<Fields>> = HashMap::new();
    let mut organ_defined_name = String::new();

    let mut buf = Vec::new();
    let mut current_object_type = String::new();

    fn deserialize_empty_item<T: for<'de> Deserialize<'de>>(
        empty_event: &BytesStart,
        tag_name: &[u8],
    ) -> Result<T> {
        let mut xml = String::from("<");
        let name_str = String::from_utf8_lossy(tag_name);
        xml.push_str(&name_str);
        for attr in empty_event.attributes() {
            let attr = attr?;
            xml.push(' ');
            xml.push_str(attr.key.as_ref());
            xml.push_str("=\"");
            xml.push_str(&attr.value);
            xml.push_str("\"");
        }
        xml.push_str("/>");
        parse_snippet(&xml).map_err(|e| anyhow::anyhow!("DeError: {} | XML: {}", e, xml))
    }

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name();
                let local = name.local_name();
                let tag_name = local.as_ref().as_bytes();

                match tag_name {
                    b"ObjectList" => {
                        if let Some(Ok(attr)) = e.attributes().find(|a| {
                            a.as_ref()
                                .map_or(false, |a| a.key.local_name().as_ref() == "ObjectType")
                        }) {
                            current_object_type = attr.value.to_string();
                        }
                    }
                    b"Stop" if current_object_type == "Stop" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(s) = parse_snippet(&raw) {
                                xml_stops.push(s);
                            }
                        }
                    }
                    b"Rank" if current_object_type == "Rank" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(r) = parse_snippet(&raw) {
                                xml_ranks.push(r);
                            }
                        }
                    }
                    b"StopRank" if current_object_type == "StopRank" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(sr) = parse_snippet(&raw) {
                                xml_stop_ranks.push(sr);
                            }
                        }
                    }
                    b"Pipe_SoundEngine01" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(p) = parse_snippet(&raw) {
                                xml_pipes.push(p);
                            }
                        }
                    }
                    b"Pipe_SoundEngine01_Layer" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(l) = parse_snippet(&raw) {
                                xml_layers.push(l);
                            }
                        }
                    }
                    b"Pipe_SoundEngine01_AttackSample" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(a) = parse_snippet(&raw) {
                                xml_attack_samples.push(a);
                            }
                        }
                    }
                    b"Pipe_SoundEngine01_ReleaseSample" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(r) = parse_snippet(&raw) {
                                xml_release_samples.push(r);
                            }
                        }
                    }
                    b"Sample" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            match parse_snippet::<XmlSample>(&raw) {
                                Ok(s) => xml_samples.push(s),
                                Err(e) => eprintln!("Sample Parse Err: {}", e),
                            }
                        }
                    }
                    b"Division" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(d) = parse_snippet(&raw) {
                                xml_divisions.push(d);
                            }
                        }
                    }
                    name
                        if current_object_type.as_bytes() == name
                            && CONSOLE_OBJECT_TYPES.contains(&current_object_type.as_str()) =>
                    {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            extras
                                .entry(current_object_type.clone())
                                .or_default()
                                .push(parse_fields(&raw));
                        }
                    }
                    b"General" | b"_General" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(g) = parse_snippet::<XmlGeneral>(&raw) {
                                if !g.name.is_empty() {
                                    organ_defined_name = g.name;
                                }
                            }
                            // Screen size and special objects of the console
                            extras
                                .entry("_General".to_string())
                                .or_default()
                                .push(parse_fields(&raw));
                        }
                    }
                    b"o" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(obj) = parse_snippet::<XmlV7Object>(&raw) {
                                match current_object_type.as_str() {
                                    "Stop" => xml_stops.push(XmlStop {
                                        id: obj.a.unwrap_or_default(),
                                        name: obj.b.unwrap_or_default(),
                                        division_id: obj.c.unwrap_or_default(),
                                        controlling_switch: None,
                                        main_rank: None,
                                    }),
                                    "Rank" => xml_ranks.push(XmlRank {
                                        id: obj.a.unwrap_or_default(),
                                        name: obj.b.unwrap_or_default(),
                                        division_id: "".to_string(),
                                    }),
                                    "StopRank" => {
                                        if let (Some(sid), Some(rid)) = (obj.a, obj.d) {
                                            xml_stop_ranks.push(XmlStopRank {
                                                stop_id: sid,
                                                rank_id: rid,
                                                ..Default::default()
                                            })
                                        }
                                    }
                                    "Pipe_SoundEngine01" => xml_pipes.push(XmlPipe {
                                        id: obj.a.unwrap_or_default(),
                                        rank_id: obj.b.unwrap_or_default(),
                                        midi_note: obj
                                            .d
                                            .as_deref()
                                            .unwrap_or("0")
                                            .parse()
                                            .unwrap_or(0),
                                        pallet_switch: None,
                                        ..Default::default()
                                    }),
                                    "Pipe_SoundEngine01_Layer" => xml_layers.push(XmlLayer {
                                        id: obj.a.unwrap_or_default(),
                                        pipe_id: obj.b.unwrap_or_default(),
                                        level_control: None,
                                        pitch_control: None,
                                        pitch_sensitivity: None,
                                        tone_control: None,
                                        wind_sounds_from: None,
                                        wind_pitch_percent: None,
                                        wind_pitch_cents: None,
                                        wind_pitch_depth: None,
                                        wind_tone_percent: None,
                                        wind_tone_db: None,
                                    }),
                                    "Pipe_SoundEngine01_AttackSample" => {
                                        xml_attack_samples.push(XmlAttackSample {
                                            layer_id: obj.b.unwrap_or_default(),
                                            sample_id: obj.c.unwrap_or_default(),
                                        })
                                    }
                                    "Pipe_SoundEngine01_ReleaseSample" => {
                                        xml_release_samples.push(XmlReleaseSample {
                                            layer_id: obj.b.unwrap_or_default(),
                                            sample_id: obj.c.unwrap_or_default(),
                                            latest_key_release_time_ms: -1,
                                            max_keypress_time_ms: -1,
                                        })
                                    }
                                    "Sample" => xml_samples.push(XmlSample {
                                        id: obj.a.unwrap_or_default(),
                                        installation_package_id: obj.b.unwrap_or_default(),
                                        path: obj.c.unwrap_or_default(),
                                        pitch_exact_sample_pitch: None,
                                        pitch_normal_midi_note_number: None,
                                        exact_pitch: None,
                                    }),
                                    "Division" => xml_divisions.push(XmlDivision {
                                        id: obj.a.unwrap_or_default(),
                                        name: obj.b.unwrap_or_default(),
                                    }),
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = e.name();
                let local = name.local_name();
                let tag_name = local.as_ref().as_bytes();

                match tag_name {
                    b"Stop" if current_object_type == "Stop" => {
                        if let Ok(s) = deserialize_empty_item::<XmlStop>(e, tag_name) {
                            xml_stops.push(s);
                        }
                    }
                    b"Rank" if current_object_type == "Rank" => {
                        if let Ok(r) = deserialize_empty_item::<XmlRank>(e, tag_name) {
                            xml_ranks.push(r);
                        }
                    }
                    b"StopRank" if current_object_type == "StopRank" => {
                        if let Ok(sr) = deserialize_empty_item::<XmlStopRank>(e, tag_name) {
                            xml_stop_ranks.push(sr);
                        }
                    }
                    b"Pipe_SoundEngine01" => {
                        if let Ok(p) = deserialize_empty_item::<XmlPipe>(e, tag_name) {
                            xml_pipes.push(p);
                        }
                    }
                    b"Pipe_SoundEngine01_Layer" => {
                        if let Ok(l) = deserialize_empty_item::<XmlLayer>(e, tag_name) {
                            xml_layers.push(l);
                        }
                    }
                    b"Pipe_SoundEngine01_AttackSample" => {
                        if let Ok(a) = deserialize_empty_item::<XmlAttackSample>(e, tag_name) {
                            xml_attack_samples.push(a);
                        }
                    }
                    b"Pipe_SoundEngine01_ReleaseSample" => {
                        if let Ok(r) = deserialize_empty_item::<XmlReleaseSample>(e, tag_name) {
                            xml_release_samples.push(r);
                        }
                    }
                    b"Sample" => {
                        if let Ok(s) = deserialize_empty_item::<XmlSample>(e, tag_name) {
                            xml_samples.push(s);
                        }
                    }
                    b"Division" => {
                        if let Ok(d) = deserialize_empty_item::<XmlDivision>(e, tag_name) {
                            xml_divisions.push(d);
                        }
                    }
                    b"o" => {
                        if let Ok(obj) = deserialize_empty_item::<XmlV7Object>(e, tag_name) {
                            match current_object_type.as_str() {
                                "Stop" => xml_stops.push(XmlStop {
                                    id: obj.a.unwrap_or_default(),
                                    name: obj.b.unwrap_or_default(),
                                    division_id: obj.c.unwrap_or_default(),
                                    controlling_switch: None,
                                    main_rank: None,
                                }),
                                "Rank" => xml_ranks.push(XmlRank {
                                    id: obj.a.unwrap_or_default(),
                                    name: obj.b.unwrap_or_default(),
                                    division_id: "".to_string(),
                                }),
                                "StopRank" => {
                                    if let (Some(sid), Some(rid)) = (obj.a, obj.d) {
                                        xml_stop_ranks.push(XmlStopRank {
                                            stop_id: sid,
                                            rank_id: rid,
                                            ..Default::default()
                                        })
                                    }
                                }
                                "Pipe_SoundEngine01" => xml_pipes.push(XmlPipe {
                                    id: obj.a.unwrap_or_default(),
                                    rank_id: obj.b.unwrap_or_default(),
                                    midi_note: obj.d.as_deref().unwrap_or("0").parse().unwrap_or(0),
                                    pallet_switch: None,
                                        ..Default::default()
                                }),
                                "Pipe_SoundEngine01_Layer" => xml_layers.push(XmlLayer {
                                    id: obj.a.unwrap_or_default(),
                                    pipe_id: obj.b.unwrap_or_default(),
                                    level_control: None,
                                        pitch_control: None,
                                        pitch_sensitivity: None,
                                        tone_control: None,
                                        wind_sounds_from: None,
                                        wind_pitch_percent: None,
                                        wind_pitch_cents: None,
                                        wind_pitch_depth: None,
                                        wind_tone_percent: None,
                                        wind_tone_db: None,
                                }),
                                "Pipe_SoundEngine01_AttackSample" => {
                                    xml_attack_samples.push(XmlAttackSample {
                                        layer_id: obj.b.unwrap_or_default(),
                                        sample_id: obj.c.unwrap_or_default(),
                                    })
                                }
                                "Pipe_SoundEngine01_ReleaseSample" => {
                                    xml_release_samples.push(XmlReleaseSample {
                                        layer_id: obj.b.unwrap_or_default(),
                                        sample_id: obj.c.unwrap_or_default(),
                                        latest_key_release_time_ms: -1,
                                        max_keypress_time_ms: -1,
                                    })
                                }
                                "Sample" => xml_samples.push(XmlSample {
                                    id: obj.a.unwrap_or_default(),
                                    installation_package_id: obj.b.unwrap_or_default(),
                                    path: obj.c.unwrap_or_default(),
                                    pitch_exact_sample_pitch: None,
                                    pitch_normal_midi_note_number: None,
                                    exact_pitch: None,
                                }),
                                "Division" => xml_divisions.push(XmlDivision {
                                    id: obj.a.unwrap_or_default(),
                                    name: obj.b.unwrap_or_default(),
                                }),
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(anyhow!("XML Parse Error: {}", e)),
            _ => {}
        }
        buf.clear();
    }

    println!(
        "Loaded: {} Stops, {} Ranks, {} StopRanks, {} Pipes",
        xml_stops.len(),
        xml_ranks.len(),
        xml_stop_ranks.len(),
        xml_pipes.len()
    );

    if xml_stops.is_empty() && xml_ranks.is_empty() {
        return Err(anyhow::anyhow!("No organ found in {:?}", path));
    }
    organ.cache_path = prepare_cache()?;

    if !organ_defined_name.is_empty() {
        organ.name = organ_defined_name;
    }

    // Build Division Map (ID -> Name)
    let mut division_name_map: HashMap<String, String> = HashMap::new();
    for div in xml_divisions {
        division_name_map.insert(div.id, div.name);
    }

    let get_division_prefix = |div_id: &str| -> String {
        if let Some(name) = division_name_map.get(div_id) {
            let n = name.to_lowercase();
            if n.contains("pedal") || n.contains("pédale") || n.contains("pedale") {
                return "P".to_string();
            }
            if n.contains("hauptwerk") || n.contains("great") {
                return "HW".to_string();
            }
            if n.contains("grand orgue")
                || n.contains("grand'orgue")
                || n.contains("grand organo")
                || n.contains("grand'organo")
                || n.contains("grande organo")
                || n.contains("grand'organo")
            {
                return "GO".to_string();
            }
            if n.contains("schwell") || n.contains("swell") || n.contains("récit") || n.contains("recit") {
                return "SW".to_string();
            }
            if n.contains("positivo tergale") {
                return "PT".to_string();
            }
            if n.contains("positiv") || n.contains("positif") || n.contains("positivo") || n.contains("choir") {
                return "Pos".to_string();
            }
            if n.contains("brust") {
                return "BW".to_string();
            }
            if n.contains("ober") {
                return "OW".to_string();
            }
            if n.contains("solo") {
                return "So".to_string();
            }
            return name.chars().take(3).collect::<String>();
        }
        "".to_string()
    };

    let mut stop_to_ranks_map: HashMap<String, Vec<String>> = HashMap::new();
    let mut stop_rank_rows: HashMap<String, Vec<XmlStopRank>> = HashMap::new();
    for sr in xml_stop_ranks {
        stop_to_ranks_map
            .entry(sr.stop_id.clone())
            .or_default()
            .push(sr.rank_id.clone());
        stop_rank_rows.entry(sr.stop_id.clone()).or_default().push(sr);
    }

    let mut ranks_map: HashMap<String, Rank> = HashMap::new();
    for xr in xml_ranks {
        ranks_map.insert(
            xr.id.clone(),
            Rank {
                name: xr.name,
                id_str: xr.id,
                division_id: xr.division_id,
                pipe_count: 0,
                pipes: HashMap::new(),
                first_midi_note: 0,
                gain_db: 0.0,
                tracker_delay_ms: 0,
                windchest_group_id: None,
                is_percussive: false,
                perspective: None,
                enclosures: Arc::default(),
                length: None,
                probes: Arc::default(),
            },
        );
    }

    // Ranks that have pipes in the definition, whether or not their samples
    // get loaded. Matching stops to ranks must not depend on what is loaded.
    let ranks_with_pipes: HashSet<&str> = xml_pipes.iter().map(|p| p.rank_id.as_str()).collect();

    // Sort the ranks into perspectives, so that samples of perspectives the
    // user has not enabled are neither converted nor loaded.
    let played_ranks = if stop_to_ranks_map.is_empty() {
        trace_ranks(&xml_stops, &xml_pipes, &extras)
    } else {
        HashMap::new()
    };
    let ranks_of_stops: Vec<Vec<&str>> = if !stop_to_ranks_map.is_empty() {
        let ranks = stop_to_ranks_map.values();
        ranks
            .map(|ids| ids.iter().map(String::as_str).collect())
            .collect()
    } else if !played_ranks.is_empty() {
        played_ranks
            .values()
            .map(|ranks| ranks.keys().copied().collect())
            .collect()
    } else {
        // See `sibling_links`
        let mut same_name: HashMap<String, Vec<&str>> = HashMap::new();
        for rank in ranks_map.values() {
            same_name
                .entry(rank_base_name(&rank.name))
                .or_default()
                .push(&rank.id_str);
        }
        same_name.into_values().collect()
    };
    let rank_of_pipe: HashMap<&str, &str> = xml_pipes
        .iter()
        .map(|p| (p.id.as_str(), p.rank_id.as_str()))
        .collect();
    let levels = xml_layers.iter().filter_map(|layer| {
        let control = layer.level_control.as_deref().filter(|c| !c.is_empty())?;
        Some((*rank_of_pipe.get(layer.pipe_id.as_str())?, control))
    });
    let plan = PerspectivePlan::new(
        ranks_map
            .values()
            .map(|r| (r.id_str.as_str(), r.name.as_str())),
        &VolumeSliders::new(&extras, levels),
        &ranks_of_stops,
        perspectives,
    );
    for rank in ranks_map.values_mut() {
        rank.perspective = plan.perspective_of(&rank.id_str);
    }

    let pipe_map: HashMap<String, &XmlPipe> = xml_pipes.iter().map(|p| (p.id.clone(), p)).collect();
    let sample_map: HashMap<String, &XmlSample> = xml_samples
        .iter()
        .filter(|s| !s.path.is_empty())
        .map(|s| (s.id.clone(), s))
        .collect();
    let attack_map: HashMap<String, &XmlAttackSample> = xml_attack_samples
        .iter()
        .map(|a| (a.layer_id.clone(), a))
        .collect();
    let mut release_map: HashMap<String, Vec<&XmlReleaseSample>> = HashMap::new();
    for rel in &xml_release_samples {
        release_map
            .entry(rel.layer_id.clone())
            .or_default()
            .push(rel);
    }

    // The A that the organ is tuned to
    let tempered_base_hz = extras
        .get("_General")
        .and_then(|g| g.first())
        .and_then(|g| field_num::<f32>(g, "AudioEngine_BasePitchHz"))
        .filter(|hz| (300.0..600.0).contains(hz))
        .unwrap_or(440.0);
    let mut conversion_tasks: HashSet<ConversionTask> = HashSet::new();
    let mut seen_pipes: HashSet<(String, u8)> = HashSet::new();

    for layer in &xml_layers {
        let Some(pipe_info) = pipe_map.get(&layer.pipe_id) else {
            continue;
        };
        if !ranks_map.contains_key(&pipe_info.rank_id) || !plan.is_loaded(&pipe_info.rank_id) {
            continue;
        }

        if seen_pipes.contains(&(pipe_info.rank_id.clone(), pipe_info.midi_note)) {
            continue;
        }
        seen_pipes.insert((pipe_info.rank_id.clone(), pipe_info.midi_note));

        let Some(attack_link) = attack_map.get(&layer.id) else {
            continue;
        };
        let Some(attack_sample_info) = sample_map.get(&attack_link.sample_id) else {
            continue;
        };

        let target_midi_note = pipe_info.midi_note as f32;
        let original_midi_note = if let Some(pitch_hz) = attack_sample_info.pitch_exact_sample_pitch
        {
            if pitch_hz > 0.0 {
                12.0 * (pitch_hz / 440.0).log2() + 69.0
            } else {
                target_midi_note
            }
        } else if let Some(midi_note) = attack_sample_info.pitch_normal_midi_note_number {
            midi_note as f32
        } else {
            Organ::try_infer_midi_note_from_filename(&attack_sample_info.path)
                .unwrap_or(target_midi_note)
        };
        let tuning = (target_midi_note - original_midi_note) * 100.0;

        let path_str = format!(
            "OrganInstallationPackages/{:0>6}/{}",
            attack_sample_info.installation_package_id,
            attack_sample_info.path.replace('\\', "/")
        );
        conversion_tasks.insert(ConversionTask {
            relative_path: PathBuf::from(path_str),
            tuning_cents_int: (tuning * 100.0) as i32,
            to_16bit: convert_to_16_bit,
        });

        if let Some(xml_release_links) = release_map.get(&layer.id) {
            for release_link in xml_release_links {
                if let Some(rs) = sample_map.get(&release_link.sample_id) {
                    let path_str = format!(
                        "OrganInstallationPackages/{:0>6}/{}",
                        rs.installation_package_id,
                        rs.path.replace('\\', "/")
                    );
                    conversion_tasks.insert(ConversionTask {
                        relative_path: PathBuf::from(path_str),
                        tuning_cents_int: (tuning * 100.0) as i32,
                        to_16bit: convert_to_16_bit,
                    });
                }
            }
        }
    }

    Organ::process_tasks_parallel(
        &organ.base_path,
        &organ.cache_path,
        conversion_tasks,
        target_sample_rate,
        progress_tx,
    )?;

    if let Some(tx) = progress_tx {
        let _ = tx.send((1.0, t!("gui.progress_assemble_organ").to_string()));
    }

    let enclosure_index = list_enclosure_indices(&extras);
    let mut swell_filters: HashMap<&str, Vec<(usize, SwellFilter)>> = HashMap::new();
    for ep in extras.get("EnclosurePipe").into_iter().flatten() {
        let (Some(pipe), Some(enclosure)) = (field(ep, "PipeID"), field(ep, "EnclosureID")) else {
            continue;
        };
        if let Some(&index) = enclosure_index.get(enclosure) {
            let boxes = swell_filters.entry(pipe).or_default();
            boxes.retain(|(other, _)| *other != index);
            boxes.push((index, read_swell_filter(ep)));
        }
    }

    for layer in &xml_layers {
        let Some(pipe_info) = pipe_map.get(&layer.pipe_id) else {
            log::warn!(
                "Layer {} references non-existent PipeID {}",
                layer.id,
                layer.pipe_id
            );
            continue;
        };

        let Some(rank) = ranks_map.get_mut(&pipe_info.rank_id) else {
            log::debug!(
                "Pipe {} references non-existent RankID {}",
                pipe_info.id,
                pipe_info.rank_id
            );
            continue;
        };
        if rank.length.is_none() {
            rank.length = pipe_info.harmonic.as_deref().and_then(parse_length);
        }

        if rank.pipes.contains_key(&pipe_info.midi_note) || !plan.is_loaded(&pipe_info.rank_id) {
            continue;
        }

        let Some(attack_link) = attack_map.get(&layer.id) else {
            log::warn!("Layer {} has no attack sample link.", layer.id);
            continue;
        };

        let Some(attack_sample_info) = sample_map.get(&attack_link.sample_id) else {
            log::warn!(
                "Layer {} references non-existent SampleID {}",
                layer.id,
                attack_link.sample_id
            );
            continue;
        };

        let target_midi_note = pipe_info.midi_note as f32;

        let original_midi_note = if let Some(pitch_hz) = attack_sample_info.pitch_exact_sample_pitch
        {
            if pitch_hz > 0.0 {
                12.0 * (pitch_hz / 440.0).log2() + 69.0
            } else {
                target_midi_note
            }
        } else if let Some(midi_note) = attack_sample_info.pitch_normal_midi_note_number {
            midi_note as f32
        } else {
            if let Some(inferred_note) =
                Organ::try_infer_midi_note_from_filename(&attack_sample_info.path)
            {
                inferred_note
            } else {
                target_midi_note
            }
        };

        let final_pitch_tuning_cents = (target_midi_note - original_midi_note) * 100.0;
        // Unless the organ is to keep the tuning that it was recorded with,
        // each pipe is tuned to equal temperament while it sounds. That needs
        // the frequency of its sample, which was moved by whole notes above.
        let sample_hz = opt_num::<f32>(&attack_sample_info.exact_pitch).filter(|hz| *hz > 0.0);
        let detune = match sample_hz {
            Some(sample_hz) if !original_tuning => {
                let played_hz = sample_hz * 2f32.powf(final_pitch_tuning_cents / 1200.0);
                pipe_info.tempering(played_hz, tempered_base_hz)
            }
            _ => None,
        };

        let attack_path_str = format!(
            "OrganInstallationPackages/{:0>6}/{}",
            attack_sample_info.installation_package_id,
            attack_sample_info.path.replace('\\', "/")
        );
        let attack_sample_path_relative = PathBuf::from(&attack_path_str);

        let final_attack_path = match wav_converter::process_sample_file(
            &attack_sample_path_relative,
            &organ.base_path,
            &organ.cache_path,
            final_pitch_tuning_cents,
            convert_to_16_bit,
            target_sample_rate,
        ) {
            Ok(path) => path,
            Err(e) => {
                log::warn!(
                    "Skipping Pipe (LayerID {}) due to sample error: {:?} - {}",
                    layer.id,
                    attack_sample_path_relative,
                    e
                );
                continue;
            }
        };

        let mut releases = Vec::new();
        if let Some(xml_release_links) = release_map.get(&layer.id) {
            for release_link in xml_release_links {
                if let Some(release_sample_info) = sample_map.get(&release_link.sample_id) {
                    let rel_path_str = format!(
                        "OrganInstallationPackages/{:0>6}/{}",
                        release_sample_info.installation_package_id,
                        release_sample_info.path.replace('\\', "/")
                    );
                    let rel_path_buf = PathBuf::from(&rel_path_str);

                    let is_self_reference = release_sample_info.path == attack_sample_info.path
                        && release_sample_info.installation_package_id
                            == attack_sample_info.installation_package_id;

                    if is_self_reference {
                        if let Ok(Some(extracted_path)) = wav_converter::try_extract_release_sample(
                            &rel_path_buf,
                            &organ.base_path,
                            &organ.cache_path,
                            final_pitch_tuning_cents,
                            convert_to_16_bit,
                            target_sample_rate,
                        ) {
                            releases.push(ReleaseSample {
                                path: extracted_path,
                                max_key_press_time_ms: release_link.max_key_press_time_ms(),
                                preloaded_bytes: None,
                            });
                        }
                    } else {
                        match wav_converter::process_sample_file(
                            &rel_path_buf,
                            &organ.base_path,
                            &organ.cache_path,
                            final_pitch_tuning_cents,
                            convert_to_16_bit,
                            target_sample_rate,
                        ) {
                            Ok(final_rel_path) => {
                                releases.push(ReleaseSample {
                                    path: final_rel_path,
                                    max_key_press_time_ms: release_link.max_key_press_time_ms(),
                                    preloaded_bytes: None,
                                });
                            }
                            Err(e) => {
                                log::warn!(
                                    "Skipping release sample for LayerID {} due to error: {} - {}",
                                    layer.id,
                                    rel_path_str,
                                    e
                                );
                            }
                        }
                    }
                }
            }
        }
        releases.sort_by_key(|r| {
            if r.max_key_press_time_ms == -1 {
                i64::MAX
            } else {
                r.max_key_press_time_ms
            }
        });

        if releases.is_empty() {
            if let Ok(Some(extracted_path)) = wav_converter::try_extract_release_sample(
                &attack_sample_path_relative,
                &organ.base_path,
                &organ.cache_path,
                final_pitch_tuning_cents,
                convert_to_16_bit,
                target_sample_rate,
            ) {
                releases.push(ReleaseSample {
                    path: extracted_path,
                    max_key_press_time_ms: -1,
                    preloaded_bytes: None,
                });
            }
        }

        rank.pipes.insert(
            pipe_info.midi_note,
            Pipe {
                attack_sample_path: final_attack_path,
                gain_db: 0.0,
                pitch_tuning_cents: 0.0,
                swell_filters: swell_filters
                    .get(pipe_info.id.as_str())
                    .map(|boxes| boxes.as_slice().into())
                    .unwrap_or_default(),
                voicing: crate::organ::PipeVoicing {
                    detune: detune.unwrap_or(0.0),
                    tempered_note: detune.map(|_| pipe_info.midi_note),
                    ..Default::default()
                },
                releases,
                preloaded_bytes: None,
            },
        );
    }

    for rank in ranks_map.values_mut() {
        rank.pipe_count = rank.pipes.len();
        if let Some(first_key) = rank.pipes.keys().next() {
            rank.first_midi_note = *first_key;
        }
    }

    let mut stops_filtered = 0;
    let mut stops_map: HashMap<String, Stop> = HashMap::new();

    let tokenize = |s: &str| -> (Vec<String>, Vec<String>) {
        let mut words = Vec::new();
        let mut pitches = Vec::new();
        for part in s.split(|c: char| !c.is_alphanumeric() && c != '/' && c != '.') {
            let clean = part.trim().to_lowercase();
            if clean.is_empty() {
                continue;
            }
            let is_pitch = clean.chars().any(|c| c.is_digit(10))
                && (clean.contains('\'') || clean.len() < 5 || clean.contains('/'));
            if is_pitch {
                pitches.push(clean);
            } else {
                words.push(clean);
            }
        }
        (words, pitches)
    };

    let parse_id = |id: &str| -> i32 {
        id.chars()
            .filter(|c| c.is_digit(10))
            .collect::<String>()
            .parse()
            .unwrap_or(999999)
    };

    // A stop can still be silent then, but nothing has to be guessed.
    let traced_links = link_played_ranks(&played_ranks, &xml_stops, &ranks_map, &plan);
    let is_traced = !traced_links.is_empty();

    // Per stop id: (division id, controlling switch id), for the console model.
    let mut stop_meta: HashMap<String, (String, Option<String>)> = HashMap::new();

    for xs in xml_stops {
        if is_noise_stop(&xs.name) {
            stops_filtered += 1;
            continue;
        }
        stop_meta.insert(
            xs.id.clone(),
            (
                xs.division_id.clone(),
                xs.controlling_switch.clone().filter(|s| !s.is_empty()),
            ),
        );

        let mut rank_ids = stop_to_ranks_map.get(&xs.id).cloned().unwrap_or_default();
        let mut linkage_method = "Explicit".to_string();

        if is_traced {
            let links = traced_links
                .get(&xs.id)
                .map(Vec::as_slice)
                .unwrap_or_default();
            // Each of its pipes once
            let of_links = links.iter().filter_map(|l| plan.perspective_of(&l.rank_id));
            let first = of_links.min();
            let other = |id: &str| plan.perspective_of(id).filter(|p| Some(*p) != first);
            for link in links {
                if other(&link.rank_id).is_none() && !rank_ids.contains(&link.rank_id) {
                    rank_ids.push(link.rank_id.clone());
                }
            }
            linkage_method = "Switches".to_string();
        } else if rank_ids.is_empty() && ranks_map.contains_key(&xs.id) {
            rank_ids.push(xs.id.clone());
            linkage_method = "ID Match".to_string();
        }

        let has_pipes = rank_ids.iter().any(|rid| {
            ranks_with_pipes.contains(rid.as_str())
        });

        if !is_traced && (rank_ids.is_empty() || !has_pipes) {
            let (stop_words, stop_pitches) = tokenize(&xs.name);
            let stop_id_num = parse_id(&xs.id);

            let mut best_score = 0;
            let mut best_id_match = String::new();
            let mut min_distance = i32::MAX;

            for rank in ranks_map.values() {
                if !ranks_with_pipes.contains(rank.id_str.as_str()) {
                    continue;
                }

                if !xs.division_id.is_empty() && !rank.division_id.is_empty() {
                    if xs.division_id != rank.division_id {
                        continue;
                    }
                }

                let (rank_words, rank_pitches) = tokenize(&rank.name);

                let pitch_mismatch = stop_pitches.iter().any(|sp| !rank_pitches.contains(sp));
                if !stop_pitches.is_empty() && pitch_mismatch {
                    continue;
                }

                let mut score = 0;

                if !xs.division_id.is_empty() && xs.division_id == rank.division_id {
                    score += 50;
                }

                for sw in &stop_words {
                    if rank_words.contains(sw) {
                        score += 2;
                        if sw.len() <= 2 {
                            score += 10;
                        }
                    }
                }

                if xs.name.to_lowercase() == rank.name.to_lowercase() {
                    score += 20;
                }
                if rank.name.contains(&xs.id) {
                    score += 5;
                }

                if score > 0 {
                    let rank_id_num = parse_id(&rank.id_str);
                    let distance = (stop_id_num - rank_id_num).abs();

                    if score > best_score {
                        best_score = score;
                        best_id_match = rank.id_str.clone();
                        min_distance = distance;
                    } else if score == best_score {
                        if distance < min_distance {
                            best_id_match = rank.id_str.clone();
                            min_distance = distance;
                        }
                    }
                }
            }

            if !best_id_match.is_empty() {
                rank_ids = vec![best_id_match];
                linkage_method = format!("Smart Score (Best: {})", best_score);
            }
        }

        let final_has_pipes = rank_ids.iter().any(|rid| {
            ranks_map
                .get(rid)
                .map(|r| !r.pipes.is_empty())
                .unwrap_or(false)
        });

        let prefix = get_division_prefix(&xs.division_id);
        let mut final_name = xs.name.clone();

        if !prefix.is_empty() {
            let name_lower = final_name.to_lowercase();
            let prefix_lower = prefix.to_lowercase();

            if !name_lower.starts_with(&prefix_lower) {
                final_name = format!("{} {}", prefix, final_name);
            }
        }

        if !final_has_pipes {
            log::warn!(
                "-> WARNING: Stop '{}' (ID: {}, Div: {}) is Silent. (Method: {})",
                final_name,
                xs.id,
                xs.division_id,
                linkage_method
            );
        } else {
            log::info!(
                "-> SUCCESS: Stop '{}' (Div: {}) linked via [{}] to {} rank(s).",
                final_name,
                xs.division_id,
                linkage_method,
                rank_ids.len()
            );
        }

        let links = match stop_rank_rows.get(&xs.id) {
            Some(rows) => explicit_links(rows),
            None if is_traced => traced_links.get(&xs.id).cloned().unwrap_or_default(),
            None => sibling_links(&rank_ids, &ranks_map, &plan, &xs.division_id),
        };

        stops_map.insert(
            xs.id.clone(),
            Stop {
                name: final_name,
                id_str: xs.id,
                rank_ids,
                division_id: prefix,
                links,
                ..Default::default()
            },
        );
    }
    log::info!("--- Filtered {} stops ---", stops_filtered);

    let mut stops: Vec<Stop> = stops_map.into_values().collect();
    stops.sort_by_key(|s| s.id_str.parse::<u32>().unwrap_or(0));

    organ.stops = stops;
    organ.ranks = ranks_map;
    organ.perspectives = plan.perspectives;

    let pipe_rank: HashMap<String, String> = xml_pipes
        .iter()
        .map(|p| (p.id.clone(), p.rank_id.clone()))
        .collect();
    // The control that sets the level of most pipes of a rank
    let mut level_counts: HashMap<(&str, &str), usize> = HashMap::new();
    for layer in &xml_layers {
        let control = layer.level_control.as_deref().filter(|c| !c.is_empty());
        if let (Some(control), Some(rank)) = (control, pipe_rank.get(&layer.pipe_id)) {
            *level_counts.entry((rank, control)).or_default() += 1;
        }
    }
    let mut level_controls: Vec<((&str, &str), usize)> = level_counts.into_iter().collect();
    level_controls.sort_by_key(|((rank, control), count)| (*rank, *count, numeric(control)));
    let rank_levels: HashMap<&str, &str> = level_controls.iter().map(|(pair, _)| *pair).collect();

    // What is set for each pipe on its own
    let general = extras.get("_General").and_then(|g| g.first());
    let base_hz = general.and_then(|g| field_num::<f32>(g, "AudioEngine_BasePitchHz"));
    let base_hz = base_hz.filter(|hz| *hz > 0.0).unwrap_or(440.0);
    let pipe_by_id: HashMap<&str, &XmlPipe> = xml_pipes.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut pipe_outputs = PipeOutputs::default();
    for pipe in &xml_pipes {
        if let Some(pallet) = pipe.pallet_switch.as_deref().filter(|s| !s.is_empty()) {
            let of_pipe = (pipe.rank_id.as_str(), pipe.midi_note, pallet);
            pipe_outputs.pallets.push(of_pipe);
        }
    }
    for layer in &xml_layers {
        let Some(pipe) = pipe_by_id.get(layer.pipe_id.as_str()) else {
            continue;
        };
        let hz = pipe.frequency(base_hz);
        let sensitivity = opt_num::<f32>(&layer.pitch_sensitivity).filter(|s| s.is_finite());
        if let (Some(control), Some(sensitivity)) = (control_id(&layer.pitch_control), sensitivity) {
            if sensitivity != 0.0 {
                let of_pipe = (pipe.rank_id.as_str(), pipe.midi_note, control, sensitivity / hz);
                pipe_outputs.pitches.push(of_pipe);
            }
        }
        let flow = opt_num::<f32>(&pipe.wind_flow).filter(|f| *f > 0.0);
        let reference = opt_num::<f32>(&pipe.wind_reference).filter(|r| *r > 0.0);
        if let (Some(compartment), Some(flow), Some(reference)) =
            (control_id(&pipe.wind_compartment), flow, reference)
        {
            let depth = opt_num::<f32>(&layer.wind_pitch_depth).unwrap_or(100.0) / 100.0;
            let cents = XmlLayer::per_missing_percent(&layer.wind_pitch_percent, &layer.wind_pitch_cents);
            let wind = crate::wind::PipeWind {
                compartment: 0,
                flow,
                reference: reference * crate::wind::PASCAL_PER_INCH,
                rest: 0.0,
                sounds_from: opt_num::<f32>(&layer.wind_sounds_from).unwrap_or(0.0).clamp(0.0, 99.0),
                cents_per_percent: cents * depth,
                tone_db_per_percent: XmlLayer::per_missing_percent(
                    &layer.wind_tone_percent,
                    &layer.wind_tone_db,
                ),
                overtones_from: hz * 2.0,
                initial_flow: if pipe.key_responds.as_deref() == Some("Y") {
                    opt_num::<f32>(&pipe.key_initial_flow).map_or(1.0, |p| p / 100.0)
                } else {
                    1.0
                },
                slow_key_ms: opt_num(&pipe.key_slow_ms).unwrap_or(0.0),
                fast_key_ms: opt_num(&pipe.key_fast_ms).unwrap_or(0.0),
                flutter: read_flutter(
                    pipe.flow_wavers.as_deref(),
                    opt_num(&pipe.flow_max),
                    opt_num(&pipe.flow_pull),
                    opt_num(&pipe.flow_damping),
                    opt_num(&pipe.flow_index),
                ),
                tremulant_flutter: read_flutter(
                    pipe.tremulant_wavers.as_deref(),
                    opt_num(&pipe.tremulant_max),
                    opt_num(&pipe.tremulant_pull),
                    opt_num(&pipe.tremulant_damping),
                    opt_num(&pipe.tremulant_index),
                ),
            };
            pipe_outputs.winds.push((pipe.rank_id.as_str(), pipe.midi_note, compartment, wind));
        }
        if let Some(control) = control_id(&layer.tone_control) {
            // It acts on the third harmonic and those above it
            let of_pipe = (pipe.rank_id.as_str(), pipe.midi_note, control, hz * 2.0);
            pipe_outputs.tones.push(of_pipe);
        }
    }
    build_console(
        &mut organ,
        &extras,
        &stop_meta,
        &division_name_map,
        &pipe_rank,
        &rank_levels,
        pipe_outputs,
    );
    for perspective in &mut organ.perspectives {
        let id = format!("control {}", perspective.id);
        perspective.enclosure = organ.enclosures.iter().position(|e| e.id == id);
    }

    log::debug!(
        "Final maps: {} stops, {} ranks.",
        organ.stops.len(),
        organ.ranks.len()
    );
    Ok(organ)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    const VERBOSE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Hauptwerk FileFormat="Organ" FileFormatVersion="4.0">
<ObjectList ObjectType="_General"><_General><Identification_Name>Synthetic HW</Identification_Name></_General></ObjectList>
<ObjectList ObjectType="Division">
<Division><DivisionID>1</DivisionID><Name>Pedal</Name></Division>
<Division><DivisionID>2</DivisionID><Name>Hauptwerk</Name></Division>
</ObjectList>
<ObjectList ObjectType="Stop">
<Stop><StopID>1</StopID><Name>Subbass 16'</Name><DivisionID>1</DivisionID></Stop>
<Stop><StopID>2</StopID><Name>Principal 8'</Name><DivisionID>2</DivisionID></Stop>
<Stop><StopID>3</StopID><Name>Key action noise</Name><DivisionID>2</DivisionID></Stop>
</ObjectList>
<ObjectList ObjectType="Rank">
<Rank><RankID>1</RankID><Name>Subbass 16'</Name></Rank>
<Rank><RankID>2</RankID><Name>Principal 8' (front)</Name></Rank>
<Rank><RankID>3</RankID><Name>Principal 8' (rear)</Name></Rank>
</ObjectList>
<ObjectList ObjectType="StopRank">
<StopRank><StopID>1</StopID><RankID>1</RankID></StopRank>
<StopRank><StopID>2</StopID><RankID>3</RankID></StopRank>
<StopRank><StopID>2</StopID><RankID>2</RankID></StopRank>
</ObjectList>
<ObjectList ObjectType="Pipe_SoundEngine01">
<Pipe_SoundEngine01><PipeID>101</PipeID><RankID>1</RankID><NormalMIDINoteNumber>36</NormalMIDINoteNumber></Pipe_SoundEngine01>
<Pipe_SoundEngine01><PipeID>102</PipeID><RankID>1</RankID><NormalMIDINoteNumber>37</NormalMIDINoteNumber></Pipe_SoundEngine01>
<Pipe_SoundEngine01><PipeID>201</PipeID><RankID>2</RankID><NormalMIDINoteNumber>60</NormalMIDINoteNumber></Pipe_SoundEngine01>
<Pipe_SoundEngine01><PipeID>301</PipeID><RankID>3</RankID><NormalMIDINoteNumber>60</NormalMIDINoteNumber></Pipe_SoundEngine01>
</ObjectList>
<ObjectList ObjectType="Pipe_SoundEngine01_Layer">
<Pipe_SoundEngine01_Layer><LayerID>101</LayerID><PipeID>101</PipeID></Pipe_SoundEngine01_Layer>
<Pipe_SoundEngine01_Layer><LayerID>102</LayerID><PipeID>102</PipeID></Pipe_SoundEngine01_Layer>
<Pipe_SoundEngine01_Layer><LayerID>201</LayerID><PipeID>201</PipeID></Pipe_SoundEngine01_Layer>
<Pipe_SoundEngine01_Layer><LayerID>301</LayerID><PipeID>301</PipeID></Pipe_SoundEngine01_Layer>
</ObjectList>
<ObjectList ObjectType="Pipe_SoundEngine01_AttackSample">
<Pipe_SoundEngine01_AttackSample><LayerID>101</LayerID><SampleID>1</SampleID></Pipe_SoundEngine01_AttackSample>
<Pipe_SoundEngine01_AttackSample><LayerID>102</LayerID><SampleID>2</SampleID></Pipe_SoundEngine01_AttackSample>
<Pipe_SoundEngine01_AttackSample><LayerID>201</LayerID><SampleID>3</SampleID></Pipe_SoundEngine01_AttackSample>
<Pipe_SoundEngine01_AttackSample><LayerID>301</LayerID><SampleID>4</SampleID></Pipe_SoundEngine01_AttackSample>
</ObjectList>
<ObjectList ObjectType="Pipe_SoundEngine01_ReleaseSample">
<Pipe_SoundEngine01_ReleaseSample><LayerID>101</LayerID><SampleID>5</SampleID><MaxKeypressTimeMilliseconds>150</MaxKeypressTimeMilliseconds></Pipe_SoundEngine01_ReleaseSample>
<Pipe_SoundEngine01_ReleaseSample><LayerID>101</LayerID><SampleID>6</SampleID></Pipe_SoundEngine01_ReleaseSample>
</ObjectList>
<ObjectList ObjectType="Sample">
<Sample><SampleID>1</SampleID><InstallationPackageID>42</InstallationPackageID><SampleFilename>ped/036-C.wav</SampleFilename></Sample>
<Sample><SampleID>2</SampleID><InstallationPackageID>42</InstallationPackageID><SampleFilename>ped/036-C.wav</SampleFilename></Sample>
<Sample><SampleID>3</SampleID><InstallationPackageID>42</InstallationPackageID><SampleFilename>hw\\front.wav</SampleFilename></Sample>
<Sample><SampleID>4</SampleID><InstallationPackageID>42</InstallationPackageID><SampleFilename>hw/rear.wav</SampleFilename></Sample>
<Sample><SampleID>5</SampleID><InstallationPackageID>42</InstallationPackageID><SampleFilename>ped/rel_short.wav</SampleFilename></Sample>
<Sample><SampleID>6</SampleID><InstallationPackageID>42</InstallationPackageID><SampleFilename>ped/rel_long.wav</SampleFilename></Sample>
</ObjectList>
</Hauptwerk>
"#;

    /// The same stop/rank structure in the compact `<o>` notation.
    const COMPACT: &str = r#"<Hauptwerk FileFormat="Organ" FileFormatVersion="5.0">
<ObjectList ObjectType="Division"><o><a>1</a><b>Pedal</b></o></ObjectList>
<ObjectList ObjectType="Stop"><o><a>1</a><b>Subbass 16'</b><c>1</c></o></ObjectList>
<ObjectList ObjectType="Rank"><o><a>1</a><b>Subbass 16'</b></o></ObjectList>
<ObjectList ObjectType="StopRank"><o><a>1</a><b>x</b><d>1</d></o></ObjectList>
<ObjectList ObjectType="Pipe_SoundEngine01"><o><a>101</a><b>1</b><d>36</d></o></ObjectList>
<ObjectList ObjectType="Pipe_SoundEngine01_Layer"><o><a>101</a><b>101</b></o></ObjectList>
<ObjectList ObjectType="Pipe_SoundEngine01_AttackSample"><o><a>1</a><b>101</b><c>1</c></o></ObjectList>
<ObjectList ObjectType="Sample"><o><a>1</a><b>42</b><c>ped/036-C.wav</c></o></ObjectList>
</Hauptwerk>
"#;

    fn setup(xml: &str) -> (TempDir, Organ) {
        let dir = TempDir::new("hw");
        let defs = dir.path().join("OrganDefinitions");
        let pkg = dir.path().join("OrganInstallationPackages/000042");
        std::fs::create_dir_all(&defs).unwrap();
        for sub in ["ped", "hw"] {
            std::fs::create_dir_all(pkg.join(sub)).unwrap();
        }
        for name in [
            "ped/036-C.wav",
            "ped/rel_short.wav",
            "ped/rel_long.wav",
            "hw/front.wav",
            "hw/rear.wav",
        ] {
            let samples = sine(48000, 1, 440.0, 0.5, 4800, 0.0);
            write_wav(
                &pkg.join(name),
                &WavSpec {
                    sample_rate: 48000,
                    channels: 1,
                    bits: 16,
                    samples: &samples,
                    loop_points: Some((1000, 4000)),
                    cues: &[],
                },
            );
        }
        let xml_path = defs.join("Synthetic.Organ_Hauptwerk_xml");
        std::fs::write(&xml_path, xml.replace("\\\\", "\\")).unwrap();
        let organ = load_hauptwerk_with_cache(
            &xml_path,
            || Ok(dir.path().join("cache")),
            false,
            false,
            false,
            48000,
            &None,
            &PerspectiveSelection::All,
        )
        .unwrap();
        (dir, organ)
    }

    #[test]
    fn parses_verbose_definition() {
        let (dir, organ) = setup(VERBOSE);
        assert_eq!(organ.name, "Synthetic HW");

        let names: Vec<&str> = organ.stops.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["P Subbass 16'", "HW Principal 8'"]);
        assert_eq!(organ.stops[0].division_id, "P");
        assert_eq!(organ.stops[0].rank_ids, ["1"]);
        // All that the table lists
        assert_eq!(organ.stops[1].rank_ids, ["3", "2"]);

        let ped = &organ.ranks["1"];
        assert_eq!(ped.pipe_count, 2);
        let pkg = dir.path().join("OrganInstallationPackages/000042");
        // Filename "036-..." gives the recorded pitch, so note 36 is untuned
        // and played from the source file.
        let p36 = &ped.pipes[&36];
        assert_eq!(p36.attack_sample_path, pkg.join("ped/036-C.wav"));
        let times: Vec<i64> = p36
            .releases
            .iter()
            .map(|r| r.max_key_press_time_ms)
            .collect();
        assert_eq!(times, [150, -1]);
        // Note 37 borrows the same sample, retuned by +100 cents into the cache.
        let p37 = &ped.pipes[&37];
        assert!(p37.attack_sample_path.starts_with(dir.path().join("cache")));
        assert!(
            p37.attack_sample_path
                .to_string_lossy()
                .contains("p+100.0")
        );

        // Backslash paths are normalised.
        assert_eq!(
            organ.ranks["2"].pipes[&60].attack_sample_path,
            pkg.join("hw/front.wav")
        );
    }

    /// Without a stop-rank table, and with names that point to the wrong ranks.
    fn without_stop_ranks() -> String {
        let cut = |xml: &str, from: &str| {
            let start = xml.find(from).unwrap();
            let end = start + xml[start..].find("</ObjectList>").unwrap() + "</ObjectList>\n".len();
            format!("{}{}", &xml[..start], &xml[end..])
        };
        let mut xml = cut(VERBOSE, "<ObjectList ObjectType=\"StopRank\">");
        for (id, switch) in [(1, "s1"), (2, "s2")] {
            let id = format!("<StopID>{id}</StopID>");
            let with_switch = format!("{id}<ControllingSwitchID>{switch}</ControllingSwitchID>");
            xml = xml.replacen(&id, &with_switch, 1);
        }
        for pipe in [101, 102, 201, 301] {
            let id = format!("<Pipe_SoundEngine01><PipeID>{pipe}</PipeID>");
            let pallet = format!("<ControllingPalletSwitchID>p{pipe}</ControllingPalletSwitchID>");
            xml = xml.replacen(&id, &format!("{id}{pallet}"), 1);
        }
        let key = |division: u8, note: u8| {
            format!(
                "<DivisionInput><DivisionID>{division}</DivisionID><SwitchID>k{division}-{note}</SwitchID>\
                 <NormalMIDINoteNumber>{note}</NormalMIDINoteNumber></DivisionInput>"
            )
        };
        let link = |key: &str, stop: &str, pipe: u16| {
            format!(
                "<SwitchLinkage><SourceSwitchID>{key}</SourceSwitchID><DestSwitchID>p{pipe}</DestSwitchID>\
                 <ConditionSwitchID>{stop}</ConditionSwitchID></SwitchLinkage>"
            )
        };
        let keys = [key(1, 36), key(1, 37), key(2, 60), key(2, 48)].concat();
        let links = [
            // The pedal stop plays the pipe of the other rank an octave up
            link("k1-36", "s1", 201),
            link("k1-37", "s1", 102),
            link("k2-60", "s2", 201),
            link("k2-60", "s2", 301),
        ]
        .concat();
        let lists = format!(
            "<ObjectList ObjectType=\"DivisionInput\">{keys}</ObjectList>\n\
             <ObjectList ObjectType=\"SwitchLinkage\">{links}</ObjectList>\n</Hauptwerk>"
        );
        xml.replace("</Hauptwerk>", &lists)
    }

    #[test]
    fn a_closed_enclosure_dulls_its_pipes() {
        let row = |pipe: u32, enclosure: u32, filter: &[(&str, f32)]| {
            let fields: String = filter
                .iter()
                .map(|(name, value)| {
                    format!("<FiltParamWhenClsd_{name}>{value}</FiltParamWhenClsd_{name}>")
                })
                .collect();
            format!(
                "<EnclosurePipe><PipeID>{pipe}</PipeID><EnclosureID>{enclosure}</EnclosureID>{fields}</EnclosurePipe>"
            )
        };
        let frequencies = [("MaxFreqHz", 100.0), ("MinFreqHz", 400.0)];
        let boxes: String = (1..=4)
            .map(|id| format!("<Enclosure><EnclosureID>{id}</EnclosureID></Enclosure>"))
            .collect();
        let pipes = [
            row(
                101,
                1,
                &[
                    &frequencies[..],
                    &[("OverallAttnDb", 8.0), ("ExtraAttnAtMinDb", 6.0)],
                ]
                .concat(),
            ),
            row(102, 1, &[("OverallAttnDb", 8.0), ("ExtraAttnAtMinDb", 3.0)]),
            row(
                201,
                2,
                &[
                    &frequencies[..],
                    &[("OverallAttnDb", 0.0), ("ExtraAttnAtMinDb", 6.0)],
                ]
                .concat(),
            ),
            row(201, 3, &[("OverallAttnDb", 0.0), ("ExtraAttnAtMinDb", 0.0)]),
            row(201, 9, &[]),
        ]
        .concat();
        let lists = format!(
            "<ObjectList ObjectType=\"Enclosure\">{boxes}</ObjectList>\n\
             <ObjectList ObjectType=\"EnclosurePipe\">{pipes}</ObjectList>\n</Hauptwerk>"
        );
        let (_dir, organ) = setup(&VERBOSE.replace("</Hauptwerk>", &lists));

        let filters = |rank: &str, note: u8| &*organ.ranks[rank].pipes[&note].swell_filters;
        let dull = SwellFilter::new(100.0, 400.0, 6.0);
        assert_eq!(*filters("1", 36), [(0, dull)]);
        // Each pipe has its own, also without frequencies
        assert_eq!(*filters("1", 37), [(0, SwellFilter::plain(3.0))]);
        assert_eq!(*filters("2", 60), [(1, dull), (2, SwellFilter::plain(0.0))]);

        let levels: Vec<f32> = organ.enclosures.iter().map(|e| e.min_level).collect();
        assert!((levels[0] - 10f32.powf(-8.0 / 20.0)).abs() < 1e-6);
        // Only the tone changes, nothing changes, and nothing is known
        assert_eq!(levels[1..], [1.0, 1.0, 0.25]);
    }

    #[test]
    fn a_pipe_can_stand_in_several_enclosures() {
        let boxes = r#"<ObjectList ObjectType="Enclosure">
<Enclosure><EnclosureID>1</EnclosureID><Name>Swell</Name></Enclosure>
<Enclosure><EnclosureID>2</EnclosureID><Name>General</Name></Enclosure>
</ObjectList>
<ObjectList ObjectType="EnclosurePipe">
<EnclosurePipe><PipeID>101</PipeID><EnclosureID>1</EnclosureID></EnclosurePipe>
<EnclosurePipe><PipeID>102</PipeID><EnclosureID>2</EnclosureID></EnclosurePipe>
<EnclosurePipe><PipeID>201</PipeID><EnclosureID>1</EnclosureID></EnclosurePipe>
<EnclosurePipe><PipeID>201</PipeID><EnclosureID>2</EnclosureID></EnclosurePipe>
</ObjectList>
</Hauptwerk>"#;
        let (_dir, organ) = setup(&VERBOSE.replace("</Hauptwerk>", boxes));
        assert_eq!(*organ.ranks["2"].enclosures, [0, 1]);
        // Two pipes in one box each aren't closed twice
        assert_eq!(*organ.ranks["1"].enclosures, [1]);
        assert!(organ.ranks["3"].enclosures.is_empty());
    }

    #[test]
    fn follows_switches_without_a_stop_rank_table() {
        let (_dir, organ) = setup(&without_stop_ranks());
        let links = |stop: usize| -> Vec<(&str, u8, u8, i16)> {
            let links = organ.stops[stop].links.iter();
            links
                .map(|l| (&*l.rank_id, l.first_note, l.key_count, l.note_offset))
                .collect()
        };
        assert_eq!(links(0), [("1", 37, 1, 0), ("2", 36, 1, 24)]);
        // Both recordings of its pipes
        assert_eq!(links(1), [("2", 60, 1, 0), ("3", 60, 1, 0)]);
        assert_eq!(organ.stops[1].rank_ids, ["2", "3"]);
        // The file doesn't tell that they come from different places
        assert!(organ.perspectives.is_empty());
    }

    #[test]
    fn perspectives_are_what_sliders_of_the_file_set() {
        let control = |id: &str, name: &str| {
            format!(
                "<ContinuousControl><ControlID>{id}</ControlID><Name>{name}</Name><Clickable>Y</Clickable>\
                 <DefaultValue>127</DefaultValue><ImageSetInstanceID>1</ImageSetInstanceID></ContinuousControl>"
            )
        };
        let controls = [control("7", "Level Loft"), control("8", "Level Nave")].concat();
        let sliders = format!(
            "<ObjectList ObjectType=\"ContinuousControl\">{controls}</ObjectList>\n\
             <ObjectList ObjectType=\"Switch\"><Switch><SwitchID>s1</SwitchID>\
             <Disp_ImageSetInstanceID>1</Disp_ImageSetInstanceID></Switch></ObjectList>\n\
             </Hauptwerk>"
        );
        let mut xml = without_stop_ranks().replace("</Hauptwerk>", &sliders);
        for (layer, slider) in [(201, 7), (301, 8)] {
            let id = format!("<LayerID>{layer}</LayerID><PipeID>{layer}</PipeID>");
            let level = format!(
                "<AmpLvl_ScalingContinuousControlID>{slider}</AmpLvl_ScalingContinuousControlID>"
            );
            xml = xml.replacen(&id, &format!("{id}{level}"), 1);
        }
        let (_dir, organ) = setup(&xml);
        let found = organ.perspectives.iter().map(|p| {
            let enclosure = p
                .enclosure
                .map(|index| organ.enclosures[index].name.as_str());
            (p.id.as_str(), p.name.as_str(), p.loaded, enclosure)
        });
        let expected = [
            ("7", "Loft", true, Some("Level Loft")),
            ("8", "Nave", true, Some("Level Nave")),
        ];
        assert_eq!(found.collect::<Vec<_>>(), expected);
        let of_ranks = ["1", "2", "3"].map(|id| organ.ranks[id].perspective);
        assert_eq!(of_ranks, [None, Some(0), Some(1)]);
        // For looking at its pipes, each counts once
        assert_eq!(organ.stops[1].rank_ids, ["2"]);
        assert_eq!(organ.stops[1].links.len(), 2);
    }

    #[test]
    fn pipes_are_a_little_out_of_tune() {
        let pipe = |rank: &str, note: u8, cents: &str, hz: &str| XmlPipe {
            rank_id: rank.to_string(),
            midi_note: note,
            tuning_error_cents: Some(cents.to_string()),
            tuning_error_hz: Some(hz.to_string()),
            tuning_error_index: Some("3".to_string()),
            ..Default::default()
        };
        let cents = |pipe: &XmlPipe| {
            let hz = 440.0 * 2f32.powf((pipe.midi_note as f32 - 69.0) / 12.0);
            1200.0 * (1.0 + pipe.tuning_error(hz)).log2()
        };
        // At most 3 cents, each pipe by its own amount and to either side, and
        // most of them by much less
        let errors: Vec<f32> = (36..97).map(|note| cents(&pipe("1", note, "3", "100"))).collect();
        assert!(errors.iter().all(|e| e.abs() <= 3.0));
        assert!(errors.iter().any(|e| *e > 0.3) && errors.iter().any(|e| *e < -0.3));
        let small = errors.iter().filter(|e| e.abs() < 1.0).count();
        assert!(small > errors.len() / 2, "{}", small);
        // It is the same whenever the organ is loaded, but not for another rank
        assert_eq!(cents(&pipe("1", 60, "3", "100")), errors[24]);
        assert_ne!(cents(&pipe("2", 60, "3", "100")), errors[24]);
        // High pipes are held to what is allowed in Hz: 0.5 Hz of 4186 are 0.2 cents
        let high: Vec<f32> = (0..50).map(|rank| cents(&pipe(&rank.to_string(), 108, "3", "0.5"))).collect();
        assert!(high.iter().all(|e| e.abs() < 0.21), "{:?}", high);
        // Nothing is asked for
        assert_eq!(pipe("1", 60, "0", "0").tuning_error(261.6), 0.0);
        assert_eq!(XmlPipe::default().tuning_error(261.6), 0.0);
    }

    #[test]
    fn pipes_are_tuned_to_equal_temperament() {
        let pipe = |harmonic: &str, cents: &str| XmlPipe {
            rank_id: "1".to_string(),
            midi_note: 69,
            harmonic: Some(harmonic.to_string()),
            tuning_error_cents: Some(cents.to_string()),
            ..Default::default()
        };
        // A sample of 436 Hz for the A of an organ at 435 Hz is a little too high
        let raise = pipe("8", "0").tempering(436.0, 435.0).unwrap();
        assert!((raise - (435.0 / 436.0 - 1.0)).abs() < 1e-6, "{}", raise);
        // A stop of 4 feet sounds an octave higher
        assert!(pipe("16", "0").tempering(870.0, 435.0).unwrap().abs() < 1e-6);
        // With the error that the definition asks for it is near that, not on it
        let with_error = pipe("8", "3").tempering(436.0, 435.0).unwrap();
        let cents = 1200.0 * ((1.0 + with_error) / (1.0 + raise)).log2();
        assert!(cents != 0.0 && cents.abs() <= 3.0, "{}", cents);
        // A noise has no pitch, and a sample that is far off is left alone
        assert_eq!(pipe("", "3").tempering(436.0, 435.0), None);
        assert_eq!(pipe("8", "0").tempering(300.0, 435.0), None);
    }

    #[test]
    fn parses_compact_definition() {
        let (_dir, organ) = setup(COMPACT);
        assert_eq!(organ.stops.len(), 1);
        assert_eq!(organ.stops[0].name, "P Subbass 16'");
        assert_eq!(organ.stops[0].rank_ids, ["1"]);
        assert!(organ.ranks["1"].pipes.contains_key(&36));
    }
}

#[cfg(test)]
mod xml_tests {
    use super::*;

    /// Runs an element through the same capture-then-deserialize steps as the loader.
    fn parse_element<T: for<'de> Deserialize<'de>>(xml: &str) -> T {
        let mut reader = Reader::from_reader(xml.as_bytes());
        let mut buf = Vec::new();
        let Event::Start(start) = reader.read_event_into(&mut buf).unwrap() else {
            panic!("expected a start tag");
        };
        let raw = read_element_raw(&mut reader, &start, start.name().as_ref().as_bytes()).unwrap();
        parse_snippet(&raw).unwrap()
    }

    fn parse_stop_name(name: &str) -> String {
        let xml = format!("<Stop><StopID>2</StopID><Name>{name}</Name></Stop>");
        parse_element::<XmlStop>(&xml).name
    }

    fn parse_release_time(field: &str) -> i64 {
        let xml = format!(
            "<Pipe_SoundEngine01_ReleaseSample><LayerID>1</LayerID><SampleID>2</SampleID>{field}</Pipe_SoundEngine01_ReleaseSample>"
        );
        parse_element::<XmlReleaseSample>(&xml).max_key_press_time_ms()
    }

    #[test]
    fn keeps_character_references_in_names() {
        assert_eq!(parse_stop_name("P  Contraba&#xDF; 16'"), "P  Contrabaß 16'");
        assert_eq!(parse_stop_name("Holzfl&#246;te 8'"), "Holzflöte 8'");
    }

    #[test]
    fn keeps_predefined_entities_in_names() {
        assert_eq!(parse_stop_name("Flute &amp; Reed"), "Flute & Reed");
        assert_eq!(parse_stop_name("a &lt; b"), "a < b");
    }

    #[test]
    fn keeps_unknown_entities_as_text() {
        assert_eq!(parse_stop_name("Fl&ouml;te 8'"), "Fl&ouml;te 8'");
        assert_eq!(parse_stop_name("Gedackt&#0; 8'"), "Gedackt&#0; 8'");
    }

    #[test]
    fn ignores_whitespace_around_values_and_elements() {
        let pipe: XmlPipe = parse_element(
            "<Pipe_SoundEngine01>\n  <PipeID> 7 </PipeID>\n  <RankID>1</RankID>\n  \
             <NormalMIDINoteNumber> 36 </NormalMIDINoteNumber>\n</Pipe_SoundEngine01>",
        );
        assert_eq!((pipe.id.as_str(), pipe.midi_note), ("7", 36));
        assert_eq!(parse_stop_name(" Gedackt 8' "), "Gedackt 8'");
    }

    #[test]
    fn reads_release_key_press_time() {
        assert_eq!(
            parse_release_time(
                "<ReleaseSelCriteria_LatestKeyReleaseTimeMs>156</ReleaseSelCriteria_LatestKeyReleaseTimeMs>"
            ),
            156
        );
        assert_eq!(
            parse_release_time("<MaxKeypressTimeMilliseconds>205</MaxKeypressTimeMilliseconds>"),
            205
        );
    }

    #[test]
    fn accepts_both_release_time_fields_at_once() {
        assert_eq!(
            parse_release_time(
                "<MaxKeypressTimeMilliseconds>205</MaxKeypressTimeMilliseconds>\
                 <ReleaseSelCriteria_LatestKeyReleaseTimeMs>156</ReleaseSelCriteria_LatestKeyReleaseTimeMs>"
            ),
            156
        );
    }

    #[test]
    fn missing_or_empty_release_time_means_default() {
        assert_eq!(parse_release_time(""), -1);
        assert_eq!(
            parse_release_time("<ReleaseSelCriteria_LatestKeyReleaseTimeMs/>"),
            -1
        );
    }
}
