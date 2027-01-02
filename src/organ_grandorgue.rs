use anyhow::{Result, anyhow};
use flate2::read::GzDecoder;
use ini::inistr;
use rust_i18n::t;
use std::collections::{HashMap, HashSet};
use std::fs::{self, canonicalize};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::SystemTime;

use crate::organ::{
    ChainFilter, Combination, CombinationKind, ConsoleElement, ConversionTask, Coupler, CouplerKind,
    Division, Enclosure,
    Manual, Organ, PerspectiveSelection, Pipe, Rank, ReleaseSample, Stop, StopRankLink, Tremulant,
    WindchestGroup, parse_length, plan_perspectives,
};
use crate::organ_cache::{self, NewFile};
use crate::organ_grandorgue_panels::{ConsoleRefs, ManualRefs, build_panels};
use crate::organ_switches::{Switch, SwitchFunction, SwitchLogic};
use crate::wav_converter;

trait NonEmpty: Sized {
    fn non_empty_or(self, default: Option<Self>) -> Option<Self>;
}

impl NonEmpty for String {
    fn non_empty_or(self, default: Option<Self>) -> Option<Self> {
        if self.is_empty() { default } else { Some(self) }
    }
}

/// Infers a division prefix from a stop name. GrandOrgue organs don't
/// carry division metadata, but sample-set authors commonly prefix stop
/// names with an abbreviation like "HW Principal 8'" or "P Subbaß 16'".
/// Returns an empty string when no recognised prefix is found.
fn infer_division_from_name(name: &str) -> String {
    // Keep in sync with the labels in web/src/format.rs::DIVISION_NAMES
    // and organ_hauptwerk.rs::get_division_prefix. Longest-first so
    // "Pos" isn't shadowed by "P", "PT" not by "P", "GO" before "G".
    const PREFIXES: &[&str] = &[
        "HW", "SW", "Pos", "BW", "OW", "So", "SL", "PT", "GO", "Gt", "Ch", "Ped", "P",
    ];
    let trimmed = name.trim_start();
    for p in PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(p) {
            // Require a separator after the prefix so "Subbaß" doesn't
            // match "S" etc. This also excludes stops like "Principal"
            // from being bucketed under the "P" pedal prefix.
            if rest.starts_with(|c: char| c.is_whitespace() || c == '.' || c == ':') {
                return (*p).to_string();
            }
        }
    }
    String::new()
}

/// Helper to get a clean organ name from a file path
fn get_organ_name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}

/// Helper to resolve definition content from bytes.
/// It attempts to detect if the content is GZIP or ZIP.
/// If valid compression is found, it decompresses and recurses.
/// If not, it checks for binary garbage before decoding as text.
fn resolve_definition_content(data: Vec<u8>) -> Result<String> {
    // GZIP Detection (Magic: 1F 8B)
    // Many legacy .organ files inside .orgue archives are actually Gzipped text files.
    if data.len() > 2 && data[0] == 0x1F && data[1] == 0x8B {
        log::info!("Detected GZIP compressed definition (Magic: 1F 8B). Decompressing...");
        let mut decoder = GzDecoder::new(&data[..]);
        let mut decompressed = Vec::new();
        // Decode to bytes first
        decoder.read_to_end(&mut decompressed)?;

        // RECURSION: The result might be a ZIP, or just plain text.
        // We recurse to let the standard logic decide.
        return resolve_definition_content(decompressed);
    }

    // ZIP Detection
    // We scan the first 2KB for the Local File Header signature (PK\x03\x04)
    let scan_limit = std::cmp::min(data.len(), 2048);
    let zip_signature = [0x50, 0x4B, 0x03, 0x04];

    let zip_offset = data[0..scan_limit]
        .windows(zip_signature.len())
        .position(|window| window == zip_signature);

    if let Some(offset) = zip_offset {
        log::info!(
            "Detected compressed organ definition (Zip) at offset {}. Unzipping...",
            offset
        );

        let mut cursor = Cursor::new(&data);
        cursor.set_position(offset as u64);

        // Try to open as Zip Archive
        match zip::ZipArchive::new(cursor) {
            Ok(mut archive) => {
                let mut candidate_index = None;
                let mut best_score = -1;
                let mut max_size = 0;

                // Priority Logic to find the actual definition file inside
                for i in 0..archive.len() {
                    let file = match archive.by_index(i) {
                        Ok(f) => f,
                        Err(_) => continue,
                    };

                    if file.is_dir() {
                        continue;
                    }

                    let Ok(name) = file.name() else {
                        continue;
                    };
                    let name_lower = name.replace('\\', "/").to_lowercase();

                    if name_lower.contains("__macosx")
                        || name_lower.starts_with('.')
                        || name_lower.contains("/.")
                    {
                        continue;
                    }

                    let path = Path::new(name.as_ref());
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();

                    let score = if ext == "organ" {
                        3 // Explicit match
                    } else if ext.is_empty() {
                        2 // Legacy files often have no extension
                    } else if ext == "txt" || ext == "ini" {
                        1 // Text fallback
                    } else if matches!(
                        ext.as_str(),
                        "bmp"
                            | "png"
                            | "jpg"
                            | "jpeg"
                            | "gif"
                            | "wav"
                            | "mp3"
                            | "flac"
                            | "cache"
                            | "exe"
                            | "dll"
                            | "rar"
                            | "zip"
                            | "7z"
                    ) {
                        -1 // Explicitly ignore media/binary
                    } else {
                        0
                    };

                    if score == -1 {
                        continue;
                    }

                    if score > best_score {
                        best_score = score;
                        candidate_index = Some(i);
                        max_size = file.size();
                    } else if score == best_score {
                        if file.size() > max_size {
                            max_size = file.size();
                            candidate_index = Some(i);
                        }
                    }
                }

                if let Some(idx) = candidate_index {
                    let mut file = archive.by_index(idx)?;
                    log::info!(
                        "Extracted inner definition file: {} (Size: {})",
                        String::from_utf8_lossy(file.name_raw()),
                        file.size()
                    );

                    let mut inner_buffer = Vec::new();
                    file.read_to_end(&mut inner_buffer)?;

                    // The extracted file might itself be a Gzip or Zip.
                    return resolve_definition_content(inner_buffer);
                } else {
                    log::warn!(
                        "Zip archive opened, but no valid definition file candidate found inside."
                    );
                }
            }
            Err(e) => {
                log::warn!(
                    "Found Zip signature but failed to read archive structure: {}",
                    e
                );
                // Fallthrough to text/binary check
            }
        }
    }

    // Binary Safety Check
    // If we failed to decompress, check if the data is binary before passing to INI parser.
    // Null bytes are a strong indicator of binary data (GrandOrgue ODFs are text).
    let check_len = std::cmp::min(data.len(), 8192);
    if data[0..check_len].contains(&0) {
        let snippet = &data[0..std::cmp::min(data.len(), 16)];
        return Err(anyhow!(
            "Definition file content appears to be binary/compressed (Start bytes: {:02X?}) but could not be unzipped. \
            It may be a format not supported by the internal decompressor (e.g. Rar, 7z) or encrypted.",
            snippet
        ));
    }

    // 4. Decode as Text
    Ok(Organ::bytes_to_string_tolerant(data))
}

/// Standard Folder Loader: Reads the file (or unzips it if it's a compressed .organ)
/// and points base_path to the folder.
pub fn load_grandorgue_dir(
    path: &Path,
    convert_to_16_bit: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    perspectives: &PerspectiveSelection,
) -> Result<Organ> {
    let logical_path = Organ::normalize_path_preserve_symlinks(path)?;

    // Determine the root directory relative to the definition file
    let organ_base_path = if let Ok(physical_file) = canonicalize(path) {
        physical_file.parent().unwrap().to_path_buf()
    } else {
        logical_path.parent().unwrap().to_path_buf()
    };

    log::info!(
        "Loading GrandOrgue organ from directory: {:?}",
        logical_path
    );

    // Read raw bytes instead of string to handle potential compression
    let file_bytes = fs::read(&logical_path)?;
    let file_content = resolve_definition_content(file_bytes)?;

    let organ_name = get_organ_name(&logical_path);
    let cache_path = organ_cache::prepare_sample_folder(path)?;

    // For standard files, the provisioner is a no-op (files exist)
    let file_provisioner = |_tasks: &HashSet<ConversionTask>| -> Result<()> { Ok(()) };

    load_grandorgue_common(
        &organ_name,
        &file_content,
        organ_base_path,
        cache_path,
        convert_to_16_bit,
        original_tuning,
        target_sample_rate,
        progress_tx,
        perspectives,
        file_provisioner,
    )
}

/// Whether a path from an organ definition can't lead out of the folder it is joined to.
/// An archive could otherwise write files anywhere.
fn stays_inside(relative_path: &Path) -> bool {
    relative_path
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Unpacks the image files of an archive next to its samples, keeping
/// their folders. Files that are newer than the archive are left alone.
fn extract_images(
    archive: &mut zip::ZipArchive<fs::File>,
    archive_path: &Path,
    opened: SystemTime,
    destination: &Path,
) {
    const EXTENSIONS: [&str; 6] = ["png", "bmp", "jpg", "jpeg", "ico", "gif"];
    for index in 0..archive.len() {
        let Ok(mut file) = archive.by_index(index) else {
            continue;
        };
        let Some(relative) = file.enclosed_name() else {
            continue;
        };
        let is_image = relative
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)));
        if !is_image || !file.is_file() || !stays_inside(&relative) {
            continue;
        }
        let target = destination.join(&relative);
        if organ_cache::is_up_to_date(&target, archive_path) {
            continue;
        }
        let written = target
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|_| NewFile::create(&target, opened))
            .and_then(|mut out| {
                std::io::copy(&mut file, &mut out)?;
                out.finish()
            });
        if let Err(e) = written {
            log::warn!("Could not extract image {:?}: {}", relative, e);
        }
    }
}

