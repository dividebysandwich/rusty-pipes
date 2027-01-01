//! Offline renders of the audio engine compared against known-good output.
//!
//! The golden files under `tests/golden/` were produced by the engine as it
//! was before the v2 dependency upgrade. Regenerate with `UPDATE_GOLDEN=1`
//! only when a change in sound is intended.

use std::sync::{Arc, Mutex, mpsc};

use crate::TuiMessage;
use crate::app::AppMessage;
use crate::audio_engine::AudioEngine;
use crate::organ::Organ;
use crate::test_support::*;

const BLOCK: usize = 128;
const MAX_ABS_TOL: f32 = 1e-4;
const RMS_TOL: f32 = 2e-5;

pub struct Harness {
    pub engine: AudioEngine,
    _tui_rx: mpsc::Receiver<TuiMessage>,
    pub out: Vec<f32>,
}

impl Harness {
    pub fn new(organ: Organ, sample_rate: u32, gain: f32) -> Self {
        let (tui_tx, tui_rx) = mpsc::channel();
        let engine = AudioEngine::new(
            Arc::new(organ),
            sample_rate,
            BLOCK,
            gain,
            256,
            28,
            tui_tx,
            Arc::new(Mutex::new(None)),
        );
        let mut engine = engine;
        engine.set_offline();
        Self {
            engine,
            _tui_rx: tui_rx,
            out: Vec::new(),
        }
    }

    pub fn send(&mut self, msg: AppMessage) {
        self.engine.handle_message(msg);
    }

    pub fn render(&mut self, blocks: usize) {
        for _ in 0..blocks {
            self.engine.start_pending_notes();
            self.engine.wait_until_voices_ready();
            let block = self.engine.process_block();
            self.out.extend_from_slice(block);
        }
    }
}

fn on(note: u8, stop: &str) -> AppMessage {
    AppMessage::NoteOn(note, 100, stop.to_string())
}

fn off(note: u8, stop: &str) -> AppMessage {
    AppMessage::NoteOff(note, stop.to_string())
}

fn fixture(mode: FixtureMode) -> (TempDir, Harness) {
    let dir = TempDir::new("engine");
    let organ = build_fixture_organ(dir.path(), mode);
    let harness = Harness::new(organ, FIXTURE_RATE, 0.5);
    (dir, harness)
}

fn single_note(mode: FixtureMode) -> Vec<f32> {
    let (_dir, mut h) = fixture(mode);
    h.render(2);
    h.send(on(60, "Stop A"));
    h.render(60); // long enough to wrap the loop several times
    h.send(off(60, "Stop A"));
    h.render(40);
    h.out
}

#[test]
fn single_note_precached() {
    let out = single_note(FixtureMode::Precached);
    assert!(rms(&out) > 0.01, "render is silent");
    assert_matches_golden("single_note", &out, MAX_ABS_TOL, RMS_TOL);
}

#[test]
fn single_note_streaming_matches_precached() {
    // The streaming path (preloaded head + disk loader) must produce the
    // same audio as the in-memory path.
    let out = single_note(FixtureMode::Streaming);
    assert_matches_golden("single_note", &out, MAX_ABS_TOL, RMS_TOL);
}

#[test]
fn silence_after_release_tail() {
    let (_dir, mut h) = fixture(FixtureMode::Precached);
    h.send(on(60, "Stop A"));
    h.render(10);
    h.send(off(60, "Stop A"));
    h.render(80);
    assert_eq!(h.engine.voice_count(), 0, "voices should have ended");
    let tail = &h.out[h.out.len() - BLOCK * 2..];
    assert!(tail.iter().all(|s| *s == 0.0));
}

