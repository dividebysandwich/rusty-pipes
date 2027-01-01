use anyhow::{Context, Result, anyhow};
use quick_xml::de::Deserializer;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use rust_i18n::t;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::{File, canonicalize};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::organ::{ConversionTask, Organ, PerspectiveSelection, Pipe, Rank, ReleaseSample, Stop};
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
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlStopRank {
    #[serde(rename = "StopID")]
    stop_id: String,
    #[serde(rename = "RankID")]
    rank_id: String,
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

#[derive(Debug, Deserialize, PartialEq)]
struct XmlPipe {
    #[serde(rename = "PipeID", default = "default_string")]
    id: String,
    #[serde(rename = "RankID", default = "default_string")]
    rank_id: String,
    #[serde(rename = "NormalMIDINoteNumber", default = "default_u8")]
    midi_note: u8,
}

#[derive(Debug, Deserialize, PartialEq)]
struct XmlLayer {
    #[serde(rename = "LayerID")]
    id: String,
    #[serde(rename = "PipeID")]
    pipe_id: String,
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

/// Loads and parses a Hauptwerk (.Organ_Hauptwerk_xml) file.
pub fn load_hauptwerk(
    path: &Path,
    convert_to_16_bit: bool,
    pre_cache: bool,
    _original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    perspectives: &PerspectiveSelection,
) -> Result<Organ> {
    let organ_name = organ_name_from_path(path);
    let cache_path = Organ::get_organ_cache_dir(&organ_name)?;
    load_hauptwerk_with_cache(
        path,
        cache_path,
        convert_to_16_bit,
        pre_cache,
        _original_tuning,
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

/// Parses a Hauptwerk definition, writing converted samples below `cache_path`.
fn load_hauptwerk_with_cache(
    path: &Path,
    cache_path: PathBuf,
    convert_to_16_bit: bool,
    pre_cache: bool,
    _original_tuning: bool,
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
        cache_path: cache_path.clone(),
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
                    b"General" | b"_General" => {
                        if let Ok(raw) = read_element_raw(&mut reader, e, tag_name) {
                            if let Ok(g) = parse_snippet::<XmlGeneral>(&raw) {
                                if !g.name.is_empty() {
                                    organ_defined_name = g.name;
                                }
                            }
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
                                    }),
                                    "Pipe_SoundEngine01_Layer" => xml_layers.push(XmlLayer {
                                        id: obj.a.unwrap_or_default(),
                                        pipe_id: obj.b.unwrap_or_default(),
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
                                        })
                                    }
                                }
                                "Pipe_SoundEngine01" => xml_pipes.push(XmlPipe {
                                    id: obj.a.unwrap_or_default(),
                                    rank_id: obj.b.unwrap_or_default(),
                                    midi_note: obj.d.as_deref().unwrap_or("0").parse().unwrap_or(0),
                                }),
                                "Pipe_SoundEngine01_Layer" => xml_layers.push(XmlLayer {
                                    id: obj.a.unwrap_or_default(),
                                    pipe_id: obj.b.unwrap_or_default(),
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
    for sr in xml_stop_ranks {
        stop_to_ranks_map
            .entry(sr.stop_id)
            .or_default()
            .push(sr.rank_id);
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
                perspective: 0,
                enclosure: None,
            },
        );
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

    let mut conversion_tasks: HashSet<ConversionTask> = HashSet::new();
    let mut seen_pipes: HashSet<(String, u8)> = HashSet::new();

    for layer in &xml_layers {
        let Some(pipe_info) = pipe_map.get(&layer.pipe_id) else {
            continue;
        };
        if !ranks_map.contains_key(&pipe_info.rank_id) {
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

        if rank.pipes.contains_key(&pipe_info.midi_note) {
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

    for xs in xml_stops {
        if xs.name.contains("Key action") || xs.name.contains("noise") || xs.name.is_empty() {
            stops_filtered += 1;
            continue;
        }

        let mut rank_ids = stop_to_ranks_map.get(&xs.id).cloned().unwrap_or_default();
        let mut linkage_method = "Explicit".to_string();

        if rank_ids.is_empty() && ranks_map.contains_key(&xs.id) {
            rank_ids.push(xs.id.clone());
            linkage_method = "ID Match".to_string();
        }

        let has_pipes = rank_ids.iter().any(|rid| {
            ranks_map
                .get(rid)
                .map(|r| !r.pipes.is_empty())
                .unwrap_or(false)
        });

        if rank_ids.is_empty() || !has_pipes {
            let (stop_words, stop_pitches) = tokenize(&xs.name);
            let stop_id_num = parse_id(&xs.id);

            let mut best_score = 0;
            let mut best_id_match = String::new();
            let mut min_distance = i32::MAX;

            for rank in ranks_map.values() {
                if rank.pipes.is_empty() {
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

        if rank_ids.len() > 1 {
            rank_ids.sort_by(|a_id, b_id| {
                let get_score = |id: &str| -> i32 {
                    let Some(r) = ranks_map.get(id) else {
                        return -9999;
                    };
                    let n = r.name.to_lowercase();
                    let mut score = 0;

                    if n.contains("front")
                        || n.contains("direct")
                        || n.contains("main")
                        || n.contains("dry")
                    {
                        score += 100;
                    }
                    if n.contains("rear")
                        || n.contains("diffuse")
                        || n.contains("surround")
                        || n.contains("wet")
                    {
                        score -= 100;
                    }
                    if n.contains("trem") {
                        score -= 20;
                    }

                    score
                };

                let score_a = get_score(a_id);
                let score_b = get_score(b_id);

                score_b.cmp(&score_a)
            });

            if let Some(winner) = rank_ids.first().cloned() {
                rank_ids = vec![winner];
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

        stops_map.insert(
            xs.id.clone(),
            Stop {
                name: final_name,
                id_str: xs.id,
                rank_ids,
                division_id: prefix,
                ..Default::default()
            },
        );
    }
    log::info!("--- Filtered {} stops ---", stops_filtered);

    let mut stops: Vec<Stop> = stops_map.into_values().collect();
    stops.sort_by_key(|s| s.id_str.parse::<u32>().unwrap_or(0));

    organ.stops = stops;
    organ.ranks = ranks_map;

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
            dir.path().join("cache"),
            false,
            false,
            false,
            48000,
            &None,
            &PerspectiveSelection::Primary,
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
        // Of several perspectives the front rank is preferred.
        assert_eq!(organ.stops[1].rank_ids, ["2"]);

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