/// Zip Loader: Extracts definition, finds samples, extracts samples, then loads.
pub fn load_grandorgue_zip(
    zip_path: &Path,
    convert_to_16_bit: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    perspectives: &PerspectiveSelection,
) -> Result<Organ> {
    let opened = SystemTime::now();
    let zip_file = fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(zip_file)?;

    let organ_name = get_organ_name(zip_path);

    // Find definition file
    let definition_filename = {
        let mut found = None;
        for i in 0..archive.len() {
            let file = archive.by_index(i)?;
            if let Ok(name) = file.name()
                && name.to_lowercase().ends_with(".organ")
            {
                found = Some(name.to_string());
                break;
            }
        }
        found.ok_or_else(|| anyhow!("No .organ definition file found inside {:?}", zip_path))?
    };

    println!(
        "Loading GrandOrgue organ from Archive: {:?} (Def: {})",
        zip_path, definition_filename
    );

    // Read definition content
    let definition_content = {
        let mut file = archive.by_name(&definition_filename)?;
        let mut buffer = Vec::new();
        file.read_to_end(&mut buffer)?;

        // Use helper to resolve content (handles if the inner .organ file is itself a zip)
        resolve_definition_content(buffer)?
    };

    // Create extraction root
    let cache_path = organ_cache::prepare_sample_folder(zip_path)?;
    let extracted_source_path = cache_path.join("extracted_source");
    fs::create_dir_all(&extracted_source_path)?;

    // The pictures of the console are read straight from disk later on.
    extract_images(&mut archive, zip_path, opened, &extracted_source_path);

    // Prepare Closure
    // We clone the path so the closure owns its own copy, allowing the original to be moved later.
    let source_path_for_closure = extracted_source_path.clone();
    let archive_path = zip_path.to_path_buf();
    let archive_mutex = Mutex::new(archive);

    let zip_provisioner = move |tasks: &HashSet<ConversionTask>| -> Result<()> {
        let mut archive = archive_mutex
            .lock()
            .map_err(|_| anyhow!("Failed to lock zip archive"))?;
        let total = tasks.len();

        if let Some(tx) = progress_tx {
            let _ = tx.send((0.0, t!("gui.progress_extract_samples").to_string()));
        }

        for (i, task) in tasks.iter().enumerate() {
            let entry_name = task.relative_path.to_string_lossy().replace('\\', "/");
            if !stays_inside(&task.relative_path) {
                log::warn!("Sample outside of the archive ignored: {}", entry_name);
                continue;
            }
            let dest_path = source_path_for_closure.join(&task.relative_path);

            // Skip if already extracted
            if organ_cache::is_up_to_date(&dest_path, &archive_path) {
                continue;
            }

            if let Some(parent) = dest_path.parent() {
                fs::create_dir_all(parent)?;
            }

            // Try Strict Lookup
            let mut extracted = false;
            // Create a scope so 'file' is dropped immediately after use
            if let Ok(mut file) = archive.by_name(&entry_name) {
                let mut out = NewFile::create(&dest_path, opened)?;
                std::io::copy(&mut file, &mut out)?;
                out.finish()?;
                extracted = true;
            }

            // Fuzzy Lookup (only if strict failed)
            // The strict borrow is now gone, so we can iterate safely.
            if !extracted {
                let len = archive.len();
                for idx in 0..len {
                    // Open file once
                    let mut file = archive.by_index(idx)?;
                    if file
                        .name()
                        .is_ok_and(|name| name.eq_ignore_ascii_case(&entry_name))
                    {
                        let mut out = NewFile::create(&dest_path, opened)?;
                        // We use the same file handle we just checked
                        std::io::copy(&mut file, &mut out)?;
                        out.finish()?;
                        extracted = true;
                        break;
                    }
                }
            }

            if !extracted {
                log::warn!("Sample not found in zip: {}", entry_name);
            }

            if let Some(tx) = progress_tx {
                if i % 20 == 0 {
                    let _ = tx.send((
                        i as f32 / total as f32,
                        t!("gui.progress_extract_samples").to_string(),
                    ));
                }
            }
        }
        Ok(())
    };

    // Call common loader
    load_grandorgue_common(
        &organ_name,
        &definition_content,
        extracted_source_path,
        cache_path,
        convert_to_16_bit,
        original_tuning,
        target_sample_rate,
        progress_tx,
        perspectives,
        zip_provisioner,
    )
}