#[test]
fn chord_two_stops() {
    let (_dir, mut h) = fixture(FixtureMode::Precached);
    for n in [60, 64, 67] {
        h.send(on(n, "Stop A"));
    }
    h.render(10);
    for n in [60, 62] {
        h.send(on(n, "Stop B"));
    }
    h.render(30);
    h.send(off(64, "Stop A"));
    h.send(off(60, "Stop B"));
    h.render(20);
    h.send(AppMessage::AllNotesOff);
    h.render(40);
    assert_matches_golden("chord_two_stops", &h.out, MAX_ABS_TOL, RMS_TOL);
}

#[test]
fn tremulant_on_off() {
    let (_dir, mut h) = fixture(FixtureMode::Precached);
    h.send(on(62, "Stop A"));
    h.send(on(62, "Stop B")); // rank without tremulant stays on the fast path
    h.render(10);
    h.send(AppMessage::SetTremulantActive("001".to_string(), true));
    h.render(60);
    h.send(AppMessage::SetTremulantActive("001".to_string(), false));
    h.render(30);
    h.send(off(62, "Stop A"));
    h.send(off(62, "Stop B"));
    h.render(30);
    assert_matches_golden("tremulant_on_off", &h.out, MAX_ABS_TOL, RMS_TOL);
}

#[test]
fn reverb_and_gain() {
    let (dir, mut h) = fixture(FixtureMode::Precached);

    // Synthetic impulse response: a few decaying taps, stereo.
    let mut ir = vec![0.0f32; 3000 * 2];
    for (tap, level) in [(0usize, 1.0f32), (400, 0.6), (1100, -0.4), (2500, 0.25)] {
        ir[tap * 2] = level;
        ir[tap * 2 + 1] = level * 0.7;
    }
    let ir_path = dir.path().join("ir.wav");
    write_wav(
        &ir_path,
        &WavSpec {
            sample_rate: FIXTURE_RATE,
            channels: 2,
            bits: 16,
            samples: &ir,
            loop_points: None,
            cues: &[],
        },
    );
    h.engine.load_ir_blocking(&ir_path);
    h.send(AppMessage::SetReverbWetDry(0.4));

    h.send(on(67, "Stop A"));
    h.render(30);
    h.send(AppMessage::SetGain(0.25));
    h.render(20);
    h.send(off(67, "Stop A"));
    h.render(50);
    assert_matches_golden("reverb_and_gain", &h.out, MAX_ABS_TOL, RMS_TOL);
}

#[test]
fn note_off_before_start_is_cancelled() {
    // A note released before the engine got to start it must never sound.
    let (_dir, mut h) = fixture(FixtureMode::Precached);
    h.send(on(60, "Stop A"));
    h.send(off(60, "Stop A"));
    h.render(10);
    assert_eq!(h.engine.voice_count(), 0);
    assert!(h.out.iter().all(|s| *s == 0.0));
}

/// Fixture organ with the compass widened (by aliasing existing samples)
/// so that many voices can sound at once.
fn bench_organ(dir: &std::path::Path) -> Organ {
    let mut organ = build_fixture_organ(dir, FixtureMode::Precached);
    for rank in organ.ranks.values_mut() {
        let src: Vec<u8> = rank.pipes.keys().copied().collect();
        for n in 0..100u8 {
            if !rank.pipes.contains_key(&n) {
                let p = &rank.pipes[&src[n as usize % src.len()]];
                let alias = crate::organ::Pipe {
                    attack_sample_path: p.attack_sample_path.clone(),
                    gain_db: p.gain_db,
                    pitch_tuning_cents: 0.0,
                    releases: Vec::new(),
                    preloaded_bytes: None,
                };
                rank.pipes.insert(n, alias);
            }
        }
    }
    organ
}

