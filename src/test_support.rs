//! Helpers shared by the unit tests: synthetic sample files, a small fixture
//! organ, and golden-file comparison.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::organ::{
    Organ, Pipe, PreloadedSample, Rank, ReleaseSample, Stop, Tremulant, WindchestGroup,
};
use crate::wav_converter;

static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A temporary directory that is removed when dropped.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let n = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "rusty-pipes-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Description of a WAV file to synthesise.
pub struct WavSpec<'a> {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits: u16,
    /// Interleaved samples in -1.0..1.0.
    pub samples: &'a [f32],
    /// Optional loop (start frame, end frame exclusive) written as a `smpl` chunk.
    pub loop_points: Option<(u32, u32)>,
    /// Optional cue marker positions (frames) written as a `cue ` chunk.
    pub cues: &'a [u32],
}

pub fn write_wav(path: &Path, spec: &WavSpec) {
    let bytes_per_sample = (spec.bits / 8) as usize;
    let mut data = Vec::with_capacity(spec.samples.len() * bytes_per_sample);
    for &s in spec.samples {
        let s = s.clamp(-1.0, 1.0);
        match spec.bits {
            16 => data.extend_from_slice(&((s * 32767.0).round() as i16).to_le_bytes()),
            24 => {
                let v = (s * 8388607.0).round() as i32;
                data.extend_from_slice(&v.to_le_bytes()[..3]);
            }
            32 => data.extend_from_slice(&s.to_le_bytes()),
            other => panic!("unsupported bit depth {}", other),
        }
    }

    let mut chunks: Vec<u8> = Vec::new();
    let mut push_chunk = |id: &[u8; 4], body: &[u8]| {
        chunks.extend_from_slice(id);
        chunks.extend_from_slice(&(body.len() as u32).to_le_bytes());
        chunks.extend_from_slice(body);
        if body.len() % 2 == 1 {
            chunks.push(0);
        }
    };

    let mut fmt = Vec::new();
    let format_tag: u16 = if spec.bits == 32 { 3 } else { 1 };
    let block_align = spec.channels * spec.bits / 8;
    fmt.extend_from_slice(&format_tag.to_le_bytes());
    fmt.extend_from_slice(&spec.channels.to_le_bytes());
    fmt.extend_from_slice(&spec.sample_rate.to_le_bytes());
    fmt.extend_from_slice(&(spec.sample_rate * block_align as u32).to_le_bytes());
    fmt.extend_from_slice(&block_align.to_le_bytes());
    fmt.extend_from_slice(&spec.bits.to_le_bytes());
    push_chunk(b"fmt ", &fmt);

    if let Some((start, end)) = spec.loop_points {
        let mut smpl = Vec::new();
        let header: [u32; 9] = [
            0,
            0,
            1_000_000_000 / spec.sample_rate,
            60,
            0,
            0,
            0,
            1,
            0,
        ];
        for v in header {
            smpl.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0u32, 0, start, end, 0, 0] {
            smpl.extend_from_slice(&v.to_le_bytes());
        }
        push_chunk(b"smpl", &smpl);
    }

    if !spec.cues.is_empty() {
        let mut cue = Vec::new();
        cue.extend_from_slice(&(spec.cues.len() as u32).to_le_bytes());
        for (i, &pos) in spec.cues.iter().enumerate() {
            cue.extend_from_slice(&(i as u32 + 1).to_le_bytes());
            cue.extend_from_slice(&pos.to_le_bytes());
            cue.extend_from_slice(b"data");
            cue.extend_from_slice(&0u32.to_le_bytes());
            cue.extend_from_slice(&0u32.to_le_bytes());
            cue.extend_from_slice(&pos.to_le_bytes());
        }
        push_chunk(b"cue ", &cue);
    }

    push_chunk(b"data", &data);

    let mut file = fs::File::create(path).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(chunks.len() as u32 + 4).to_le_bytes())
        .unwrap();
    file.write_all(b"WAVE").unwrap();
    file.write_all(&chunks).unwrap();
}

/// Interleaved sine. `decay` is an exponential decay rate per second (0 = none).
pub fn sine(
    sample_rate: u32,
    channels: u16,
    freq: f32,
    amp: f32,
    frames: usize,
    decay: f32,
) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * channels as usize);
    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        let env = (-decay * t).exp();
        let v = (std::f32::consts::TAU * freq * t).sin() * amp * env;
        for ch in 0..channels {
            // Slightly different level per channel so channel swaps are caught.
            out.push(if ch == 0 { v } else { v * 0.8 });
        }
    }
    out
}