/// The internal logic that parses INI, calls the provisioner, and builds the struct.
#[allow(clippy::too_many_arguments)]
fn load_grandorgue_common<F>(
    organ_name: &str,
    file_content: &str,
    base_path: PathBuf, // Extracted source folder OR original folder
    cache_path: PathBuf,
    convert_to_16_bit: bool,
    original_tuning: bool,
    target_sample_rate: u32,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    perspectives: &PerspectiveSelection,
    provision_samples_fn: F,
) -> Result<Organ>
where
    F: Fn(&HashSet<ConversionTask>) -> Result<()>,
{
    if let Some(tx) = progress_tx {
        let _ = tx.send((0.0, t!("gui.progress_parse_ini").to_string()));
    }

    // Sanitize # comments
    let safe_content = file_content.replace('#', "__HASH__");
    let conf = inistr!(&safe_content);

    let mut organ = Organ {
        base_path: base_path.clone(),
        cache_path: cache_path.clone(),
        name: organ_name.to_string(),
        sample_cache: None,
        metadata_cache: None,
        ..Default::default()
    };

    // Sort ranks into perspectives first, so that samples of perspectives
    // the user has not enabled are neither converted nor loaded.
    let rank_names: Vec<(String, String)> = conf
        .iter()
        .filter_map(|(section_name, props)| {
            let lower = section_name.to_lowercase();
            let id = lower
                .strip_prefix("rank")
                .or_else(|| lower.strip_prefix("stop"))?;
            Some((id.to_string(), prop(props, "Name").unwrap_or_default()))
        })
        .collect();
    let plan = plan_perspectives(
        rank_names.iter().map(|(id, name)| (id.as_str(), name.as_str())),
        perspectives,
    );

    // --- PHASE 1: Collect all required tasks ---
    let mut conversion_tasks: HashSet<ConversionTask> = HashSet::new();

    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();
        let is_rank_def = section_lower.starts_with("rank");
        let is_stop_def = section_lower.starts_with("stop");
        if let Some(id) = section_lower
            .strip_prefix("rank")
            .or_else(|| section_lower.strip_prefix("stop"))
        {
            if !plan.is_loaded(id) {
                continue;
            }
        }

        let has_pipes = if is_stop_def {
            props
                .get("Pipe001")
                .or_else(|| props.get("pipe001"))
                .is_some()
        } else {
            false
        };

        if !is_rank_def && !has_pipes {
            continue;
        }

        let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
            props
                .get(key_upper)
                .or_else(|| props.get(key_lower))
                .and_then(|opt| opt.as_deref())
                .map(|s| s.to_string())
                .unwrap_or_else(|| default.to_string())
                .trim()
                .replace("__HASH__", "#")
                .to_string()
        };

        let pipe_count: usize = get_prop("NumberOfLogicalPipes", "numberoflogicalpipes", "0")
            .parse()
            .unwrap_or(0);

        for i in 1..=pipe_count {
            let pipe_key_prefix_upper = format!("Pipe{:03}", i);
            let pipe_key_prefix_lower = format!("pipe{:03}", i);

            if let Some(attack_path_str) =
                get_prop(&pipe_key_prefix_upper, &pipe_key_prefix_lower, "").non_empty_or(None)
            {
                if attack_path_str.starts_with("REF:") {
                    continue;
                }

                let mut pitch_tuning_cents: f32 = get_prop(
                    &format!("{}PitchTuning", pipe_key_prefix_upper),
                    &format!("{}pitchtuning", pipe_key_prefix_lower),
                    "0.0",
                )
                .parse()
                .unwrap_or(0.0);

                if !attack_path_str.contains("BlankLoop") {
                    let attack_path_str = attack_path_str.replace('\\', "/");
                    if original_tuning && pitch_tuning_cents.abs() <= 20.0 {
                        pitch_tuning_cents = 0.0;
                    }

                    conversion_tasks.insert(ConversionTask {
                        relative_path: PathBuf::from(&attack_path_str),
                        tuning_cents_int: (pitch_tuning_cents * 100.0) as i32,
                        to_16bit: convert_to_16_bit,
                    });
                }

                let release_count: usize = get_prop(
                    &format!("{}ReleaseCount", pipe_key_prefix_upper),
                    &format!("{}releasecount", pipe_key_prefix_lower),
                    "0",
                )
                .parse()
                .unwrap_or(0);
                for r_idx in 1..=release_count {
                    let rel_key_upper = format!("{}Release{:03}", pipe_key_prefix_upper, r_idx);
                    let rel_key_lower = format!("{}release{:03}", pipe_key_prefix_lower, r_idx);
                    if let Some(rel_path_str) =
                        get_prop(&rel_key_upper, &rel_key_lower, "").non_empty_or(None)
                    {
                        if rel_path_str.starts_with("REF:") {
                            continue;
                        }

                        conversion_tasks.insert(ConversionTask {
                            relative_path: PathBuf::from(rel_path_str.replace('\\', "/")),
                            tuning_cents_int: (pitch_tuning_cents * 100.0) as i32,
                            to_16bit: convert_to_16_bit,
                        });
                    }
                }
            }
        }
    }

    // Provision Samples (Extract from Zip if needed)
    // If loading from disk, this does nothing. If Zip, this extracts only the files found above.
    provision_samples_fn(&conversion_tasks)?;

    // At this point, files exist physically at `base_path` (either original dir or cache/extracted_source)
    Organ::process_tasks_parallel(
        &organ.base_path,
        &organ.cache_path,
        conversion_tasks,
        target_sample_rate,
        progress_tx,
    )?;

    // Assembly
    if let Some(tx) = progress_tx {
        let _ = tx.send((1.0, t!("gui.progress_assemble_organ").to_string()));
    }

    let mut stops_map: HashMap<String, Stop> = HashMap::new();
    let mut ranks_map: HashMap<String, Rank> = HashMap::new();
    let mut windchest_groups_map: HashMap<String, WindchestGroup> = HashMap::new();
    let mut tremulants_map: HashMap<String, Tremulant> = HashMap::new();

    // Build Tremulants
    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();
        if section_lower.starts_with("tremulant") {
            let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
                props
                    .get(key_upper)
                    .or_else(|| props.get(key_lower))
                    .and_then(|opt| opt.as_deref())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| default.to_string())
                    .trim()
                    .replace("__HASH__", "#")
                    .to_string()
            };

            let id_str = section_name
                .trim_start_matches("tremulant")
                .trim_start_matches("Tremulant")
                .to_string();
            let name = get_prop("Name", "name", "");
            let period: f32 = get_prop("Period", "period", "250").parse().unwrap_or(250.0);
            let start_rate: f32 = get_prop("StartRate", "startrate", "0")
                .parse()
                .unwrap_or(0.0);
            let stop_rate: f32 = get_prop("StopRate", "stoprate", "0").parse().unwrap_or(0.0);
            let amp_mod_depth: f32 = get_prop("AmpModDepth", "ampmoddepth", "0")
                .parse()
                .unwrap_or(0.0);

            let switch_count: usize = get_prop("SwitchCount", "switchcount", "0")
                .parse()
                .unwrap_or(0);
            let mut switch_ids = Vec::new();
            for i in 1..=switch_count {
                if let Some(sw_id) =
                    get_prop(&format!("Switch{:03}", i), &format!("switch{:03}", i), "")
                        .non_empty_or(None)
                {
                    switch_ids.push(sw_id);
                }
            }
            log::info!(
                "Loaded Tremulant '{}' (ID: {}) with {} switches.",
                name,
                id_str,
                switch_ids.len()
            );

            tremulants_map.insert(
                id_str.clone(),
                Tremulant {
                    id_str,
                    name,
                    period,
                    start_rate,
                    stop_rate,
                    amp_mod_depth,
                    switch_ids,
                    ..Default::default()
                },
            );
        }
    }

    // Build Windchest Groups
    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();
        if section_lower.starts_with("windchestgroup") {
            let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
                props
                    .get(key_upper)
                    .or_else(|| props.get(key_lower))
                    .and_then(|opt| opt.as_deref())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| default.to_string())
                    .trim()
                    .replace("__HASH__", "#")
                    .to_string()
            };

            let id_str = section_name
                .trim_start_matches("windchestgroup")
                .trim_start_matches("WindchestGroup")
                .to_string();
            let name = get_prop("Name", "name", "");

            let tremulant_count: usize = get_prop("NumberOfTremulants", "numberoftremulants", "0")
                .parse()
                .unwrap_or(0);
            let mut tremulant_ids = Vec::new();
            for i in 1..=tremulant_count {
                if let Some(trem_id) = get_prop(
                    &format!("Tremulant{:03}", i),
                    &format!("tremulant{:03}", i),
                    "",
                )
                .non_empty_or(None)
                {
                    // They are found by the number in their section, which has zeros in front
                    tremulant_ids.push(object_ref(&trem_id).map_or(trem_id, |r| r.0));
                }
            }

            log::info!(
                "Loaded Windchest Group '{}' (ID: {}) with {} tremulants.",
                name,
                id_str,
                tremulant_ids.len()
            );

            windchest_groups_map.insert(
                id_str.clone(),
                WindchestGroup {
                    id_str,
                    name,
                    tremulant_ids,
                },
            );
        }
    }

    // Build Ranks
    for (section_name, props) in conf.iter() {
        let section_lower = section_name.to_lowercase();

        let is_explicit_rank = section_lower.starts_with("rank");
        let is_stop_as_rank = section_lower.starts_with("stop")
            && (props.get("Pipe001").is_some() || props.get("pipe001").is_some());

        if !is_explicit_rank && !is_stop_as_rank {
            continue;
        }

        let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
            props
                .get(key_upper)
                .or_else(|| props.get(key_lower))
                .and_then(|opt| opt.as_deref())
                .map(|s| s.to_string())
                .unwrap_or_else(|| default.to_string())
                .trim()
                .replace("__HASH__", "#")
                .to_string()
        };

        let is_percussive = get_prop("Percussive", "percussive", "N").eq_ignore_ascii_case("Y");

        let id_str = if is_explicit_rank {
            section_name
                .trim_start_matches("rank")
                .trim_start_matches("Rank")
                .to_string()
        } else {
            section_name
                .trim_start_matches("stop")
                .trim_start_matches("Stop")
                .to_string()
        };

        let name = get_prop("Name", "name", "");
        let first_midi_note: u8 = get_prop(
            "FirstAccessiblePipeLogicalKeyNumber",
            "firstaccessiblepipelogicalkeynumber",
            "1",
        )
        .parse()
        .unwrap_or(1)
        .max(1)
            - 1
            + 36;

        let pipe_count: usize = get_prop("NumberOfLogicalPipes", "numberoflogicalpipes", "0")
            .parse()
            .unwrap_or(0);
        let gain_db: f32 = get_prop("AmplitudeLevel", "amplitudelevel", "100.0")
            .parse::<f32>()
            .unwrap_or(100.0);
        let gain_db = if gain_db > 0.0 {
            20.0 * (gain_db / 100.0).log10()
        } else {
            -96.0
        };

        let windchest_group_id =
            get_prop("WindchestGroup", "windchestgroup", "").non_empty_or(None);

        let tracker_delay_ms: u32 = 0;
        let mut pipes = HashMap::new();
        let loaded_pipe_count = if plan.is_loaded(&id_str) { pipe_count } else { 0 };

        for i in 1..=loaded_pipe_count {
            let pipe_key_prefix_upper = format!("Pipe{:03}", i);
            let pipe_key_prefix_lower = format!("pipe{:03}", i);
            let midi_note = first_midi_note + (i as u8 - 1);

            if let Some(attack_path_str) =
                get_prop(&pipe_key_prefix_upper, &pipe_key_prefix_lower, "").non_empty_or(None)
            {
                if attack_path_str.starts_with("REF:") {
                    continue;
                }

                let attack_path_str = attack_path_str.replace('\\', "/");
                let attack_sample_path_relative = PathBuf::from(&attack_path_str);
                let mut pitch_tuning_cents: f32 = get_prop(
                    &format!("{}PitchTuning", pipe_key_prefix_upper),
                    &format!("{}pitchtuning", pipe_key_prefix_lower),
                    "0.0",
                )
                .parse()
                .unwrap_or(0.0);
                if original_tuning && pitch_tuning_cents.abs() <= 20.0 {
                    pitch_tuning_cents = 0.0;
                }

                let final_attack_path = match wav_converter::process_sample_file(
                    &attack_sample_path_relative,
                    &organ.base_path,
                    &organ.cache_path,
                    pitch_tuning_cents,
                    convert_to_16_bit,
                    target_sample_rate,
                ) {
                    Ok(path) => path,
                    Err(e) => {
                        log::warn!(
                            "GrandOrgue: Skipping Pipe {:?} due to sample error: {}",
                            attack_sample_path_relative,
                            e
                        );
                        continue;
                    }
                };

                let release_count: usize = get_prop(
                    &format!("{}ReleaseCount", pipe_key_prefix_upper),
                    &format!("{}releasecount", pipe_key_prefix_lower),
                    "0",
                )
                .parse()
                .unwrap_or(0);
                let mut releases = Vec::new();
                for r_idx in 1..=release_count {
                    let rel_key_upper = format!("{}Release{:03}", pipe_key_prefix_upper, r_idx);
                    let rel_key_lower = format!("{}release{:03}", pipe_key_prefix_lower, r_idx);

                    if let Some(rel_path_str) =
                        get_prop(&rel_key_upper, &rel_key_lower, "").non_empty_or(None)
                    {
                        if rel_path_str.starts_with("REF:") {
                            continue;
                        }

                        let rel_path_clean = rel_path_str.replace('\\', "/");
                        let rel_path_buf = PathBuf::from(&rel_path_clean);

                        let is_self_reference = rel_path_clean == attack_path_str;

                        if is_self_reference {
                            if let Ok(Some(extracted_path)) =
                                wav_converter::try_extract_release_sample(
                                    &rel_path_buf,
                                    &organ.base_path,
                                    &organ.cache_path,
                                    pitch_tuning_cents,
                                    convert_to_16_bit,
                                    target_sample_rate,
                                )
                            {
                                let max_time: i64 = get_prop(
                                    &format!("{}MaxKeyPressTime", rel_key_upper),
                                    &format!("{}maxkeypresstime", rel_key_lower),
                                    "-1",
                                )
                                .parse()
                                .unwrap_or(-1);
                                releases.push(ReleaseSample {
                                    path: extracted_path,
                                    max_key_press_time_ms: max_time,
                                    preloaded_bytes: None,
                                });
                            }
                        } else {
                            match wav_converter::process_sample_file(
                                &rel_path_buf,
                                &organ.base_path,
                                &organ.cache_path,
                                pitch_tuning_cents,
                                convert_to_16_bit,
                                target_sample_rate,
                            ) {
                                Ok(final_rel_path) => {
                                    let max_time: i64 = get_prop(
                                        &format!("{}MaxKeyPressTime", rel_key_upper),
                                        &format!("{}maxkeypresstime", rel_key_lower),
                                        "-1",
                                    )
                                    .parse()
                                    .unwrap_or(-1);
                                    releases.push(ReleaseSample {
                                        path: final_rel_path,
                                        max_key_press_time_ms: max_time,
                                        preloaded_bytes: None,
                                    });
                                }
                                Err(e) => {
                                    log::warn!(
                                        "GrandOrgue: Skipping release sample {:?} due to error: {}",
                                        rel_path_buf,
                                        e
                                    );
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
                    log::info!(
                        "GrandOrgue: No release samples defined for Pipe {:?}. Checking for embedded releases...",
                        attack_sample_path_relative
                    );
                    if let Ok(Some(extracted_path)) = wav_converter::try_extract_release_sample(
                        &attack_sample_path_relative,
                        &organ.base_path,
                        &organ.cache_path,
                        pitch_tuning_cents,
                        convert_to_16_bit,
                        target_sample_rate,
                    ) {
                        log::info!(
                            "Found embedded release sample for Pipe MIDI Note {}",
                            midi_note
                        );
                        releases.push(ReleaseSample {
                            path: extracted_path,
                            max_key_press_time_ms: -1,
                            preloaded_bytes: None,
                        });
                    }
                }

                pipes.insert(
                    midi_note,
                    Pipe {
                        attack_sample_path: final_attack_path,
                        gain_db: 0.0,
                        pitch_tuning_cents: 0.0,
                        swell_filters: Arc::default(),
                        voicing: Default::default(),
                        releases,
                        preloaded_bytes: None,
                    },
                );
            }
        }
        let harmonic_number = get_prop("HarmonicNumber", "harmonicnumber", "");
        let length = parse_length(&get_prop(
            "Pipe001HarmonicNumber",
            "pipe001harmonicnumber",
            &harmonic_number,
        ));
        let division_id = String::new();
        let perspective = plan.perspective_of(&id_str);
        ranks_map.insert(
            id_str.clone(),
            Rank {
                name,
                id_str,
                division_id,
                first_midi_note,
                pipe_count,
                gain_db,
                tracker_delay_ms,
                windchest_group_id,
                pipes,
                is_percussive,
                perspective,
                enclosures: Arc::default(),
                length,
                probes: Arc::default(),
            },
        );
    }

    log::info!("Scanning for Key Action noise pairs to merge...");

    let mut noise_pairs: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();

    for rank in ranks_map.values() {
        if rank.name.contains("Key action") {
            let name_lower = rank.name.to_lowercase();
            let base_name = if name_lower.ends_with(" attack") {
                rank.name[..rank.name.len() - 7].trim().to_string()
            } else if name_lower.ends_with(" release") {
                rank.name[..rank.name.len() - 8].trim().to_string()
            } else {
                rank.name.clone()
            };

            let entry = noise_pairs.entry(base_name).or_insert((None, None));
            if name_lower.contains("attack") {
                entry.0 = Some(rank.id_str.clone());
            } else if name_lower.contains("release") {
                entry.1 = Some(rank.id_str.clone());
            }
        }
    }

    let mut ranks_to_remove = Vec::new();

    for (base_name, (attack_id_opt, release_id_opt)) in noise_pairs {
        if let (Some(attack_id), Some(release_id)) = (attack_id_opt, release_id_opt) {
            log::info!(
                "Merging Noise Ranks: '{}' <- '{}' (Base: {})",
                attack_id,
                release_id,
                base_name
            );

            if let Some(mut release_rank) = ranks_map.remove(&release_id) {
                if let Some(attack_rank) = ranks_map.get_mut(&attack_id) {
                    attack_rank.name = base_name;

                    for (note, release_pipe) in release_rank.pipes.drain() {
                        if let Some(attack_pipe) = attack_rank.pipes.get_mut(&note) {
                            attack_pipe.releases.extend(release_pipe.releases);

                            attack_pipe.releases.sort_by_key(|r| {
                                if r.max_key_press_time_ms == -1 {
                                    i64::MAX
                                } else {
                                    r.max_key_press_time_ms
                                }
                            });
                        }
                    }
                }
                ranks_to_remove.push(release_id);
            }
        }
    }

    // Build Stops
    for (section_name, props) in conf.iter() {
        let get_prop = |key_upper: &str, key_lower: &str, default: &str| {
            props
                .get(key_upper)
                .or_else(|| props.get(key_lower))
                .and_then(|opt| opt.as_deref())
                .map(|s| s.to_string())
                .unwrap_or_else(|| default.to_string())
                .trim()
                .replace("__HASH__", "#")
                .to_string()
        };

        if section_name.to_lowercase().starts_with("stop") {
            let id_str = section_name
                .trim_start_matches("stop")
                .trim_start_matches("Stop")
                .to_string();
            let mut name = get_prop("Name", "name", "");

            if name.is_empty() || name.to_lowercase().contains("noise") {
                continue;
            }

            let rank_count: usize = get_prop("NumberOfRanks", "numberofranks", "0")
                .parse()
                .unwrap_or(0);
            let mut rank_ids = Vec::new();
            for i in 1..=rank_count {
                if let Some(rank_id) =
                    get_prop(&format!("Rank{:03}", i), &format!("rank{:03}", i), "")
                        .non_empty_or(None)
                {
                    rank_ids.push(rank_id.to_string());
                }
            }

            let rank_count: usize = get_prop("NumberOfRanks", "numberofranks", "0")
                .parse()
                .unwrap_or(0);
            let mut rank_ids = Vec::new();
            for i in 1..=rank_count {
                if let Some(rank_id) =
                    get_prop(&format!("Rank{:03}", i), &format!("rank{:03}", i), "")
                        .non_empty_or(None)
                {
                    rank_ids.push(rank_id.to_string());
                }
            }

            if rank_ids.is_empty() {
                if ranks_map.contains_key(&id_str) {
                    rank_ids.push(id_str.clone());
                }
            }

            if rank_ids.len() == 1 {
                if let Some(rank) = ranks_map.get(&rank_ids[0]) {
                    if rank.is_percussive {
                        name = rank.name.clone();
                    }
                }
            }
            if !rank_ids.is_empty() {
                let division_id = infer_division_from_name(&name);
                let is_key_noise = name.to_lowercase().contains("key action");
                stops_map.insert(
                    id_str.clone(),
                    Stop {
                        name,
                        id_str,
                        rank_ids,
                        division_id,
                        is_key_noise,
                        ..Default::default()
                    },
                );
            }
        }
    }

    let mut stops: Vec<Stop> = stops_map.into_values().collect();
    stops.sort_by(|a, b| a.id_str.cmp(&b.id_str));
    organ.stops = stops;
    organ.ranks = ranks_map;
    organ.windchest_groups = windchest_groups_map;
    organ.tremulants = tremulants_map;
    organ.perspectives = plan.perspectives;

    build_console(&conf, &mut organ);

    Ok(organ)
}

pub(crate) type Props = HashMap<String, Option<String>>;
pub(crate) type Ini = HashMap<String, Props>;

/// Reads a property, tolerating the lower-cased keys some INI parsers emit.
pub(crate) fn prop(props: &Props, key: &str) -> Option<String> {
    props
        .get(key)
        .or_else(|| props.get(&key.to_lowercase()))
        .and_then(|v| v.as_deref())
        .map(|v| v.trim().replace("__HASH__", "#"))
        .filter(|v| !v.is_empty())
}

fn prop_num<T: std::str::FromStr>(props: &Props, key: &str, default: T) -> T {
    prop(props, key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

pub(crate) fn prop_flag(props: &Props, key: &str) -> bool {
    prop(props, key).is_some_and(|v| v.eq_ignore_ascii_case("Y"))
}

pub(crate) fn section<'a>(conf: &'a Ini, name: &str) -> Option<&'a Props> {
    conf.get(name).or_else(|| conf.get(&name.to_lowercase()))
}

/// "7", "007" and "-007" all name object 007; the sign carries on/off.
fn object_ref(value: &str) -> Option<(String, bool)> {
    let value = value.trim();
    let (digits, on) = match value.strip_prefix('-') {
        Some(rest) => (rest, false),
        None => (value.strip_prefix('+').unwrap_or(value), true),
    };
    let n: u32 = digits.parse().ok()?;
    Some((format!("{:03}", n), on))
}

/// Reads a numbered list such as `Stop001=..`, `Stop002=..` (count in `count_key`).
fn numbered_list(props: &Props, count_key: &str, item_prefix: &str) -> Vec<(String, bool)> {
    let count: usize = prop_num(props, count_key, 0);
    (1..=count)
        .filter_map(|i| prop(props, &format!("{}{:03}", item_prefix, i)))
        .filter_map(|v| object_ref(&v))
        .collect()
}

/// Reads which switches an element follows, if it does.
fn read_switch_logic(props: &Props, index: &HashMap<String, usize>) -> Option<SwitchLogic> {
    let function = match prop(props, "Function")?.trim().to_lowercase().as_str() {
        "and" => SwitchFunction::And,
        "or" => SwitchFunction::Or,
        "not" => SwitchFunction::Not,
        "nand" => SwitchFunction::Nand,
        "nor" => SwitchFunction::Nor,
        "xor" => SwitchFunction::Xor,
        _ => return None, // "Input"
    };
    let ids = if function == SwitchFunction::Not {
        // Has exactly one switch and no count
        vec![object_ref(&prop(props, "Switch001")?)?]
    } else {
        numbered_list(props, "SwitchCount", "Switch")
    };
    let switches: Vec<usize> = ids
        .iter()
        .filter_map(|(id, _)| index.get(id).copied())
        .collect();
    (!switches.is_empty()).then_some(SwitchLogic { function, switches })
}

/// Builds the console model (manuals, divisions, couplers, enclosures,
/// combinations, stop-to-rank key mapping) from the definition.
///
/// Stops, couplers and tremulants can follow switches, which can follow others.
fn build_console(conf: &Ini, organ: &mut Organ) {
    let Some(organ_sec) = section(conf, "Organ") else {
        return;
    };
    let has_pedals = prop_flag(organ_sec, "HasPedals");
    let manual_count: usize = prop_num(organ_sec, "NumberOfManuals", 0);

    let stop_index: HashMap<String, usize> = organ
        .stops
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id_str.clone(), i))
        .collect();

    // --- Manuals and their divisions ---
    struct ManualLists {
        number: usize,
        stops: Vec<String>,
        couplers: Vec<String>,
        tremulants: Vec<String>,
        switches: Vec<String>,
        divisionals: Vec<String>,
        first_midi: i32,
        first_logical: i32,
        logical_count: i32,
    }
    let mut manual_lists: Vec<ManualLists> = Vec::new();
    let first_manual = if has_pedals { 0 } else { 1 };
    for number in first_manual..=manual_count {
        let Some(sec) = section(conf, &format!("Manual{:03}", number)) else {
            continue;
        };
        let name = prop(sec, "Name").unwrap_or_else(|| format!("Manual {}", number));
        let first_midi: i32 = prop_num(sec, "FirstAccessibleKeyMIDINoteNumber", 36);
        let first_logical: i32 = prop_num(sec, "FirstAccessibleKeyLogicalKeyNumber", 1);
        let key_count: u8 = prop_num(
            sec,
            "NumberOfAccessibleKeys",
            prop_num(sec, "NumberOfLogicalKeys", 61u8),
        );
        let lists = ManualLists {
            number,
            stops: numbered_list(sec, "NumberOfStops", "Stop").into_iter().map(|r| r.0).collect(),
            couplers: numbered_list(sec, "NumberOfCouplers", "Coupler")
                .into_iter()
                .map(|r| r.0)
                .collect(),
            tremulants: numbered_list(sec, "NumberOfTremulants", "Tremulant")
                .into_iter()
                .map(|r| r.0)
                .collect(),
            switches: numbered_list(sec, "NumberOfSwitches", "Switch")
                .into_iter()
                .map(|r| r.0)
                .collect(),
            divisionals: numbered_list(sec, "NumberOfDivisionals", "Divisional")
                .into_iter()
                .map(|r| r.0)
                .collect(),
            first_midi,
            first_logical,
            logical_count: prop_num(
                sec,
                "NumberOfLogicalKeys",
                first_logical - 1 + key_count as i32,
            ),
        };

        let stop_indices: Vec<usize> = lists
            .stops
            .iter()
            .filter_map(|id| stop_index.get(id).copied())
            .collect();
        // Tremulants of a division: those listed on the manual plus those
        // acting on the windchests a good part of its stops stand on (a
        // single stop borrowed from another division does not count).
        let mut tremulant_ids = lists.tremulants.clone();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for &si in &stop_indices {
            let mut ids: Vec<String> = Vec::new();
            for rank_id in &organ.stops[si].rank_ids {
                let wc = organ
                    .ranks
                    .get(rank_id)
                    .and_then(|r| r.windchest_group_id.as_ref())
                    .and_then(|id| windchest(organ, id));
                for t in wc.map(|w| w.tremulant_ids.clone()).unwrap_or_default() {
                    ids.push(object_ref(&t).map(|r| r.0).unwrap_or(t));
                }
            }
            ids.sort();
            ids.dedup();
            for id in ids {
                *counts.entry(id).or_default() += 1;
            }
        }
        let mut from_chests: Vec<String> = counts
            .into_iter()
            .filter(|(_, count)| count * 4 >= stop_indices.len())
            .map(|(id, _)| id)
            .collect();
        from_chests.sort();
        for id in from_chests {
            if !tremulant_ids.contains(&id) {
                tremulant_ids.push(id);
            }
        }

        let division_index = organ.divisions.len();
        organ.divisions.push(Division {
            id: format!("{:03}", number),
            name: name.clone(),
            stop_indices,
            tremulant_ids,
        });
        let midi_input: u8 = prop_num(sec, "MIDIInputNumber", 0);
        organ.manuals.push(Manual {
            id: format!("{:03}", number),
            short_name: name.clone(),
            name,
            is_pedal: has_pedals && number == 0,
            is_added: false,
            first_midi_note: first_midi.clamp(0, 127) as u8,
            key_count,
            division_indices: vec![division_index],
            midi_channel_hint: (1..=16).contains(&midi_input).then(|| midi_input - 1),
        });
        manual_lists.push(lists);
    }
    if organ.manuals.is_empty() {
        return;
    }
    let manual_by_number: HashMap<usize, usize> = manual_lists
        .iter()
        .enumerate()
        .map(|(i, m)| (m.number, i))
        .collect();

    // --- Couplers ---
    let mut coupler_index: HashMap<String, usize> = HashMap::new();
    for (source, lists) in manual_lists.iter().enumerate() {
        for id in &lists.couplers {
            let Some(sec) = section(conf, &format!("Coupler{}", id)) else {
                continue;
            };
            let unison_off = prop_flag(sec, "UnisonOff");
            let dest_number: usize = prop_num(sec, "DestinationManual", lists.number);
            let Some(&dest) = manual_by_number.get(&dest_number) else {
                continue;
            };
            let key_shift: i16 = prop_num(sec, "DestinationKeyshift", 0);
            let kind = match prop(sec, "CouplerType")
                .map(|t| t.to_lowercase())
                .as_deref()
            {
                Some("bass") => CouplerKind::Bass,
                Some("melody") => CouplerKind::Melody,
                _ => CouplerKind::Normal,
            };
            let chains_to =
                |what: &str| prop_flag(sec, &format!("CoupleToSubsequent{}Couplers", what));
            let chain_filter = ChainFilter {
                unison: chains_to("UnisonIntermanual"),
                upward_intermanual: chains_to("UpwardIntermanual"),
                downward_intermanual: chains_to("DownwardIntermanual"),
                upward_intramanual: chains_to("UpwardIntramanual"),
                downward_intramanual: chains_to("DownwardIntramanual"),
            };
            let chains = kind == CouplerKind::Normal
                && !unison_off
                && chain_filter != ChainFilter::default();
            let mut name = prop(sec, "Name").unwrap_or_default();
            let generic = name.is_empty()
                || name
                    .to_lowercase()
                    .strip_prefix("coupler")
                    .is_some_and(|rest| rest.trim().chars().all(|c| c.is_ascii_digit()));
            if generic {
                name = if unison_off {
                    format!("{} unison off", organ.manuals[source].name)
                } else {
                    let pitch = match key_shift {
                        0 => String::new(),
                        12 => " 4'".to_string(),
                        -12 => " 16'".to_string(),
                        n => format!(" {:+}", n),
                    };
                    let kind = match kind {
                        CouplerKind::Normal => "",
                        CouplerKind::Bass => " bass",
                        CouplerKind::Melody => " melody",
                    };
                    format!(
                        "{} / {}{}{}",
                        organ.manuals[dest].name, organ.manuals[source].name, pitch, kind
                    )
                };
            }
            // The range counts from the first key of the manual if it starts
            // below, and keys that the manual doesn't have aren't coupled.
            let first_key = lists.first_midi - lists.first_logical + 1;
            let first_note = prop_num(sec, "FirstMIDINoteNumber", 0)
                .max(first_key)
                .clamp(0, 127);
            let count = match prop_num(sec, "NumberOfKeys", 0) {
                0 => 127,
                n => n,
            };
            let end = (first_note + count).min(first_key + lists.logical_count);
            coupler_index.insert(id.clone(), organ.couplers.len());
            organ.couplers.push(Coupler {
                id: id.clone(),
                name,
                source_manual: source,
                dest_division: organ.manuals[dest].division_indices[0],
                key_shift,
                first_note: first_note as u8,
                key_count: (end - first_note).clamp(1, 127) as u8,
                kind,
                chain_manual: chains.then_some(dest),
                chain_filter: chains.then_some(chain_filter),
                unison_off,
                default_engaged: prop_flag(sec, "DefaultToEngaged"),
                follows: None,
                knob: None,
            });
        }
    }

    // --- Enclosures (attached to windchests) ---
    let enclosure_count: usize = prop_num(organ_sec, "NumberOfEnclosures", 0);
    let mut enclosure_index: HashMap<String, usize> = HashMap::new();
    for i in 1..=enclosure_count {
        let id = format!("{:03}", i);
        let Some(sec) = section(conf, &format!("Enclosure{}", id)) else {
            continue;
        };
        let min_percent: f32 = prop_num(sec, "AmpMinimumLevel", 0.0);
        enclosure_index.insert(id.clone(), organ.enclosures.len());
        organ.enclosures.push(Enclosure {
            name: prop(sec, "Name").unwrap_or_else(|| format!("Enclosure {}", i)),
            id,
            min_level: (min_percent / 100.0).clamp(0.0, 1.0),
            ..Default::default()
        });
    }
    if !organ.enclosures.is_empty() {
        let mut windchest_enclosures: HashMap<String, Arc<[usize]>> = HashMap::new();
        for (name, sec) in conf.iter() {
            let lower = name.to_lowercase();
            let Some(id) = lower.strip_prefix("windchestgroup") else {
                continue;
            };
            let enclosures = numbered_list(sec, "NumberOfEnclosures", "Enclosure")
                .iter()
                .filter_map(|(enc, _)| enclosure_index.get(enc).copied())
                .collect();
            windchest_enclosures.insert(id.to_string(), enclosures);
        }
        for rank in organ.ranks.values_mut() {
            if let Some(wc) = &rank.windchest_group_id {
                let wc = object_ref(wc).map(|r| r.0).unwrap_or_else(|| wc.clone());
                rank.enclosures = windchest_enclosures.get(&wc).cloned().unwrap_or_default();
            }
        }
    }

    // --- Switches and what follows them ---
    let mut switch_sections: Vec<(String, &Props)> = conf
        .iter()
        .filter_map(|(name, sec)| {
            let number = name.to_lowercase().strip_prefix("switch")?.to_string();
            Some((object_ref(&number)?.0, sec))
        })
        .collect();
    switch_sections.sort_by(|a, b| a.0.cmp(&b.0));
    let switch_index: HashMap<String, usize> = switch_sections
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (id.clone(), i))
        .collect();
    organ.switches = switch_sections
        .iter()
        .map(|(id, sec)| Switch {
            id: id.clone(),
            name: prop(sec, "Name").unwrap_or_else(|| format!("Switch {}", id)),
            follows: read_switch_logic(sec, &switch_index),
            manual: manual_lists.iter().position(|m| m.switches.contains(id)),
            default_engaged: prop_flag(sec, "DefaultToEngaged"),
            cancel_state: match prop_num(sec, "GCState", 0) {
                -1 => None,
                state => Some(state == 1),
            },
            ..Default::default()
        })
        .collect();
    let read_logic = |name: String| read_switch_logic(section(conf, &name)?, &switch_index);
    for stop in &mut organ.stops {
        stop.follows = read_logic(format!("Stop{}", stop.id_str));
    }
    for coupler in &mut organ.couplers {
        coupler.follows = read_logic(format!("Coupler{}", coupler.id));
        coupler.default_engaged &= coupler.follows.is_none();
    }
    for (id, tremulant) in &mut organ.tremulants {
        tremulant.follows = read_logic(format!("Tremulant{}", id));
    }
    organ.assign_knobs();

    let mut elements: Vec<(String, ConsoleElement)> = Vec::new();
    for (i, stop) in organ.stops.iter().enumerate() {
        elements.push((format!("Stop{}", stop.id_str), ConsoleElement::Stop(i)));
    }
    for (i, coupler) in organ.couplers.iter().enumerate() {
        elements.push((format!("Coupler{}", coupler.id), ConsoleElement::Coupler(i)));
    }
    for id in organ.tremulants.keys() {
        elements.push((
            format!("Tremulant{}", id),
            ConsoleElement::Tremulant(id.clone()),
        ));
    }
    for (i, switch) in organ.switches.iter().enumerate() {
        elements.push((format!("Switch{}", switch.id), ConsoleElement::Switch(i)));
    }
    for (name, element) in elements {
        let is_excluded = |key: &str| {
            section(conf, &name).is_some_and(|sec| prop(sec, key).is_some() && !prop_flag(sec, key))
        };
        if is_excluded("StoreInGeneral") {
            organ.unstored_in_generals.insert(element.clone());
        }
        if is_excluded("StoreInDivisional") {
            organ.unstored_in_divisionals.insert(element);
        }
    }

    // --- Stop defaults and key-to-pipe mapping ---
    for (manual_idx, lists) in manual_lists.iter().enumerate() {
        let _ = manual_idx;
        for id in &lists.stops {
            let Some(&si) = stop_index.get(id) else {
                continue;
            };
            let Some(sec) = section(conf, &format!("Stop{}", id)) else {
                continue;
            };
            if prop_flag(sec, "DefaultToEngaged") && organ.stops[si].follows.is_none() {
                organ.stops[si].default_engaged = true;
            }
            let rank_count: usize = prop_num(sec, "NumberOfRanks", 0);
            if rank_count == 0 || !organ.stops[si].links.is_empty() {
                continue; // stop with its own pipes: played at pitch
            }
            let stop_first_key: i32 = prop_num(sec, "FirstAccessiblePipeLogicalKeyNumber", 1);
            let stop_first_pipe: i32 = prop_num(sec, "FirstAccessiblePipeLogicalPipeNumber", 1);
            let accessible: i32 = prop_num(sec, "NumberOfAccessiblePipes", 0);
            let mut links = Vec::new();
            for r in 1..=rank_count {
                let key = format!("Rank{:03}", r);
                let Some(rank_id) = prop(sec, &key) else {
                    continue;
                };
                let Some(rank) = organ.ranks.get(&rank_id) else {
                    continue;
                };
                let rank_first_pipe: i32 = prop_num(sec, &format!("{}FirstPipeNumber", key), 1);
                let rank_first_key: i32 =
                    prop_num(sec, &format!("{}FirstAccessibleKeyNumber", key), 1);
                let mut count: i32 = prop_num(sec, &format!("{}PipeCount", key), 0);
                if count <= 0 {
                    count = rank.pipe_count as i32 - (rank_first_pipe - 1);
                }
                if accessible > 0 {
                    count = count.min(stop_first_pipe + accessible - rank_first_key);
                }
                // Key n (MIDI) is stop key s = n - first_midi + first_logical
                // - stop_first_key + stop_first_pipe; the rank starts at
                // s == rank_first_key with its pipe `rank_first_pipe`.
                let first_note = rank_first_key - stop_first_pipe + stop_first_key
                    - lists.first_logical
                    + lists.first_midi;
                let offset = rank.first_midi_note as i32 + rank_first_pipe - 1 - first_note;
                if count <= 0 || !(0..=127).contains(&first_note) {
                    continue;
                }
                links.push(StopRankLink {
                    rank_id,
                    note_offset: offset as i16,
                    first_note: first_note as u8,
                    key_count: count.min(127) as u8,
                    alt: None,
                });
            }
            organ.stops[si].links = links;
        }
    }

    // --- Combinations ---
    let state_list = |sec: &Props,
                      count_key: &str,
                      number_prefix: &str,
                      manual_prefix: Option<&str>,
                      pick: &dyn Fn(usize, &str) -> Option<ConsoleElement>|
     -> Vec<(ConsoleElement, bool)> {
        let count: usize = prop_num(sec, count_key, 0);
        let mut out = Vec::new();
        for i in 1..=count {
            let Some((reference, on)) =
                prop(sec, &format!("{}{:03}", number_prefix, i)).and_then(|v| object_ref(&v))
            else {
                continue;
            };
            let manual_number: usize = manual_prefix
                .map(|p| prop_num(sec, &format!("{}{:03}", p, i), 0))
                .unwrap_or(0);
            if let Some(element) = pick(manual_number, &reference) {
                out.push((element, on));
            }
        }
        out
    };
    // References inside combinations are positions in the owning manual's lists.
    let nth = |list: &[String], reference: &str| -> Option<String> {
        let n: usize = reference.parse().ok()?;
        list.get(n.checked_sub(1)?).cloned()
    };
    let manual_stop = |manual_number: usize, reference: &str| -> Option<ConsoleElement> {
        let lists = &manual_lists[*manual_by_number.get(&manual_number)?];
        let id = nth(&lists.stops, reference)?;
        stop_index.get(&id).map(|&i| ConsoleElement::Stop(i))
    };
    let manual_coupler = |manual_number: usize, reference: &str| -> Option<ConsoleElement> {
        let lists = &manual_lists[*manual_by_number.get(&manual_number)?];
        let id = nth(&lists.couplers, reference)?;
        coupler_index.get(&id).map(|&i| ConsoleElement::Coupler(i))
    };
    let organ_tremulant = |_: usize, reference: &str| -> Option<ConsoleElement> {
        organ
            .tremulants
            .contains_key(reference)
            .then(|| ConsoleElement::Tremulant(reference.to_string()))
    };
    let organ_switch =
        |_: usize, reference: &str| switch_index.get(reference).map(|&i| ConsoleElement::Switch(i));

    let mut combinations = Vec::new();
    let general_count: usize = prop_num(organ_sec, "NumberOfGenerals", 0);
    for i in 1..=general_count {
        let id = format!("{:03}", i);
        let Some(sec) = section(conf, &format!("General{}", id)) else {
            continue;
        };
        let mut elements = state_list(sec, "NumberOfStops", "StopNumber", Some("StopManual"), &manual_stop);
        elements.extend(state_list(
            sec,
            "NumberOfCouplers",
            "CouplerNumber",
            Some("CouplerManual"),
            &manual_coupler,
        ));
        elements.extend(state_list(
            sec,
            "NumberOfTremulants",
            "TremulantNumber",
            None,
            &organ_tremulant,
        ));
        elements.extend(state_list(sec, "NumberOfSwitches", "SwitchNumber", None, &organ_switch));
        if !elements.is_empty() {
            combinations.push(Combination {
                name: prop(sec, "Name").unwrap_or_else(|| format!("General {}", i)),
                id: format!("G{}", id),
                kind: CombinationKind::General,
                elements,
            });
        }
    }
    for (manual_idx, lists) in manual_lists.iter().enumerate() {
        let number = lists.number;
        for id in &lists.divisionals {
            let Some(sec) = section(conf, &format!("Divisional{}", id)) else {
                continue;
            };
            let own_stop = |_: usize, r: &str| manual_stop(number, r);
            let own_coupler = |_: usize, r: &str| manual_coupler(number, r);
            let own_tremulant = |_: usize, r: &str| {
                nth(&lists.tremulants, r).and_then(|id| organ_tremulant(0, &id))
            };
            let own_switch =
                |_: usize, r: &str| nth(&lists.switches, r).and_then(|id| organ_switch(0, &id));
            let mut elements = state_list(sec, "NumberOfStops", "Stop", None, &own_stop);
            elements.extend(state_list(sec, "NumberOfCouplers", "Coupler", None, &own_coupler));
            elements.extend(state_list(
                sec,
                "NumberOfTremulants",
                "Tremulant",
                None,
                &own_tremulant,
            ));
            elements.extend(state_list(sec, "NumberOfSwitches", "Switch", None, &own_switch));
            if !elements.is_empty() {
                combinations.push(Combination {
                    name: prop(sec, "Name").unwrap_or_else(|| format!("Divisional {}", id)),
                    id: format!("D{}", id),
                    kind: CombinationKind::Divisional(manual_idx),
                    elements,
                });
            }
        }
    }
    organ.combinations = combinations;

    // --- Panels of the graphical console ---
    let refs = ConsoleRefs {
        manuals: manual_lists
            .iter()
            .zip(&organ.manuals)
            .map(|(lists, manual)| ManualRefs {
                number: lists.number,
                stops: lists.stops.clone(),
                couplers: lists.couplers.clone(),
                divisionals: lists.divisionals.clone(),
                first_midi: lists.first_midi,
                key_count: manual.key_count as i32,
            })
            .collect(),
    };
    organ.console_graphics = build_panels(conf, organ, &refs);
}