/// Mixing-loop throughput. Run with:
/// `cargo test --release -j 4 bench_engine -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_engine() {
    let dir = TempDir::new("bench");
    for (label, tremulant) in [("fast path", false), ("tremulant path", true)] {
        let mut h = Harness::new(bench_organ(dir.path()), FIXTURE_RATE, 0.1);
        for n in 0..100u8 {
            h.send(on(n, "Stop A"));
            h.send(on(n, "Stop B"));
        }
        if tremulant {
            h.send(AppMessage::SetTremulantActive("001".to_string(), true));
        }
        // Let all 200 voices start (throttled per block).
        h.render(20);
        assert_eq!(h.engine.voice_count(), 200);

        let blocks = 3000;
        let mut spent = std::time::Duration::ZERO;
        for _ in 0..blocks {
            h.engine.wait_until_voices_ready();
            let t = std::time::Instant::now();
            std::hint::black_box(h.engine.process_block());
            spent += t.elapsed();
        }
        println!(
            "bench_engine [{}]: {:.1} us/block (200 voices, {} frames)",
            label,
            spent.as_secs_f64() * 1e6 / blocks as f64,
            BLOCK
        );
    }
}

/// Renders a fixed passage on a real sample set and compares it with a
/// previous render, to catch regressions the synthetic fixture cannot.
///
/// `RUSTY_PIPES_TEST_ORGAN=/path/to/x.organ RUSTY_PIPES_TEST_GOLDEN=/dir \
///   cargo test --release -j 4 real_organ_render -- --ignored --nocapture`
///
/// The first run writes `<dir>/<organ>.f32`; later runs compare against it.
/// Only GrandOrgue directory organs are supported, and the organ's converted
/// sample cache in the user's config directory is reused.
#[test]
#[ignore]
fn real_organ_render() {
    let Ok(organ_path) = std::env::var("RUSTY_PIPES_TEST_ORGAN") else {
        println!("RUSTY_PIPES_TEST_ORGAN not set, skipping");
        return;
    };
    let golden_dir = std::env::var("RUSTY_PIPES_TEST_GOLDEN").expect("RUSTY_PIPES_TEST_GOLDEN");
    let organ_path = std::path::PathBuf::from(organ_path);
    let rate = 48000;
    let organ =
        crate::organ_grandorgue::load_grandorgue_dir(&organ_path, false, true, rate, &None)
            .unwrap();
    let stops: Vec<String> = organ.stops.iter().map(|s| s.name.clone()).collect();
    assert!(!stops.is_empty());
    println!("{} stops, {} ranks", stops.len(), organ.ranks.len());
    let tremulants: Vec<String> = {
        let mut t: Vec<String> = organ.tremulants.keys().cloned().collect();
        t.sort();
        t
    };

    let mut h = Harness::new(organ, rate, 0.3);
    // Spread the passage over the whole stop list.
    let picks: Vec<&String> = stops.iter().step_by((stops.len() / 8).max(1)).collect();
    for (i, stop) in picks.iter().enumerate() {
        for n in [36 + (i as u8 % 12), 48, 55, 60, 64, 67, 72] {
            h.send(AppMessage::NoteOn(n, 100, (*stop).clone()));
        }
        h.render(40);
    }
    for t in &tremulants {
        h.send(AppMessage::SetTremulantActive(t.clone(), true));
    }
    h.render(200);
    for (i, stop) in picks.iter().enumerate() {
        if i % 2 == 0 {
            for n in [48, 60, 67] {
                h.send(AppMessage::NoteOff(n, (*stop).clone()));
            }
        }
    }
    h.render(150);
    h.send(AppMessage::AllNotesOff);
    h.render(300);

    assert!(rms(&h.out) > 0.001, "render is silent");
    let name = organ_path.file_stem().unwrap().to_string_lossy().to_string();
    let golden = std::path::Path::new(&golden_dir).join(format!("{}.f32", name));
    if golden.exists() {
        // Voices are summed in hash-map order, so allow float rounding noise.
        assert_matches_golden_file(&golden, &h.out, 1e-4, 2e-5);
    } else {
        write_golden(&golden, &h.out);
        println!("wrote {:?} ({} frames)", golden, h.out.len() / 2);
    }
}