pub const FIXTURE_RATE: u32 = 16_000;
pub const FIXTURE_NOTES: [u8; 4] = [60, 62, 64, 67];

/// How the fixture organ's samples reach the engine.
#[derive(Clone, Copy, PartialEq)]
pub enum FixtureMode {
    /// Everything in RAM (`--precache`).
    Precached,
    /// Attack heads preloaded, the rest streamed from disk by loader threads.
    Streaming,
}

fn note_freq(note: u8, rank: usize) -> f32 {
    // Rank 2 sounds an octave higher so the two stops are distinguishable.
    440.0 * 2f32.powf((note as f32 - 69.0) / 12.0) * (rank as f32 + 1.0) * 0.5
}

/// Builds a two-stop organ out of synthetic samples inside `dir`.
/// Stop "Stop A" -> rank 001 (windchest 001, tremulant 001), "Stop B" -> rank 002.
pub fn build_fixture_organ(dir: &Path, mode: FixtureMode) -> Organ {
    let mut ranks = HashMap::new();

    for rank_idx in 0..2usize {
        let mut pipes = HashMap::new();
        for &note in &FIXTURE_NOTES {
            let freq = note_freq(note, rank_idx);
            let attack_path = dir.join(format!("r{}_a{}.wav", rank_idx, note));
            let release_path = dir.join(format!("r{}_r{}.wav", rank_idx, note));

            // Rank 0 is mono 16-bit, rank 1 stereo 24-bit, to cover both readers.
            let (channels, bits) = if rank_idx == 0 { (1, 16) } else { (2, 24) };
            let attack = sine(FIXTURE_RATE, channels, freq, 0.4, 6000, 0.0);
            write_wav(
                &attack_path,
                &WavSpec {
                    sample_rate: FIXTURE_RATE,
                    channels,
                    bits,
                    samples: &attack,
                    loop_points: Some((2000, 5200)),
                    cues: &[],
                },
            );
            let release = sine(FIXTURE_RATE, 2, freq, 0.4, 5000, 12.0);
            write_wav(
                &release_path,
                &WavSpec {
                    sample_rate: FIXTURE_RATE,
                    channels: 2,
                    bits: 16,
                    samples: &release,
                    loop_points: None,
                    cues: &[],
                },
            );

            // Same construction as `Organ::run_parallel_precache` (whole
            // sample in memory) and `Organ::preload_attack_samples` (only
            // the first frames, the rest streamed from disk).
            let preload = |path: &PathBuf| -> Arc<PreloadedSample> {
                match mode {
                    FixtureMode::Precached => {
                        let (samples, meta) =
                            wav_converter::load_sample_as_f32(path, FIXTURE_RATE).unwrap();
                        let channels = meta.channel_count.max(1) as usize;
                        let frames = samples.len() / channels;
                        Arc::new(PreloadedSample::new(
                            Arc::new(samples),
                            channels,
                            frames,
                            meta.loop_info,
                        ))
                    }
                    FixtureMode::Streaming => {
                        let head =
                            wav_converter::load_sample_head(path, FIXTURE_RATE, 512).unwrap();
                        let (total_frames, loop_info) = crate::wav::read_sample_info(path).unwrap();
                        Arc::new(PreloadedSample::new(Arc::new(head), 2, total_frames, loop_info))
                    }
                }
            };
            let attack_preload = Some(preload(&attack_path));
            let release_preload = Some(preload(&release_path));

            pipes.insert(
                note,
                Pipe {
                    attack_sample_path: attack_path,
                    gain_db: 0.0,
                    pitch_tuning_cents: 0.0,
                    swell_filters: Arc::default(),
                    voicing: Default::default(),
                    releases: vec![ReleaseSample {
                        path: release_path,
                        max_key_press_time_ms: -1,
                        preloaded_bytes: release_preload,
                    }],
                    preloaded_bytes: attack_preload,
                },
            );
        }

        let id = format!("{:03}", rank_idx + 1);
        ranks.insert(
            id.clone(),
            Rank {
                name: format!("Rank {}", rank_idx + 1),
                id_str: id,
                division_id: String::new(),
                first_midi_note: FIXTURE_NOTES[0],
                pipe_count: FIXTURE_NOTES.len(),
                gain_db: if rank_idx == 0 { 0.0 } else { -6.0 },
                tracker_delay_ms: 0,
                windchest_group_id: if rank_idx == 0 {
                    Some("001".to_string())
                } else {
                    None
                },
                pipes,
                is_percussive: false,
                perspective: None,
                enclosures: Arc::default(),
                length: None,
                probes: Arc::default(),
            },
        );
    }

    let mut windchest_groups = HashMap::new();
    windchest_groups.insert(
        "001".to_string(),
        WindchestGroup {
            name: "Main".to_string(),
            id_str: "001".to_string(),
            tremulant_ids: vec!["001".to_string()],
        },
    );
    let mut tremulants = HashMap::new();
    tremulants.insert(
        "001".to_string(),
        Tremulant {
            name: "Tremulant".to_string(),
            id_str: "001".to_string(),
            period: 200.0,
            start_rate: 8.0,
            stop_rate: 8.0,
            amp_mod_depth: 30.0,
            ..Default::default()
        },
    );

    Organ {
        name: "Fixture".to_string(),
        stops: vec![
            Stop {
                name: "Stop A".to_string(),
                id_str: "001".to_string(),
                rank_ids: vec!["001".to_string()],
                division_id: String::new(),
                ..Default::default()
            },
            Stop {
                name: "Stop B".to_string(),
                id_str: "002".to_string(),
                rank_ids: vec!["002".to_string()],
                division_id: String::new(),
                ..Default::default()
            },
        ],
        ranks,
        windchest_groups,
        tremulants,
        base_path: dir.to_path_buf(),
        cache_path: dir.to_path_buf(),
        ..Default::default()
    }
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(format!("{}.f32", name))
}