/// The windchest group that a rank names, with or without zeros in front.
pub(crate) fn windchest<'a>(organ: &'a Organ, id: &str) -> Option<&'a WindchestGroup> {
    organ.windchest_groups.get(id).or_else(|| {
        let normalized = object_ref(id)?.0;
        organ.windchest_groups.get(&normalized)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    const ODF: &str = r#"; Synthetic test organ
[Organ]
ChurchName=Test Church
NumberOfManuals=1
HasPedals=N
NumberOfRanks=1
NumberOfTremulants=1
NumberOfWindchestGroups=1

[Manual001]
Name=Great
NumberOfLogicalKeys=61
FirstAccessibleKeyLogicalKeyNumber=1
FirstAccessibleKeyMIDINoteNumber=36
NumberOfAccessibleKeys=61
NumberOfStops=2
Stop001=001
Stop002=002

[WindchestGroup001]
Name=Main chest
NumberOfTremulants=1
Tremulant001=001

[Tremulant001]
Name=Tremulant
Period=250
StartRate=50
StopRate=30
AmpModDepth=6
SwitchCount=0

[Rank001]
Name=Principal 8
FirstAccessiblePipeLogicalKeyNumber=1
NumberOfLogicalPipes=3
AmplitudeLevel=50
WindchestGroup=001
Pipe001=samples\p1.wav
Pipe001ReleaseCount=1
Pipe001Release001=samples\r1.wav
Pipe001Release001MaxKeyPressTime=200
Pipe002=samples\p2.wav
Pipe002PitchTuning=50
Pipe003=samples\p#3.wav

[Stop001]
Name=HW Principal 8'
NumberOfRanks=1
Rank001=001

[Stop002]
Name=Flute 4'
FirstAccessiblePipeLogicalKeyNumber=13
NumberOfLogicalPipes=2
Pipe001=samples\p1.wav
Pipe002=samples\p2.wav

[Stop003]
Name=Blower noise
NumberOfLogicalPipes=1
Pipe001=samples\p1.wav
"#;

    fn load_fixture() -> (TempDir, Organ) {
        load_definition(ODF)
    }

    fn load_definition(odf: &str) -> (TempDir, Organ) {
        let dir = TempDir::new("go");
        let samples_dir = dir.path().join("samples");
        std::fs::create_dir_all(&samples_dir).unwrap();
        for name in ["p1.wav", "p2.wav", "p#3.wav", "r1.wav"] {
            let samples = sine(48000, 1, 440.0, 0.5, 4800, 0.0);
            write_wav(
                &samples_dir.join(name),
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
        let organ = load_grandorgue_common(
            "TestOrgan",
            odf,
            dir.path().to_path_buf(),
            dir.path().join("cache"),
            false,
            false,
            48000,
            &None,
            &PerspectiveSelection::Primary,
            |_| Ok(()),
        )
        .unwrap();
        (dir, organ)
    }

    #[test]
    fn a_windchest_can_stand_in_several_enclosures() {
        let boxes = "NumberOfEnclosures=2\nEnclosure001=002\nEnclosure002=001\n";
        let odf = ODF
            .replace("[Organ]\n", "[Organ]\nNumberOfEnclosures=2\n")
            .replace("Name=Main chest\n", &format!("Name=Main chest\n{}", boxes))
            + "\n[Enclosure001]\nName=Swell\n\n[Enclosure002]\nName=General\n";
        let (_dir, organ) = load_definition(&odf);
        assert_eq!(*organ.ranks["001"].enclosures, [1, 0]);

        let (_dir, organ) = load_fixture();
        assert!(organ.ranks["001"].enclosures.is_empty());
    }

    #[test]
    fn parses_stops_ranks_and_pipes() {
        let (dir, organ) = load_fixture();
        assert_eq!(organ.name, "TestOrgan");

        // The noise stop is filtered, the other two are sorted by id.
        let names: Vec<&str> = organ.stops.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["HW Principal 8'", "Flute 4'"]);
        assert_eq!(organ.stops[0].rank_ids, ["001"]);
        assert_eq!(organ.stops[0].division_id, "HW");
        // A stop with its own pipes acts as its own rank.
        assert_eq!(organ.stops[1].rank_ids, ["002"]);
        assert_eq!(organ.stops[1].division_id, "");

        let rank = &organ.ranks["001"];
        assert_eq!(rank.name, "Principal 8");
        assert_eq!(rank.first_midi_note, 36);
        assert_eq!(rank.pipe_count, 3);
        assert!((rank.gain_db - (-6.0206)).abs() < 1e-3);
        assert_eq!(rank.windchest_group_id.as_deref(), Some("001"));
        let mut notes: Vec<u8> = rank.pipes.keys().copied().collect();
        notes.sort();
        assert_eq!(notes, [36, 37, 38]);

        // Untuned sample at the target rate is used in place.
        let p1 = &rank.pipes[&36];
        assert_eq!(p1.attack_sample_path, dir.path().join("samples/p1.wav"));
        assert_eq!(p1.releases.len(), 1);
        assert_eq!(p1.releases[0].max_key_press_time_ms, 200);
        // A pitch-tuned pipe is converted into the cache.
        let p2 = &rank.pipes[&37];
        assert!(p2.attack_sample_path.starts_with(dir.path().join("cache")));
        assert!(p2.attack_sample_path.exists());
        // '#' in file names survives the comment sanitising.
        assert_eq!(
            rank.pipes[&38].attack_sample_path,
            dir.path().join("samples/p#3.wav")
        );

        let stop_rank = &organ.ranks["002"];
        assert_eq!(stop_rank.first_midi_note, 48);
        let mut notes: Vec<u8> = stop_rank.pipes.keys().copied().collect();
        notes.sort();
        assert_eq!(notes, [48, 49]);
    }

    #[test]
    fn parses_tremulants_and_windchests() {
        let (_dir, organ) = load_fixture();
        let trem = &organ.tremulants["001"];
        assert_eq!(trem.name, "Tremulant");
        assert_eq!(trem.period, 250.0);
        assert_eq!(trem.start_rate, 50.0);
        assert_eq!(trem.stop_rate, 30.0);
        assert_eq!(trem.amp_mod_depth, 6.0);
        let wc = &organ.windchest_groups["001"];
        assert_eq!(wc.name, "Main chest");
        assert_eq!(wc.tremulant_ids, ["001"]);
        let (_dir, organ) = load_definition(&ODF.replace("Tremulant001=001", "Tremulant001=1"));
        assert_eq!(organ.windchest_groups["001"].tremulant_ids, ["001"]);
    }

    #[test]
    fn infers_division_prefixes() {
        assert_eq!(infer_division_from_name("HW Principal 8'"), "HW");
        assert_eq!(infer_division_from_name("P  Subbass 16'"), "P");
        assert_eq!(infer_division_from_name("Pos. Gedackt"), "Pos");
        assert_eq!(infer_division_from_name("Principal 8'"), "");
    }

    #[test]
    fn couplers_keep_to_the_keys_of_their_manual() {
        let range = |manual: &str, lines: &str| {
            let odf = format!(
                "[Organ]\nNumberOfManuals=1\nHasPedals=N\n\
                 [Manual001]\nNumberOfCouplers=1\nCoupler001=001\n{}\n\
                 [Coupler001]\nDestinationManual=1\n{}\n",
                manual, lines
            );
            let conf = inistr!(&odf);
            let mut organ = Organ::default();
            build_console(&conf, &mut organ);
            (organ.couplers[0].first_note, organ.couplers[0].key_count)
        };
        let usual = "FirstAccessibleKeyMIDINoteNumber=36\nNumberOfLogicalKeys=61";
        assert_eq!(range(usual, ""), (36, 61));
        assert_eq!(range(usual, "NumberOfKeys=30"), (36, 30));
        assert_eq!(
            range(usual, "FirstMIDINoteNumber=48\nNumberOfKeys=12"),
            (48, 12)
        );
        assert_eq!(
            range(usual, "FirstMIDINoteNumber=90\nNumberOfKeys=61"),
            (90, 7)
        );

        // An octave more on both sides that can only be reached by couplers
        let extended = "FirstAccessibleKeyMIDINoteNumber=36\nNumberOfAccessibleKeys=61\n\
                        FirstAccessibleKeyLogicalKeyNumber=13\nNumberOfLogicalKeys=85";
        assert_eq!(range(extended, ""), (24, 85));
    }

    #[test]
    fn stops_follow_their_switches() {
        let conf = inistr!(
            "[Organ]\nNumberOfManuals=1\nHasPedals=N\n\
             [Manual001]\nNumberOfStops=3\nStop001=001\nStop002=002\nStop003=003\n\
             NumberOfSwitches=2\nSwitch001=002\nSwitch002=003\n\
             [Stop001]\nFunction=And\nSwitchCount=2\nSwitch001=005\nSwitch002=001\n\
             [Stop002]\nFunction=And\nSwitchCount=2\nSwitch001=003\nSwitch002=001\n\
             [Stop003]\nFunction=Nor\nSwitchCount=2\nSwitch001=002\nSwitch002=003\nDefaultToEngaged=Y\n\
             [Switch001]\nName=Blower\nDefaultToEngaged=Y\nGCState=-1\nStoreInGeneral=N\n\
             [Switch002]\nName=Aeoline\nGCState=0\n\
             [Switch003]\nName=Vox coelestis\n\
             [Switch004]\nFunction=Not\nSwitch001=3\n\
             [Switch005]\nFunction=And\nSwitchCount=2\nSwitch001=002\nSwitch002=4\n"
        );
        let stop = |id: &str| Stop {
            id_str: id.to_string(),
            ..Default::default()
        };
        let mut organ = Organ {
            stops: vec![stop("001"), stop("002"), stop("003")],
            ..Default::default()
        };
        build_console(&conf, &mut organ);

        let blower = &organ.switches[0];
        assert!(blower.default_engaged && blower.cancel_state.is_none());
        assert_eq!(blower.manual, None);
        let aeoline = &organ.switches[1];
        assert_eq!(
            (aeoline.manual, aeoline.cancel_state),
            (Some(0), Some(false))
        );
        let inverted = organ.switches[3].follows.as_ref().unwrap();
        assert_eq!(
            (inverted.function, &*inverted.switches),
            (SwitchFunction::Not, &[2][..])
        );
        let knobs: Vec<_> = organ.stops.iter().map(|s| s.knob).collect();
        assert_eq!(knobs, [Some(1), Some(2), None]);
        assert_eq!(organ.shared_switches, [0]);
        assert_eq!(organ.blower, Some(0));
        // It doesn't have to be called like that if all but the noises need it
        organ.switches[0].name = "Motor".to_string();
        assert_eq!(organ.find_blower(), None);
        organ.stops[2].is_key_noise = true;
        assert_eq!(organ.find_blower(), Some(0));
        organ.switches[0].name = "Blower noise".to_string();
        organ.stops[0].follows = None;
        assert_eq!(organ.find_blower(), None);
        let unstored = HashSet::from([ConsoleElement::Switch(0)]);
        assert_eq!(organ.unstored_in_generals, unstored);
        assert!(organ.unstored_in_divisionals.is_empty());
        // Only the switches decide
        assert!(!organ.stops[2].default_engaged);
    }

    #[test]
    fn coupler_types_and_chains_are_read() {
        let coupler = |lines: &str| {
            let odf = format!(
                "[Organ]\nNumberOfManuals=2\nHasPedals=N\n\
                 [Manual001]\nName=Great\nNumberOfCouplers=1\nCoupler001=001\n\
                 [Manual002]\nName=Swell\n\
                 [Coupler001]\nDestinationManual=2\n{}\n",
                lines
            );
            let conf = inistr!(&odf);
            let mut organ = Organ::default();
            build_console(&conf, &mut organ);
            organ.couplers.remove(0)
        };
        let chained = "CoupleToSubsequentUnisonIntermanualCouplers=Y\n\
                       CoupleToSubsequentDownwardIntramanualCouplers=Y";

        let normal = coupler(chained);
        assert_eq!(
            (normal.kind, normal.chain_manual),
            (CouplerKind::Normal, Some(1))
        );
        let filter = ChainFilter {
            unison: true,
            downward_intramanual: true,
            ..Default::default()
        };
        assert_eq!(normal.chain_filter, Some(filter));
        assert_eq!(coupler("").chain_manual, None);

        // GrandOrgue ignores the chains of these
        let bass = coupler(&format!("CouplerType=Bass\n{}", chained));
        assert_eq!((bass.kind, bass.chain_manual), (CouplerKind::Bass, None));
        assert_eq!(bass.name, "Swell / Great bass");
        let melody = coupler("CouplerType=Melody\nDestinationKeyshift=12");
        assert_eq!(melody.name, "Swell / Great 4' melody");
        assert_eq!(
            coupler(&format!("UnisonOff=Y\n{}", chained)).chain_manual,
            None
        );
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn images_of_an_archive_are_unpacked_next_to_the_samples() {
        use std::io::Write;
        let dir = crate::test_support::TempDir::new("go-zip");
        let zip_path = dir.path().join("organ.orgue");
        let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in [
            ("Images/Console/Back.PNG", "picture"),
            ("Images/stop.bmp", "bitmap"),
            ("Pedal/036-C.wav", "sample"),
            ("organ.organ", "definition"),
        ] {
            writer.start_file(name, options).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap();

        let out = dir.path().join("out");
        fs::create_dir_all(out.join("Images")).unwrap();
        // A file that was unpacked after the archive changed is kept as it is.
        fs::write(out.join("Images/stop.bmp"), "kept").unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        extract_images(&mut archive, &zip_path, SystemTime::now(), &out);

        assert_eq!(fs::read_to_string(out.join("Images/Console/Back.PNG")).unwrap(), "picture");
        assert_eq!(fs::read_to_string(out.join("Images/stop.bmp")).unwrap(), "kept");
        assert!(!out.join("Pedal").exists());
        assert!(!out.join("organ.organ").exists());

        // The archive was replaced
        std::thread::sleep(std::time::Duration::from_millis(30));
        fs::copy(&zip_path, dir.path().join("new.orgue")).unwrap();
        fs::rename(dir.path().join("new.orgue"), &zip_path).unwrap();
        extract_images(&mut archive, &zip_path, SystemTime::now(), &out);
        assert_eq!(
            fs::read_to_string(out.join("Images/stop.bmp")).unwrap(),
            "bitmap"
        );
    }

    #[test]
    fn archives_only_write_into_their_folder() {
        for path in ["a.wav", "Pedal/Subbass 16/036-C.wav", "./a.wav"] {
            assert!(stays_inside(Path::new(path)), "{path}");
        }
        for path in ["../a.wav", "Pedal/../../a.wav", "/tmp/a.wav"] {
            assert!(!stays_inside(Path::new(path)), "{path}");
        }
    }
}
