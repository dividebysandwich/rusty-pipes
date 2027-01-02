//! Offline renders of the audio engine compared against known-good output.
//!
//! The golden files under `tests/golden/` were produced by the engine as it
//! was before the v2 dependency upgrade. Regenerate with `UPDATE_GOLDEN=1`
//! only when a change in sound is intended.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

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
    tui_rx: mpsc::Receiver<TuiMessage>,
    pub out: Vec<f32>,
}

impl Harness {
    pub fn new(organ: Organ, sample_rate: u32, gain: f32) -> Self {
        Self::with_pairs(organ, sample_rate, gain, 1)
    }

    pub fn with_pairs(organ: Organ, sample_rate: u32, gain: f32, pair_count: usize) -> Self {
        let (tui_tx, tui_rx) = mpsc::channel();
        let engine = AudioEngine::new(
            Arc::new(organ),
            sample_rate,
            BLOCK,
            pair_count,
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
            tui_rx,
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

/// The stops of the fixture organ.
fn index_of(stop: &str) -> usize {
    match stop {
        "Stop A" => 0,
        "Stop B" => 1,
        other => panic!("no such stop: {other}"),
    }
}

fn on(note: u8, stop: &str) -> AppMessage {
    AppMessage::NoteOn(note, 100, index_of(stop))
}

fn off(note: u8, stop: &str) -> AppMessage {
    AppMessage::NoteOff(note, index_of(stop))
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
fn reverb_can_be_switched_off_and_reports_files_it_cannot_use() {
    let (dir, mut h) = fixture(FixtureMode::Precached);
    let choose = |h: &mut Harness, file: Option<PathBuf>| {
        h.send(AppMessage::SetReverbIr(file));
        for _ in 0..200 {
            h.render(1);
            thread::sleep(Duration::from_millis(1));
        }
    };
    let good = dir.path().join("good.wav");
    write_wav(
        &good,
        &WavSpec {
            sample_rate: FIXTURE_RATE,
            channels: 1,
            bits: 16,
            samples: &[0.9, 0.5, 0.2],
            loop_points: None,
            cues: &[],
        },
    );
    let broken = dir.path().join("broken.flac");
    std::fs::write(&broken, "no sound").unwrap();

    h.send(AppMessage::SetReverbWetDry(0.4));
    choose(&mut h, Some(good.clone()));
    assert!(h.engine.has_reverb());

    // Also while another file is still loading, and when the mix is moved afterwards
    h.send(AppMessage::SetReverbIr(Some(good.clone())));
    choose(&mut h, None);
    h.send(AppMessage::SetReverbWetDry(0.9));
    assert!(!h.engine.has_reverb());

    choose(&mut h, Some(good));
    choose(&mut h, Some(broken.clone()));
    assert!(!h.engine.has_reverb());
    let failed = h.tui_rx.try_iter().find_map(|msg| match msg {
        TuiMessage::ReverbFailed(path, _) => Some(path),
        _ => None,
    });
    assert_eq!(failed, Some(broken));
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
                    swell_filters: Arc::default(),
                    voicing: Default::default(),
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
    for (label, tremulant, closed) in [
        ("fast path", false, false),
        ("tremulant path", true, false),
        ("closed swell box", false, true),
        ("closed swell box and tremulant", true, true),
    ] {
        let mut organ = bench_organ(dir.path());
        organ.enclosures = vec![Enclosure::default()];
        for rank in organ.ranks.values_mut() {
            rank.enclosures = [0].into();
            for pipe in rank.pipes.values_mut() {
                pipe.swell_filters = [(0, SwellFilter::new(200.0, 1400.0, 6.0))].into();
            }
        }
        let mut h = Harness::new(organ, FIXTURE_RATE, 0.1);
        if closed {
            h.send(AppMessage::SetEnclosurePosition(0, 0.0));
        }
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
        crate::organ_grandorgue::load_grandorgue_dir(
            &organ_path,
            false,
            true,
            rate,
            &None,
        )
            .unwrap();
    let stops: Vec<usize> = (0..organ.stops.len()).collect();
    assert!(!stops.is_empty());
    println!("{} stops, {} ranks", stops.len(), organ.ranks.len());
    let tremulants: Vec<String> = {
        let mut t: Vec<String> = organ.tremulants.keys().cloned().collect();
        t.sort();
        t
    };

    let mut h = Harness::new(organ, rate, 0.3);
    // Spread the passage over the whole stop list.
    let picks: Vec<&usize> = stops.iter().step_by((stops.len() / 8).max(1)).collect();
    for (i, stop) in picks.iter().enumerate() {
        for n in [36 + (i as u8 % 12), 48, 55, 60, 64, 67, 72] {
            h.send(AppMessage::NoteOn(n, 100, **stop));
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
                h.send(AppMessage::NoteOff(n, **stop));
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

// --- Console features: rank links, perspectives, enclosures ---

use crate::organ::{AltRank, Enclosure, Perspective, StopRankLink, SwellFilter};

/// Renders `note` held on `stop` for a while and then released.
fn render_note(organ: Organ, setup: &[AppMessage], stop: &str, note: u8) -> Vec<f32> {
    let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
    for msg in setup {
        h.send(match msg {
            AppMessage::SetEnclosureLevel(i, l) => AppMessage::SetEnclosureLevel(*i, *l),
            AppMessage::SetEnclosurePosition(i, p) => AppMessage::SetEnclosurePosition(*i, *p),
            AppMessage::SetTremulantActive(id, on) => {
                AppMessage::SetTremulantActive(id.clone(), *on)
            }
            AppMessage::SetPipePitch(i, steps) => AppMessage::SetPipePitch(*i, *steps),
            AppMessage::SetPipeTone(i, decibels) => AppMessage::SetPipeTone(*i, *decibels),
            AppMessage::SetPipeDelays(on) => AppMessage::SetPipeDelays(*on),
            AppMessage::SetWindValve(link, opening) => AppMessage::SetWindValve(*link, *opening),
            _ => unreachable!(),
        });
    }
    h.render(2); // lets level changes finish their one-block ramp
    h.send(on(note, stop));
    h.render(30);
    h.send(off(note, stop));
    h.render(40);
    h.out
}

fn plain(stop: &str, note: u8) -> Vec<f32> {
    let dir = TempDir::new("plain");
    render_note(
        build_fixture_organ(dir.path(), FixtureMode::Precached),
        &[],
        stop,
        note,
    )
}

fn assert_same(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    let d = diff_stats(a, b);
    assert!(d.max_abs < 1e-6, "renders differ: {:?}", d);
    assert!(rms(a) > 0.01, "render is silent");
}

#[test]
fn stops_with_the_same_name_play_their_own_pipes() {
    let dir = TempDir::new("same-name");
    let mut organ = build_fixture_organ(dir.path(), FixtureMode::Precached);
    organ.stops[1].name = organ.stops[0].name.clone();
    let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
    h.send(on(64, "Stop A"));
    h.send(on(64, "Stop B"));
    h.render(4);
    h.send(off(64, "Stop B"));
    h.render(200);
    let both = h.out.len();
    h.send(off(64, "Stop A"));
    h.render(200);
    // The first one sounds on until it is released itself
    assert!(rms(&h.out[both / 2..both]) > 0.001 && rms(&h.out[h.out.len() - 1000..]) < 1e-4);
}

#[test]
fn stop_links_apply_key_range_and_transposition() {
    let dir = TempDir::new("links");
    let mut organ = build_fixture_organ(dir.path(), FixtureMode::Precached);
    organ.stops[0].links = vec![
        StopRankLink {
            first_note: 60,
            key_count: 3,
            ..StopRankLink::simple("001")
        },
        StopRankLink {
            first_note: 63,
            note_offset: -3,
            ..StopRankLink::simple("002")
        },
    ];
    let make = || {
        let mut o = build_fixture_organ(dir.path(), FixtureMode::Precached);
        o.stops[0].links = organ.stops[0].links.clone();
        o
    };
    // Key 60 is inside the first link only: rank 001 at pitch.
    assert_same(&render_note(make(), &[], "Stop A", 60), &plain("Stop A", 60));
    // Key 67 is handled by the second link: rank 002, three semitones down.
    assert_same(&render_note(make(), &[], "Stop A", 67), &plain("Stop B", 64));
    // Key 63 maps to pipe 60 of rank 002.
    assert_same(&render_note(make(), &[], "Stop A", 63), &plain("Stop B", 60));
}

/// Stop A has a pipe of both perspectives, each with a box for its level.
fn organ_with_perspectives(dir: &TempDir) -> Organ {
    let mut organ = build_fixture_organ(dir.path(), FixtureMode::Precached);
    for (index, rank) in ["001", "002"].into_iter().enumerate() {
        organ.perspectives.push(Perspective {
            id: index.to_string(),
            loaded: true,
            ..Default::default()
        });
        organ.enclosures.push(Enclosure::default());
        let rank = organ.ranks.get_mut(rank).unwrap();
        rank.perspective = Some(index);
        rank.enclosures = [index].into();
    }
    organ.stops[0].links = vec![StopRankLink::simple("001"), StopRankLink::simple("002")];
    organ
}

#[test]
fn a_perspective_joins_in_once_after_the_tremulant_was_switched() {
    let dir = TempDir::new("persp-trem");
    let mut organ = organ_with_perspectives(&dir);
    let mut tremmed = organ_with_perspectives(&dir).ranks.remove("001").unwrap();
    tremmed.id_str = "003".into();
    organ.ranks.insert("003".into(), tremmed);
    organ.stops[0].links[0].alt = Some(AltRank {
        rank_id: "003".into(),
        tremulant_id: "001".into(),
    });
    let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
    h.send(AppMessage::SetEnclosureLevel(1, 0.0));
    h.send(on(62, "Stop A"));
    h.render(4);
    h.send(AppMessage::SetTremulantActive("001".into(), true));
    h.render(4);
    let voice_count = h.engine.voice_count();
    h.send(AppMessage::SetEnclosureLevel(1, 1.0));
    h.render(4);
    assert_eq!(h.engine.voice_count(), voice_count + 1);
}

/// What a pair of outputs plays.
fn of_pair(out: &[f32], pair: usize, pair_count: usize) -> Vec<f32> {
    let frames = out.chunks_exact(pair_count * 2);
    frames
        .flat_map(|frame| frame[pair * 2..pair * 2 + 2].to_vec())
        .collect()
}

#[test]
fn perspectives_mix_by_level() {
    let dir = TempDir::new("persp");
    let front = plain("Stop A", 62);
    let rear = plain("Stop B", 62);
    let render = |level: f32| {
        let level = [AppMessage::SetEnclosureLevel(1, level)];
        render_note(organ_with_perspectives(&dir), &level, "Stop A", 62)
    };
    assert_same(&render(0.0), &front);
    let expected: Vec<f32> = front.iter().zip(&rear).map(|(f, r)| f + 0.5 * r).collect();
    assert_same(&render(0.5), &expected);
}

#[test]
fn each_perspective_has_its_own_outputs() {
    let dir = TempDir::new("persp-pairs");
    let render = |pairs: [usize; 2]| {
        let organ = organ_with_perspectives(&dir);
        let mut h = Harness::with_pairs(organ, FIXTURE_RATE, 0.5, 3);
        for (index, pair) in pairs.into_iter().enumerate() {
            h.send(AppMessage::SetPerspectivePair(index, pair));
        }
        h.render(30); // until they have moved
        h.out.clear();
        h.send(on(62, "Stop A"));
        h.render(30);
        h.out
    };
    let alone = |stop: &str| {
        let (_dir, mut h) = fixture(FixtureMode::Precached);
        h.send(on(62, stop));
        h.render(30);
        h.out
    };
    let (front, rear) = (alone("Stop A"), alone("Stop B"));
    let assert_pairs = |out: &[f32], expected: [Option<&[f32]>; 3]| {
        for (pair, expected) in expected.into_iter().enumerate() {
            let played = of_pair(out, pair, 3);
            match expected {
                Some(expected) => assert_same(&played, expected),
                None => assert!(played.iter().all(|sample| *sample == 0.0)),
            }
        }
    };
    assert_pairs(&render([0, 1]), [Some(&front), Some(&rear), None]);
    assert_pairs(&render([2, 0]), [Some(&rear), None, Some(&front)]);
}

#[test]
fn a_perspective_joins_in_when_it_is_turned_up() {
    let dir = TempDir::new("persp-join");
    let mut h = Harness::new(organ_with_perspectives(&dir), FIXTURE_RATE, 0.5);
    h.send(AppMessage::SetEnclosureLevel(1, 0.0));
    h.send(on(62, "Stop A"));
    h.send(on(64, "Stop A"));
    h.render(4);
    assert_eq!(
        h.engine.voice_count(),
        2,
        "what is turned off costs nothing"
    );

    // Only the key that is still held gets the other pipe, and only once
    h.send(AppMessage::SetEnclosureLevel(1, 0.5));
    h.send(off(64, "Stop A"));
    h.render(1);
    h.send(AppMessage::AllNotesOff);
    h.render(400);
    assert_eq!(h.engine.voice_count(), 0, "nothing hangs");

    // Also if nothing of the key was heard
    let mut h = Harness::new(organ_with_perspectives(&dir), FIXTURE_RATE, 0.5);
    for index in [0, 1] {
        h.send(AppMessage::SetEnclosureLevel(index, 0.0));
    }
    h.send(on(62, "Stop A"));
    h.send(on(64, "Stop A"));
    h.render(4);
    assert_eq!(h.engine.voice_count(), 0);
    h.send(off(64, "Stop A"));
    for index in [0, 1] {
        h.send(AppMessage::SetEnclosureLevel(index, 1.0));
    }
    h.render(4);
    assert_eq!(h.engine.voice_count(), 2);

    let mut h = Harness::new(organ_with_perspectives(&dir), FIXTURE_RATE, 0.5);
    h.send(AppMessage::SetEnclosureLevel(1, 0.0));
    h.send(on(62, "Stop A"));
    h.render(4);
    for level in [0.5, 0.0, 1.0] {
        h.send(AppMessage::SetEnclosureLevel(1, level));
        h.render(4);
        assert_eq!(h.engine.voice_count(), 2, "at level {level}");
    }
}

#[test]
fn enclosure_scales_enclosed_ranks_only() {
    let dir = TempDir::new("encl");
    let make = || {
        let mut o = build_fixture_organ(dir.path(), FixtureMode::Precached);
        o.enclosures = vec![Enclosure {
            id: "001".into(),
            name: "Swell".into(),
            min_level: 0.25,
            ..Default::default()
        }];
        o.ranks.get_mut("001").unwrap().enclosures = [0].into();
        o
    };
    let closed = [AppMessage::SetEnclosureLevel(0, 0.25)];
    let out = render_note(make(), &closed, "Stop A", 64);
    let expected: Vec<f32> = plain("Stop A", 64).iter().map(|s| s * 0.25).collect();
    assert_same(&out, &expected);
    // The other rank is not in the box.
    assert_same(&render_note(make(), &closed, "Stop B", 64), &plain("Stop B", 64));
}

#[test]
fn a_rank_in_two_enclosures_is_closed_by_both() {
    let dir = TempDir::new("encl");
    let make = || {
        let mut o = build_fixture_organ(dir.path(), FixtureMode::Precached);
        o.enclosures = vec![Enclosure::default(); 2];
        o.ranks.get_mut("001").unwrap().enclosures = [0, 1].into();
        o
    };
    let level = AppMessage::SetEnclosureLevel;
    for (messages, gain) in [
        (vec![level(0, 0.5)], 0.5),
        (vec![level(1, 0.25)], 0.25),
        (vec![level(0, 0.5), level(1, 0.25)], 0.125),
    ] {
        let out = render_note(make(), &messages, "Stop A", 64);
        let expected: Vec<f32> = plain("Stop A", 64).iter().map(|s| s * gain).collect();
        assert_same(&out, &expected);
    }
}

/// The pipes of Stop A are in a box that halves what is above `corner_hz`.
fn organ_with_dull_box(dir: &std::path::Path, corner_hz: f32) -> Organ {
    let mut organ = build_fixture_organ(dir, FixtureMode::Precached);
    organ.enclosures = vec![Enclosure::default()];
    let rank = organ.ranks.get_mut("001").unwrap();
    rank.enclosures = [0].into();
    for pipe in rank.pipes.values_mut() {
        let filter = SwellFilter {
            corner_hz,
            closed_gain: 0.5,
        };
        pipe.swell_filters = [(0, filter)].into();
    }
    organ
}

#[test]
fn a_closed_enclosure_takes_off_what_is_above_the_corner() {
    let dir = TempDir::new("encl");
    let render = |corner_hz: f32, position: f32, trem: bool| {
        let organ = organ_with_dull_box(dir.path(), corner_hz);
        let mut setup = vec![AppMessage::SetEnclosurePosition(0, position)];
        if trem {
            setup.push(AppMessage::SetTremulantActive("001".to_string(), true));
        }
        render_note(organ, &setup, "Stop A", 64)
    };
    assert_same(&render(200.0, 1.0, false), &plain("Stop A", 64));
    // With and without resampling
    for trem in [false, true] {
        let open = rms(&render(200.0, 1.0, trem));
        let far_above = rms(&render(1.0, 0.0, trem)) / open;
        let half_open = rms(&render(1.0, 0.5, trem)) / open;
        let far_below = rms(&render(7000.0, 0.0, trem)) / open;
        assert!((0.49..0.52).contains(&far_above), "{}", far_above);
        assert!((0.74..0.77).contains(&half_open), "{}", half_open);
        assert!((0.95..1.01).contains(&far_below), "{}", far_below);
    }
}

/// The pipes of Stop A follow the first pitch and tone that sliders of a
/// console set, and take ten blocks to speak if they are to wait.
fn organ_with_voiced_pipes(dir: &std::path::Path) -> Organ {
    let mut organ = build_fixture_organ(dir, FixtureMode::Precached);
    organ.voicing.pitches = vec![(0, 0.0)];
    organ.voicing.tones = vec![(0, 0.0)];
    organ.voicing.has_delays = true;
    for pipe in organ.ranks.get_mut("001").unwrap().pipes.values_mut() {
        pipe.voicing.pitch = Some((0, 0.001));
        pipe.voicing.tone = Some((0, 20.0));
        pipe.voicing.speech_delay_ms = (10 * BLOCK) as f32 * 1000.0 / FIXTURE_RATE as f32;
    }
    organ
}

#[test]
fn a_slider_retunes_its_pipes() {
    let dir = TempDir::new("voiced");
    let frequency = |setup: &[AppMessage], stop: &str| {
        let out = render_note(organ_with_voiced_pipes(dir.path()), setup, stop, 64);
        let held = &out[4 * BLOCK * 2..30 * BLOCK * 2];
        let left: Vec<f32> = held.iter().step_by(2).copied().collect();
        estimate_freq(&left, FIXTURE_RATE)
    };
    for (steps, ratio) in [(100.0, 1.1), (-50.0, 0.95)] {
        let retuned = [AppMessage::SetPipePitch(0, steps)];
        let higher = frequency(&retuned, "Stop A") / frequency(&[], "Stop A");
        assert!((higher / ratio - 1.0).abs() < 0.005, "{}", higher);
        // The other stop doesn't follow the slider
        let other = frequency(&retuned, "Stop B") / frequency(&[], "Stop B");
        assert!((other - 1.0).abs() < 0.001, "{}", other);
    }
}

#[test]
fn a_pipe_that_is_out_of_tune_sounds_higher_or_lower() {
    let dir = TempDir::new("voiced");
    let frequency = |detune: f32| {
        let mut organ = build_fixture_organ(dir.path(), FixtureMode::Precached);
        for pipe in organ.ranks.get_mut("001").unwrap().pipes.values_mut() {
            pipe.voicing.detune = detune;
        }
        let out = render_note(organ, &[], "Stop A", 64);
        let held = &out[4 * BLOCK * 2..30 * BLOCK * 2];
        let left: Vec<f32> = held.iter().step_by(2).copied().collect();
        estimate_freq(&left, FIXTURE_RATE)
    };
    let in_tune = frequency(0.0);
    for detune in [0.02, -0.01] {
        let ratio = frequency(detune) / in_tune;
        assert!((ratio - 1.0 - detune).abs() < 0.002, "{}", ratio);
    }
}

#[test]
fn a_slider_changes_the_tone_of_its_pipes() {
    let dir = TempDir::new("voiced");
    let level = |setup: &[AppMessage], stop: &str| {
        let out = render_note(organ_with_voiced_pipes(dir.path()), setup, stop, 64);
        rms(&out[4 * BLOCK * 2..30 * BLOCK * 2])
    };
    // The pipes sound far above where their overtones are said to begin
    for (decibels, gain) in [(6.0, 2.0), (-6.0, 0.5)] {
        let shaped = [AppMessage::SetPipeTone(0, decibels)];
        let louder = level(&shaped, "Stop A") / level(&[], "Stop A");
        assert!((louder / gain - 1.0).abs() < 0.03, "{}", louder);
        let other = level(&shaped, "Stop B") / level(&[], "Stop B");
        assert!((other - 1.0).abs() < 0.001, "{}", other);
    }
}

#[test]
fn a_pipe_takes_its_time_to_speak() {
    let dir = TempDir::new("voiced");
    let organ = || organ_with_voiced_pipes(dir.path());
    // Nothing waits unless the console asks for it
    assert_same(&render_note(organ(), &[], "Stop A", 64), &plain("Stop A", 64));
    let delayed = render_note(organ(), &[AppMessage::SetPipeDelays(true)], "Stop A", 64);
    let plain = plain("Stop A", 64);
    let (start, late) = (2 * BLOCK * 2, 12 * BLOCK * 2);
    assert_eq!(rms(&delayed[..late]), 0.0);
    assert_same(&delayed[late..30 * BLOCK * 2], &plain[start..20 * BLOCK * 2]);

    // A key that is let go of before that is never heard
    let mut h = Harness::new(organ(), FIXTURE_RATE, 0.5);
    h.send(AppMessage::SetPipeDelays(true));
    h.send(on(64, "Stop A"));
    h.render(5);
    h.send(off(64, "Stop A"));
    h.render(40);
    assert_eq!(rms(&h.out), 0.0);
    assert_eq!(h.engine.voice_count(), 0);
}

#[test]
fn dulling_a_pipe_does_not_click() {
    let dir = TempDir::new("encl");
    let mut h = Harness::new(organ_with_dull_box(dir.path(), 100.0), FIXTURE_RATE, 0.5);
    let max_step = |samples: &[f32]| {
        let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
        left.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    };
    h.send(on(60, "Stop A"));
    h.render(10);
    let steady = max_step(&h.out);
    for position in [0.3, 1.0, 0.0, 1.0] {
        h.send(AppMessage::SetEnclosurePosition(0, position));
        h.render(4);
    }
    assert!(max_step(&h.out) < steady * 1.1);
}

#[test]
fn enclosure_changes_ramp_without_steps() {
    let dir = TempDir::new("encl");
    let mut o = build_fixture_organ(dir.path(), FixtureMode::Precached);
    o.enclosures = vec![Enclosure {
        id: "001".into(),
        name: "Swell".into(),
        min_level: 0.0,
        ..Default::default()
    }];
    o.ranks.get_mut("001").unwrap().enclosures = [0].into();
    let mut h = Harness::new(o, FIXTURE_RATE, 0.5);
    h.send(on(60, "Stop A"));
    h.render(10);
    h.send(AppMessage::SetEnclosureLevel(0, 0.0));
    h.render(10);
    // The largest sample-to-sample jump must stay in the range a sine of
    // this level makes on its own (an instant gain change would exceed it).
    let left: Vec<f32> = h.out.iter().step_by(2).copied().collect();
    let max_step = left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(max_step < 0.03, "gain change produced a step of {}", max_step);
    assert!(left[left.len() - 64..].iter().all(|s| s.abs() < 1e-6));
}

#[test]
fn alternate_rank_is_used_while_its_tremulant_is_on() {
    let dir = TempDir::new("alt");
    let make = || {
        let mut o = build_fixture_organ(dir.path(), FixtureMode::Precached);
        o.stops[0].links = vec![StopRankLink {
            alt: Some(AltRank {
                rank_id: "002".into(),
                tremulant_id: "001".into(),
            }),
            ..StopRankLink::simple("001")
        }];
        o
    };
    // Tremulant off: the normal rank.
    assert_same(&render_note(make(), &[], "Stop A", 60), &plain("Stop A", 60));
    // Tremulant on: the recorded-tremulant rank, without synthetic modulation.
    let trem_on = [AppMessage::SetTremulantActive("001".to_string(), true)];
    assert_same(
        &render_note(make(), &trem_on, "Stop A", 60),
        &plain("Stop B", 60),
    );
}

/// The pipes of Stop A stand on a chest (1) that a blower (0) fills through
/// a valve and that loses a little into the open (2). Each takes `flow`.
fn organ_with_wind(dir: &std::path::Path, flow: f32) -> Organ {
    use crate::wind::{Compartment, PASCAL_PER_INCH, PipeWind, Valve, WindLink, WindModel, WindState};
    let fixed = |inches: f32| Compartment {
        fixed_pressure: Some(inches * PASCAL_PER_INCH),
        ..Default::default()
    };
    let link = |from, to, flow, valve| WindLink {
        from,
        to,
        flow,
        reference: PASCAL_PER_INCH,
        valve,
        initial_opening: 1.0,
    };
    let chest = Compartment {
        volume: 0.05,
        ..Default::default()
    };
    let model = Arc::new(WindModel {
        compartments: vec![fixed(4.0), chest, fixed(0.0)],
        links: vec![
            link(0, 1, 0.3, Valve::Control { control: 0 }),
            link(1, 2, 0.01, Valve::Open),
        ],
    });
    let rest = WindState::new(Arc::clone(&model)).pressures()[1];
    let mut organ = build_fixture_organ(dir, FixtureMode::Precached);
    for pipe in organ.ranks.get_mut("001").unwrap().pipes.values_mut() {
        pipe.voicing.wind = Some(PipeWind {
            compartment: 1,
            flow,
            reference: 4.0 * PASCAL_PER_INCH,
            rest,
            sounds_from: 50.0,
            cents_per_percent: 2.0,
            tone_db_per_percent: 0.0,
            ..Default::default()
        });
    }
    organ.wind = Some(model);
    organ
}

#[test]
fn pipes_sound_as_they_are_while_the_wind_is_at_rest() {
    let dir = TempDir::new("wind");
    let out = render_note(organ_with_wind(dir.path(), 0.0), &[], "Stop A", 64);
    assert_same(&out, &plain("Stop A", 64));
}

#[test]
fn a_pipe_that_takes_much_wind_gets_softer_and_lower() {
    let dir = TempDir::new("wind");
    let render = |flow: f32| {
        let mut h = Harness::new(organ_with_wind(dir.path(), flow), FIXTURE_RATE, 0.5);
        h.send(on(64, "Stop A"));
        h.render(120);
        // Once the wind has settled
        let late = &h.out[h.out.len() - 40 * BLOCK * 2..];
        let left: Vec<f32> = late.iter().step_by(2).copied().collect();
        (rms(&left), estimate_freq(&left, FIXTURE_RATE))
    };
    let (level, frequency) = render(0.0);
    // What 0.3 * sqrt(4 - p) lets in is what 0.16 * sqrt(p) takes with what
    // the chest loses, so it has 3.11 inches and the pipe gets 88.3 percent
    // of its wind: it has 38 of the 50 percent left that it needs above
    // where it begins to sound, and is 23.4 cents lower.
    let (weak_level, weak_frequency) = render(0.3);
    let softer = weak_level / level;
    assert!((0.75..0.78).contains(&softer), "{}", softer);
    let cents = 1200.0 * (weak_frequency / frequency).log2();
    assert!((-24.0..-22.8).contains(&cents), "{}", cents);
}

#[test]
fn a_slow_key_makes_the_pipe_speak_softly_at_first() {
    let dir = TempDir::new("wind");
    let render = |velocity: u8| {
        let mut organ = organ_with_wind(dir.path(), 0.0);
        for pipe in organ.ranks.get_mut("001").unwrap().pipes.values_mut() {
            let wind = pipe.voicing.wind.as_mut().unwrap();
            // Three quarters of the wind at first, all of it 30 blocks later
            wind.initial_flow = 0.75;
            wind.slow_key_ms = (30 * BLOCK) as f32 * 1000.0 / FIXTURE_RATE as f32;
            wind.fast_key_ms = 0.01;
        }
        let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
        h.send(AppMessage::NoteOn(64, velocity, index_of("Stop A")));
        h.render(60);
        let level = |blocks: std::ops::Range<usize>| {
            rms(&h.out[blocks.start * BLOCK * 2..blocks.end * BLOCK * 2])
        };
        (level(0..8), level(40..60))
    };
    let (fast_start, fast_later) = render(127);
    let (slow_start, slow_later) = render(1);
    // The pipe begins to sound at half of its wind, so at three quarters it
    // has half of its level, and that rises
    assert!((0.5..0.7).contains(&(slow_start / fast_start)), "{} {}", slow_start, fast_start);
    assert!((slow_later / fast_later - 1.0).abs() < 0.001);
}

#[test]
fn wavering_wind_is_heard_but_stays_small() {
    let dir = TempDir::new("wind");
    let render = |max: f32| {
        let mut organ = organ_with_wind(dir.path(), 0.0);
        for pipe in organ.ranks.get_mut("001").unwrap().pipes.values_mut() {
            pipe.voicing.wind.as_mut().unwrap().flutter = Some(crate::wind::Flutter {
                max,
                pull: 179.0,
                damping: 9.2,
                index: 1.0,
            });
        }
        let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
        h.send(on(64, "Stop A"));
        h.render(400);
        // The level of each stretch of ten blocks
        let levels = h.out.chunks(10 * BLOCK * 2).skip(1).map(rms);
        levels.collect::<Vec<f32>>()
    };
    let steady = render(0.0);
    let spread = |levels: &[f32]| {
        let highest = levels.iter().copied().fold(0.0, f32::max);
        let lowest = levels.iter().copied().fold(f32::MAX, f32::min);
        highest / lowest
    };
    assert!(spread(&steady) < 1.03, "{}", spread(&steady));
    // 12 percent of the wind are 24 percent of the level of this pipe at most
    let wavering = render(0.12);
    assert!((1.05..1.7).contains(&spread(&wavering)), "{}", spread(&wavering));
}

#[test]
fn a_tremulant_can_waver_in_speed_and_depth() {
    let dir = TempDir::new("wind");
    let render = |rate: f32, depth: f32| {
        let mut organ = build_fixture_organ(dir.path(), FixtureMode::Precached);
        let flutter = |max: f32| {
            (max > 0.0).then_some(crate::wind::Flutter {
                max,
                pull: 44.0,
                damping: 4.6,
                index: 1.0,
            })
        };
        let tremulant = organ.tremulants.get_mut("001").unwrap();
        tremulant.rate_flutter = flutter(rate);
        tremulant.depth_flutter = flutter(depth);
        let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
        h.send(AppMessage::SetTremulantActive("001".to_string(), true));
        h.send(on(64, "Stop A"));
        h.render(600);
        h.out
    };
    let steady = render(0.0, 0.0);
    assert!(rms(&steady) > 0.01);
    for (rate, depth) in [(0.25, 0.0), (0.0, 0.5)] {
        let wavering = render(rate, depth);
        assert!(wavering.iter().all(|sample| sample.is_finite()));
        // It is the same tremulant, but no longer the same all the time
        let difference = diff_stats(&wavering, &steady);
        assert!(difference.max_abs > 0.005, "{:?}", difference);
        assert!((rms(&wavering) / rms(&steady) - 1.0).abs() < 0.1);
    }
}

#[test]
fn without_the_blower_the_pipes_fall_silent() {
    let dir = TempDir::new("wind");
    let mut h = Harness::new(organ_with_wind(dir.path(), 0.0), FIXTURE_RATE, 0.5);
    h.send(on(64, "Stop A"));
    h.render(20);
    let with_wind = rms(&h.out);
    h.send(AppMessage::SetWindValve(0, 0.0));
    h.render(400);
    assert!(rms(&h.out[h.out.len() - 10 * BLOCK * 2..]) < with_wind * 0.001);
    // It goes without a click, and comes back with the blower
    let left: Vec<f32> = h.out.iter().step_by(2).copied().collect();
    let max_step = left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    let steady = left[..20 * BLOCK].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(max_step < steady * 2.5, "{} {}", max_step, steady);
    h.send(AppMessage::SetWindValve(0, 1.0));
    h.render(400);
    let back = rms(&h.out[h.out.len() - 10 * BLOCK * 2..]);
    assert!((back / with_wind - 1.0).abs() < 0.05, "{} {}", back, with_wind);
}

#[test]
fn held_keys_fade_over_to_the_rank_recorded_with_the_tremulant() {
    let dir = TempDir::new("alt");
    let mut organ = build_fixture_organ(dir.path(), FixtureMode::Precached);
    organ.stops[0].links = vec![StopRankLink {
        alt: Some(AltRank {
            rank_id: "002".into(),
            tremulant_id: "001".into(),
        }),
        ..StopRankLink::simple("001")
    }];
    // The new rank comes within 20 blocks and the old one goes within 40,
    // and on the way back it is the other way round
    let blocks = |count: usize| (count * BLOCK) as f32 * 1000.0 / FIXTURE_RATE as f32;
    organ.tremulants.get_mut("001").unwrap().fades = Some(crate::organ::TremulantFades {
        on: (blocks(20), blocks(40)),
        off: (blocks(40), blocks(20)),
    });
    let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
    let tremulant = |on: bool| AppMessage::SetTremulantActive("001".to_string(), on);
    h.send(on(60, "Stop A"));
    h.render(10);
    let plain_rank = h.out.clone();
    h.send(tremulant(true));
    h.render(30);
    assert_eq!(h.engine.voice_count(), 2);
    h.render(12);
    assert_eq!(h.engine.voice_count(), 1);
    let start = h.out.len();
    h.render(10);
    let tremmed_rank = h.out[start..].to_vec();
    // Each is as loud as it is without the other
    let held = |stop: &str| rms(&plain(stop, 60)[12 * BLOCK * 2..30 * BLOCK * 2]);
    let (louder, expected) = (rms(&tremmed_rank) / rms(&plain_rank), held("Stop B") / held("Stop A"));
    assert!((louder / expected - 1.0).abs() < 0.05, "{} {}", louder, expected);
    let frequency = |samples: &[f32]| {
        let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
        estimate_freq(&left, FIXTURE_RATE)
    };
    let (low, high) = (frequency(&plain_rank), frequency(&tremmed_rank));
    assert!(high > low * 1.2, "{} {}", low, high);

    // Nothing clicks on the way there or back
    h.send(tremulant(false));
    h.render(42);
    assert_eq!(h.engine.voice_count(), 1);
    let max_step = |samples: &[f32]| {
        let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
        left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    };
    // (the samples of the test themselves click a little where they begin again)
    let both = max_step(&plain_rank) + max_step(&tremmed_rank);
    for blocks in [10..40, 62..100] {
        let fade = &h.out[blocks.start * BLOCK * 2..blocks.end * BLOCK * 2];
        assert!(max_step(fade) < both * 2.0, "{} {}", max_step(fade), both);
    }
    let start = h.out.len();
    h.render(10);
    assert!((frequency(&h.out[start..]) / low - 1.0).abs() < 0.01);

    // The key ends the pipe that is heard now
    h.send(off(60, "Stop A"));
    h.render(60);
    assert_eq!(h.engine.voice_count(), 0);
}

/// Stop B plays the pipes of Stop A, a fifth higher than its keys.
fn organ_with_borrowed_pipes(dir: &std::path::Path) -> Organ {
    let mut organ = build_fixture_organ(dir, FixtureMode::Precached);
    organ.stops[1].links = vec![StopRankLink {
        note_offset: 7,
        ..StopRankLink::simple("001")
    }];
    organ
}

#[test]
fn a_shared_pipe_sounds_once_until_its_last_key_is_released() {
    let dir = TempDir::new("shared");
    let mut h = Harness::new(organ_with_borrowed_pipes(dir.path()), FIXTURE_RATE, 0.5);
    h.render(2);
    h.send(on(67, "Stop A"));
    h.render(10);
    h.send(on(60, "Stop B"));
    h.render(10);
    h.send(off(67, "Stop A"));
    h.render(10);
    h.send(off(60, "Stop B"));
    h.render(40);
    // As if one key had been held all the time
    assert_same(&h.out, &plain("Stop A", 67));
}

#[test]
fn a_shared_pipe_can_be_played_again() {
    let dir = TempDir::new("shared");
    let mut h = Harness::new(organ_with_borrowed_pipes(dir.path()), FIXTURE_RATE, 0.5);
    h.send(on(67, "Stop A"));
    h.send(on(60, "Stop B"));
    h.render(10);
    h.send(AppMessage::AllNotesOff);
    h.render(80);
    assert_eq!(h.engine.voice_count(), 0);

    h.out.clear();
    h.render(2);
    h.send(on(60, "Stop B"));
    h.render(30);
    h.send(off(60, "Stop B"));
    h.render(40);
    assert_same(&h.out, &plain("Stop A", 67));
}

/// How many voices sound when two stops play the same pipe.
fn count_voices_of_shared_pipe(organ: Organ) -> usize {
    let mut h = Harness::new(organ, FIXTURE_RATE, 0.5);
    h.send(AppMessage::SetTremulantActive("001".to_string(), true));
    h.send(on(67, "Stop A"));
    h.send(on(60, "Stop B"));
    h.render(10);
    h.engine.voice_count()
}

#[test]
fn a_bell_is_struck_by_every_key() {
    let dir = TempDir::new("shared");
    assert_eq!(
        count_voices_of_shared_pipe(organ_with_borrowed_pipes(dir.path())),
        1
    );

    let mut organ = organ_with_borrowed_pipes(dir.path());
    organ.ranks.get_mut("001").unwrap().is_percussive = true;
    assert_eq!(count_voices_of_shared_pipe(organ), 2);

    // Hauptwerk organs don't mark them, but their samples have no loop
    let mut organ = organ_with_borrowed_pipes(dir.path());
    for pipe in organ.ranks.get_mut("001").unwrap().pipes.values_mut() {
        let (samples, meta) =
            crate::wav_converter::load_sample_as_f32(&pipe.attack_sample_path, FIXTURE_RATE)
                .unwrap();
        let channels = meta.channel_count as usize;
        let frames = samples.len() / channels;
        let sample = crate::organ::PreloadedSample::new(Arc::new(samples), channels, frames, None);
        pipe.preloaded_bytes = Some(Arc::new(sample));
    }
    assert_eq!(count_voices_of_shared_pipe(organ), 2);
}

#[test]
fn a_recorded_tremulant_is_not_shared_with_a_calculated_one() {
    let dir = TempDir::new("shared");
    let mut organ = organ_with_borrowed_pipes(dir.path());
    // Stop A plays rank 001 as the recorded tremulant of rank 002
    organ.stops[0].links = vec![StopRankLink {
        alt: Some(AltRank {
            rank_id: "001".into(),
            tremulant_id: "001".into(),
        }),
        ..StopRankLink::simple("002")
    }];
    assert_eq!(count_voices_of_shared_pipe(organ), 2);
}

// --- Console, end to end: MIDI -> console routing -> engine ---

use crate::app_state::AppState;
use crate::console_state::ConsoleAction;
use crate::organ::{Coupler, Division, Manual};

/// The fixture organ with two manuals (Stop A on channel 1, Stop B on
/// channel 2) and a coupler that adds the second manual to the first.
fn console_fixture(dir: &std::path::Path) -> Organ {
    let mut organ = build_fixture_organ(dir, FixtureMode::Precached);
    for i in 0..2usize {
        organ.manuals.push(Manual {
            id: i.to_string(),
            name: format!("Manual {}", i + 1),
            first_midi_note: 36,
            key_count: 61,
            division_indices: vec![i],
            midi_channel_hint: Some(i as u8),
            ..Default::default()
        });
        organ.divisions.push(Division {
            id: i.to_string(),
            name: format!("Division {}", i + 1),
            stop_indices: vec![i],
            tremulant_ids: Vec::new(),
        });
    }
    organ.couplers.push(Coupler {
        id: "c".into(),
        name: "II/I".into(),
        source_manual: 0,
        dest_division: 1,
        ..Default::default()
    });
    organ
}

/// Plays one note through `AppState` (which routes it) into the engine.
fn play_through_state(setup: impl Fn(&mut AppState, &mpsc::Sender<AppMessage>)) -> Vec<f32> {
    let dir = TempDir::new("e2e");
    let mut state = AppState::for_tests(console_fixture(dir.path()));
    let (tx, rx) = mpsc::channel();
    setup(&mut state, &tx);

    let mut h = Harness::new(console_fixture(dir.path()), FIXTURE_RATE, 0.5);
    let pump = |h: &mut Harness, blocks: usize| {
        for msg in rx.try_iter() {
            h.send(msg);
        }
        h.render(blocks);
    };
    pump(&mut h, 2);
    state
        .handle_tui_message(TuiMessage::MidiNoteOn(60, 100, 0.into()), &tx)
        .unwrap();
    pump(&mut h, 30);
    state
        .handle_tui_message(TuiMessage::MidiNoteOff(60, 0.into()), &tx)
        .unwrap();
    pump(&mut h, 40);
    h.out
}

#[test]
fn drawn_stops_sound_like_their_pipes() {
    let drawn = play_through_state(|state, tx| {
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, tx);
    });
    assert_same(&drawn, &plain("Stop A", 60));

    // With the coupler, manual I also plays the stop of manual II.
    let coupled = play_through_state(|state, tx| {
        state.console_action(ConsoleAction::SetStop { index: 0, on: true }, tx);
        state.console_action(ConsoleAction::SetStop { index: 1, on: true }, tx);
        state.console_action(ConsoleAction::SetCoupler { index: 0, on: true }, tx);
    });
    let both: Vec<f32> = plain("Stop A", 60)
        .iter()
        .zip(plain("Stop B", 60))
        .map(|(a, b)| a + b)
        .collect();
    assert_same(&coupled, &both);

    // Nothing drawn: silence.
    let silent = play_through_state(|_, _| {});
    assert!(silent.iter().all(|s| *s == 0.0));
}