/// Statistics of a comparison against a golden file.
#[derive(Debug)]
pub struct GoldenDiff {
    pub max_abs: f32,
    pub rms: f32,
}

/// Compares `actual` to the stored golden data. With `UPDATE_GOLDEN=1` the
/// golden file is (re)written instead.
pub fn assert_matches_golden(name: &str, actual: &[f32], max_abs_tol: f32, rms_tol: f32) {
    let path = golden_path(name);
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
        write_golden(&path, actual);
        return;
    }
    assert!(
        path.exists(),
        "missing golden file {:?}; run with UPDATE_GOLDEN=1",
        path
    );
    assert_matches_golden_file(&path, actual, max_abs_tol, rms_tol);
}

pub fn write_golden(path: &Path, data: &[f32]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytemuck::cast_slice::<f32, u8>(data)).unwrap();
}

pub fn assert_matches_golden_file(path: &Path, actual: &[f32], max_abs_tol: f32, rms_tol: f32) {
    let bytes = fs::read(path).unwrap();
    let expected: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    assert_eq!(
        expected.len(),
        actual.len(),
        "golden {:?}: length differs",
        path
    );
    let diff = diff_stats(&expected, actual);
    println!("golden {:?}: {:?}", path.file_name().unwrap(), diff);
    assert!(
        diff.max_abs <= max_abs_tol && diff.rms <= rms_tol,
        "golden {:?} mismatch: {:?} (tolerance max {} rms {})",
        path,
        diff,
        max_abs_tol,
        rms_tol
    );
}

pub fn diff_stats(a: &[f32], b: &[f32]) -> GoldenDiff {
    let mut max_abs = 0.0f32;
    let mut sum_sq = 0.0f64;
    for (x, y) in a.iter().zip(b) {
        let d = (x - y).abs();
        max_abs = max_abs.max(d);
        sum_sq += (d as f64) * (d as f64);
    }
    GoldenDiff {
        max_abs,
        rms: (sum_sq / a.len().max(1) as f64).sqrt() as f32,
    }
}

pub fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / samples.len().max(1) as f64).sqrt()
        as f32
}

/// Estimates the dominant frequency of a mono signal from zero crossings.
pub fn estimate_freq(samples: &[f32], sample_rate: u32) -> f32 {
    let mut first = None;
    let mut last = 0.0f64;
    let mut count = 0usize;
    for i in 1..samples.len() {
        if samples[i - 1] < 0.0 && samples[i] >= 0.0 {
            let frac = (-samples[i - 1] / (samples[i] - samples[i - 1])) as f64;
            let pos = (i - 1) as f64 + frac;
            if first.is_none() {
                first = Some(pos);
            } else {
                count += 1;
            }
            last = pos;
        }
    }
    match first {
        Some(f) if count > 0 => (count as f64 * sample_rate as f64 / (last - f)) as f32,
        _ => 0.0,
    }
}
