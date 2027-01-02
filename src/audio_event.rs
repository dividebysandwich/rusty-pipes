use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::TuiMessage;
use crate::app::{ActiveNote, AppMessage};
use crate::audio_convolver::{LoadedReverb, StereoConvolver};
use crate::audio_loader::LoaderPool;
use crate::audio_pipes::{HeldPipes, PipeKey, PipeStart};
use crate::audio_recorder::AudioRecorder;
use crate::audio_swell::SwellTone;
use crate::midi_recorder::MidiRecorder;
use crate::organ::{Organ, Pipe, Rank, StopRankLink};
use crate::voice::{VOICE_STEALING_FADE_TIME, Voice};
use crate::wind::Breath;

/// If voice limit is exceeded, this finds the oldest *release* samples
/// and forces them to fade out quickly.
pub fn enforce_voice_limit(voices: &mut HashMap<u64, Voice>, sample_rate: u32, polyphony: usize) {
    let active_musical_voices = voices.values().filter(|v| !v.is_fading_out).count();

    if active_musical_voices <= polyphony {
        return;
    }

    let voices_to_steal = active_musical_voices - polyphony;
    let min_age = Duration::from_millis(50);

    let mut candidates: Vec<(u64, Instant)> = voices
        .iter()
        .filter(|(_, v)| {
            !v.is_attack_sample && !v.is_fading_out && v.note_on_time.elapsed() > min_age
        })
        .map(|(id, v)| (*id, v.note_on_time))
        .collect();

    candidates.sort_by_key(|(_, time)| *time);

    for (voice_id, _) in candidates.iter().take(voices_to_steal) {
        if let Some(voice) = voices.get_mut(voice_id) {
            log::debug!("[AudioThread] Stealing Voice ID {}", voice_id);
            voice.is_fading_out = true;
            voice.is_fading_in = false;

            let steal_fade_frames = (sample_rate as f32 * VOICE_STEALING_FADE_TIME) as usize;
            voice.fade_increment = if steal_fade_frames > 0 {
                1.0 / steal_fade_frames as f32
            } else {
                1.0
            };
        }
    }
}

/// Source of "now" for key-press durations. The real-time engine uses the
/// wall clock; offline renders count rendered frames so results do not
/// depend on how fast the render runs.
#[derive(Clone, Copy)]
pub enum EngineClock {
    Wall,
    Frames(u64),
}

impl EngineClock {
    fn press_duration_ms(&self, note: &ActiveNote, sample_rate: u32) -> i64 {
        match self {
            EngineClock::Wall => note.start_time.elapsed().as_millis() as i64,
            EngineClock::Frames(now) => {
                (now.saturating_sub(note.start_frame) * 1000 / sample_rate as u64) as i64
            }
        }
    }

    fn frame(&self) -> u64 {
        match self {
            EngineClock::Wall => 0,
            EngineClock::Frames(now) => *now,
        }
    }
}

pub fn trigger_note_release(
    stopped_note: ActiveNote,
    clock: EngineClock,
    held_pipes: &mut HeldPipes,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    sample_rate: u32,
    voice_counter: &mut u64,
    loader_pool: &LoaderPool,
) {
    let note = stopped_note.pipe_note;
    let pipe_key = PipeKey {
        rank_id: stopped_note.rank_id.clone(),
        note,
        is_alt: stopped_note.is_alt,
    };
    if !held_pipes.let_go(&pipe_key, stopped_note.voice_id) {
        return;
    }
    let press_duration = clock.press_duration_ms(&stopped_note, sample_rate);
    let attack_voice = voices.get_mut(&stopped_note.voice_id);
    let release_delay = attack_voice.as_ref().map_or(0, |v| v.release_delay_frames);
    if let Some(voice) = attack_voice.filter(|v| v.is_waiting()) {
        // The pipe had not begun to speak yet, so it never does
        voice.cancel_stream();
        voice.is_fading_out = true;
        voice.fade_level = 0.0;
        return;
    }

    if let Some(rank) = organ.ranks.get(&stopped_note.rank_id) {
        if let Some(pipe) = rank.pipes.get(&note) {
            let release_sample = pipe
                .releases
                .iter()
                .find(|r| {
                    r.max_key_press_time_ms == -1 || press_duration <= r.max_key_press_time_ms
                })
                .or_else(|| pipe.releases.last());

            let mut release_created = false;

            if let Some(release) = release_sample {
                let total_gain = rank.gain_db + pipe.gain_db;
                match Voice::new(
                    &release.path,
                    sample_rate,
                    total_gain,
                    false,
                    false,
                    Instant::now(),
                    release.preloaded_bytes.clone(),
                    loader_pool,
                    rank.windchest_group_id.clone(),
                ) {
                    Ok(mut voice) => {
                        voice.fade_level = 0.0;
                        voice.perspective = rank.perspective;
                        voice.enclosures = Arc::clone(&rank.enclosures);
                        voice.swell_tone = pipe_tone(pipe, sample_rate);
                        voice.pitch = pipe.voicing.pitch;
                        voice.detune = pipe.voicing.detune;
                        voice.wind = pipe.voicing.wind;
                        voice.delay(release_delay);
                        voice.breath = Breath::new(*voice_counter);
                        let release_voice_id = *voice_counter;
                        *voice_counter += 1;
                        voices.insert(release_voice_id, voice);

                        if let Some(attack_voice) = voices.get_mut(&stopped_note.voice_id) {
                            attack_voice.cancel_stream();
                            attack_voice.is_awaiting_release_sample = true;
                            attack_voice.release_voice_id = Some(release_voice_id);
                        } else {
                            if let Some(rv) = voices.get_mut(&release_voice_id) {
                                rv.is_fading_in = true;
                            }
                        }
                        release_created = true;
                    }
                    Err(e) => log::error!("Error creating release: {}", e),
                }
            }

            if !release_created {
                if let Some(voice) = voices.get_mut(&stopped_note.voice_id) {
                    voice.cancel_stream();
                    voice.is_fading_out = true;
                }
            }
        }
    }
}

pub fn handle_note_off(
    note: u8,
    clock: EngineClock,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    active_notes: &mut HashMap<u8, Vec<ActiveNote>>,
    held_pipes: &mut HeldPipes,
    sample_rate: u32,
    voice_counter: &mut u64,
    loader_pool: &LoaderPool,
) {
    if let Some(notes_to_stop) = active_notes.remove(&note) {
        for stopped_note in notes_to_stop {
            trigger_note_release(
                stopped_note,
                clock,
                held_pipes,
                organ,
                voices,
                sample_rate,
                voice_counter,
                loader_pool,
            );
        }
    }
}

/// The voice of a pipe whose key is held.
fn new_pipe_voice(
    rank: &Rank,
    pipe: &Pipe,
    is_alt: bool,
    note_on_time: Instant,
    sample_rate: u32,
    loader_pool: &LoaderPool,
) -> anyhow::Result<Voice> {
    // A rank that was recorded with its tremulant needs no calculated one
    let windchest = rank.windchest_group_id.clone().filter(|_| !is_alt);
    let mut voice = Voice::new(
        &pipe.attack_sample_path,
        sample_rate,
        rank.gain_db + pipe.gain_db,
        false,
        true,
        note_on_time,
        pipe.preloaded_bytes.clone(),
        loader_pool,
        windchest,
    )?;
    voice.perspective = rank.perspective;
    voice.enclosures = Arc::clone(&rank.enclosures);
    voice.swell_tone = pipe_tone(pipe, sample_rate);
    voice.pitch = pipe.voicing.pitch;
    voice.detune = pipe.voicing.detune;
    voice.wind = pipe.voicing.wind;
    Ok(voice)
}

/// What changes the tone of a pipe while it sounds, if anything does: swell
/// boxes, a slider of the console or the wind.
fn pipe_tone(pipe: &Pipe, sample_rate: u32) -> Option<SwellTone> {
    let wind = pipe.voicing.wind.filter(|wind| wind.tone_db_per_percent != 0.0);
    let slider = pipe.voicing.tone;
    let overtones_from = slider.map(|(_, from_hz)| from_hz);
    let overtones_from = overtones_from.or(wind.map(|wind| wind.overtones_from));
    let shaped_by = slider.map(|(index, _)| index);
    SwellTone::new(&pipe.swell_filters, shaped_by, overtones_from, sample_rate)
}

/// Lets the pipes of the keys that are held change over to the ranks that
/// were recorded with a tremulant when it is turned on, and back when it is
/// turned off. Both are heard for a while, as long as the organ says.
#[allow(clippy::too_many_arguments)]
pub fn fade_tremmed_pipes(
    tremulant_id: &str,
    is_on: bool,
    clock: EngineClock,
    active_notes: &mut HashMap<u8, Vec<ActiveNote>>,
    held_pipes: &mut HeldPipes,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    voice_counter: &mut u64,
    stop_links: &[Vec<StopRankLink>],
    sample_rate: u32,
    loader_pool: &LoaderPool,
) {
    let Some(fades) = organ.tremulants.get(tremulant_id).and_then(|t| t.fades) else {
        return;
    };
    let (fade_in_ms, fade_out_ms) = if is_on { fades.on } else { fades.off };
    let per_frame = |ms: f32| 1.0 / (ms.clamp(1.0, 60_000.0) * sample_rate as f32 / 1000.0);
    for active in active_notes.values_mut().flatten() {
        if active.is_alt == is_on {
            continue;
        }
        let links = stop_links.get(active.stop_index).into_iter().flatten();
        let other_rank = links.filter_map(|link| {
            let alt = link.alt.as_ref().filter(|alt| alt.tremulant_id == tremulant_id)?;
            let (current, other) = if is_on {
                (&link.rank_id, &alt.rank_id)
            } else {
                (&alt.rank_id, &link.rank_id)
            };
            let plays = link.pipe_for_key(active.note) == Some(active.pipe_note);
            (plays && *current == active.rank_id).then_some(other)
        });
        let Some(rank_id) = other_rank.into_iter().next() else {
            continue;
        };
        let Some(rank) = organ.ranks.get(rank_id) else {
            continue;
        };
        let Some(pipe) = rank.pipes.get(&active.pipe_note) else {
            continue;
        };

        // The pipe that was heard until now goes, unless another key holds it
        let old_key = PipeKey {
            rank_id: active.rank_id.clone(),
            note: active.pipe_note,
            is_alt: active.is_alt,
        };
        if held_pipes.let_go(&old_key, active.voice_id) {
            if let Some(voice) = voices.get_mut(&active.voice_id) {
                voice.is_fading_out = true;
                voice.is_fading_in = false;
                voice.fade_increment = per_frame(fade_out_ms);
            }
        }

        let new_key = PipeKey {
            rank_id: rank_id.clone(),
            note: active.pipe_note,
            is_alt: is_on,
        };
        let is_looping = pipe
            .preloaded_bytes
            .as_ref()
            .is_some_and(|sample| sample.loop_range().is_some());
        let can_share = is_looping && !rank.is_percussive;
        let is_playing = |voice_id| voices.contains_key(&voice_id);
        let joined = held_pipes.join(&new_key, is_playing).filter(|_| can_share);
        let voice_id = match joined {
            Some(start) => start.voice_id,
            None => {
                let now = Instant::now();
                let voice = new_pipe_voice(rank, pipe, is_on, now, sample_rate, loader_pool);
                let Ok(mut voice) = voice.inspect_err(|e| log::error!("Error creating voice: {}", e))
                else {
                    continue;
                };
                voice.fade_level = 0.0;
                voice.is_fading_in = true;
                voice.fade_increment = per_frame(fade_in_ms);
                voice.breath = Breath::new(*voice_counter);
                let voice_id = *voice_counter;
                *voice_counter += 1;
                voices.insert(voice_id, voice);
                if can_share {
                    let start = PipeStart {
                        voice_id,
                        time: now,
                        frame: clock.frame(),
                    };
                    held_pipes.start(new_key, start);
                }
                voice_id
            }
        };
        active.rank_id = rank_id.clone();
        active.is_alt = is_on;
        active.voice_id = voice_id;
    }
}

/// Whether one of the boxes that a rank stands in lets nothing out.
fn is_shut(rank: &Rank, enclosure_gain: &[f32]) -> bool {
    rank.enclosures
        .iter()
        .any(|&e| enclosure_gain.get(e) == Some(&0.0))
}

/// The held keys and stops that have a rank of a perspective in this box.
pub fn list_held_in(
    enclosure: usize,
    held_keys: &BTreeSet<(u8, usize)>,
    organ: &Organ,
    stop_links: &[Vec<StopRankLink>],
) -> BTreeSet<(u8, usize)> {
    let is_inside = |link: &StopRankLink| {
        let alt = link.alt.as_ref().map(|alt| &alt.rank_id);
        let mut ranks = alt.into_iter().chain([&link.rank_id]);
        ranks.any(|id| {
            let rank = organ.ranks.get(id);
            rank.is_some_and(|r| r.perspective.is_some() && r.enclosures.contains(&enclosure))
        })
    };
    let held = held_keys.iter().copied();
    held.filter(|(_, stop)| {
        let links = stop_links.get(*stop);
        links.is_some_and(|links| links.iter().any(is_inside))
    })
    .collect()
}

/// Starts the voices for one key of one stop. `stop_links` holds, per stop
/// index, the rank links to sound (see `Stop::effective_links`). If the key `is_joining`, it is
/// already held, and only the pipes that don't sound yet are started.
#[allow(clippy::too_many_arguments)]
pub fn process_note_on(
    msg: AppMessage,
    is_joining: bool,
    clock: EngineClock,
    active_notes: &mut HashMap<u8, Vec<ActiveNote>>,
    held_pipes: &mut HeldPipes,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    voice_counter: &mut u64,
    stop_links: &[Vec<StopRankLink>],
    active_tremulants: &HashMap<String, bool>,
    delays_pipes: bool,
    enclosure_gain: &[f32],
    sample_rate: u32,
    loader_pool: &LoaderPool,
) {
    let frames = |ms: f32| (ms.clamp(0.0, 5000.0) * sample_rate as f32 / 1000.0) as usize;
    if let AppMessage::NoteOn(note, velocity, stop_index) = msg {
        let note_on_time = Instant::now();
        if let Some(links) = stop_links.get(stop_index) {
            let mut new_notes = Vec::new();

            for link in links {
                let Some(pipe_note) = link.pipe_for_key(note) else {
                    continue;
                };
                // Sample sets with separately recorded tremulant ranks: use
                // that rank (without the synthetic tremulant) while engaged.
                let (rank_id, is_alt) = match &link.alt {
                    Some(alt)
                        if active_tremulants
                            .get(&alt.tremulant_id)
                            .copied()
                            .unwrap_or(false)
                            && organ
                                .ranks
                                .get(&alt.rank_id)
                                .is_some_and(|r| r.pipes.contains_key(&pipe_note)) =>
                    {
                        (&alt.rank_id, true)
                    }
                    _ => (&link.rank_id, false),
                };
                if let Some(rank) = organ.ranks.get(rank_id) {
                    // A perspective that is turned off would only cost voices
                    if rank.perspective.is_some() && is_shut(rank, enclosure_gain) {
                        continue;
                    }
                    // The others already sound if one was turned up while the key is held, maybe
                    // as they were before a tremulant was switched
                    let alt_id = link.alt.as_ref().map(|alt| &alt.rank_id);
                    let is_sounding = |held: &ActiveNote| {
                        held.stop_index == stop_index
                            && held.pipe_note == pipe_note
                            && (held.rank_id == link.rank_id || Some(&held.rank_id) == alt_id)
                    };
                    let held = active_notes.get(&note).filter(|_| is_joining);
                    if held.is_some_and(|notes| notes.iter().any(is_sounding)) {
                        continue;
                    }
                    if let Some(pipe) = rank.pipes.get(&pipe_note) {
                        let pipe_key = PipeKey {
                            rank_id: rank_id.clone(),
                            note: pipe_note,
                            is_alt,
                        };
                        let is_looping = pipe
                            .preloaded_bytes
                            .as_ref()
                            .is_some_and(|sample| sample.loop_range().is_some());
                        // Every key strikes a bell again
                        let can_share = is_looping && !rank.is_percussive;
                        let is_playing = |voice_id| voices.contains_key(&voice_id);
                        if can_share && let Some(start) = held_pipes.join(&pipe_key, is_playing) {
                            new_notes.push(ActiveNote {
                                note,
                                pipe_note,
                                start_time: start.time,
                                start_frame: start.frame,
                                stop_index,
                                rank_id: rank_id.clone(),
                                is_alt,
                                voice_id: start.voice_id,
                            });
                            continue;
                        }
                        match new_pipe_voice(rank, pipe, is_alt, note_on_time, sample_rate, loader_pool) {
                            Ok(mut voice) => {
                                voice.breath = Breath::new(*voice_counter);
                                if let Some(wind) = &pipe.voicing.wind {
                                    voice.breath.press(wind, velocity);
                                }
                                if delays_pipes {
                                    voice.delay(frames(pipe.voicing.speech_delay_ms));
                                    voice.release_delay_frames =
                                        frames(pipe.voicing.release_delay_ms);
                                }
                                let voice_id = *voice_counter;
                                *voice_counter += 1;
                                voices.insert(voice_id, voice);
                                if can_share {
                                    let start = PipeStart {
                                        voice_id,
                                        time: note_on_time,
                                        frame: clock.frame(),
                                    };
                                    held_pipes.start(pipe_key, start);
                                }
                                new_notes.push(ActiveNote {
                                    note,
                                    pipe_note,
                                    start_time: note_on_time,
                                    start_frame: clock.frame(),
                                    stop_index,
                                    rank_id: rank_id.clone(),
                                    is_alt,
                                    voice_id,
                                });
                            }
                            Err(e) => log::error!("Error creating attack voice: {}", e),
                        }
                    }
                }
            }
            if !new_notes.is_empty() {
                active_notes.entry(note).or_default().extend(new_notes);
            }
        }
    }
}

pub fn process_message(
    msg: AppMessage,
    clock: EngineClock,
    wet_dry_ratio: &mut f32,
    system_gain: &mut f32,
    polyphony: &mut usize,
    ir_loader_tx: &mpsc::Sender<(u64, LoadedReverb)>,
    ir_request: &mut u64,
    sample_rate: u32,
    buffer_size_frames: usize,
    pair_count: usize,
    active_notes: &mut HashMap<u8, Vec<ActiveNote>>,
    held_pipes: &mut HeldPipes,
    organ: &Arc<Organ>,
    voices: &mut HashMap<u64, Voice>,
    voice_counter: &mut u64,
    loader_pool: &LoaderPool,
    pending_queue: &mut VecDeque<AppMessage>,
    active_tremulants: &mut HashMap<String, bool>,
    audio_recorder: &mut Option<AudioRecorder>,
    tui_tx: &mpsc::Sender<TuiMessage>,
    shared_midi_recorder: &Arc<Mutex<Option<MidiRecorder>>>,
) {
    match msg {
        AppMessage::NoteOff(n, s) => {
            let mut removed_from_queue = false;
            if !pending_queue.is_empty() {
                pending_queue.retain(|pending_msg| {
                    if let AppMessage::NoteOn(pending_note, _, pending_stop) = pending_msg {
                        if *pending_note == n && *pending_stop == s {
                            removed_from_queue = true;
                            return false;
                        }
                    }
                    true
                });
            }

            if let Some(list) = active_notes.get_mut(&n) {
                // Partition into notes to release and notes to keep
                let (to_release, to_keep) = list
                    .drain(..)
                    .partition(|active_note| active_note.stop_index == s);
                *list = to_keep;

                for stopped in to_release {
                    trigger_note_release(
                        stopped,
                        clock,
                        held_pipes,
                        organ,
                        voices,
                        sample_rate,
                        voice_counter,
                        loader_pool,
                    );
                }

                if list.is_empty() {
                    active_notes.remove(&n);
                }
            }
        }
        AppMessage::AllNotesOff => {
            pending_queue.clear();
            let notes: Vec<u8> = active_notes.keys().cloned().collect();
            for note in notes {
                handle_note_off(
                    note,
                    clock,
                    organ,
                    voices,
                    active_notes,
                    held_pipes,
                    sample_rate,
                    voice_counter,
                    loader_pool,
                );
            }
        }
        AppMessage::SetTremulantActive(id, active) => {
            active_tremulants.insert(id, active);
        }
        AppMessage::StartAudioRecording(format, number) => {
            let done_tx = tui_tx.clone();
            let report = move |result: anyhow::Result<_>| {
                let result = result.map_err(|e| e.to_string());
                let _ = done_tx.send(TuiMessage::AudioRecordingDone(number, result));
            };
            let name = organ.name.clone();
            *audio_recorder = Some(AudioRecorder::start(name, sample_rate, format, report));
            let _ = tui_tx.send(TuiMessage::MidiLog("Audio Recording Started".into()));
        }
        AppMessage::StopAudioRecording => *audio_recorder = None,
        AppMessage::StartMidiRecording => {
            let mut guard = shared_midi_recorder.lock().unwrap();
            if guard.is_none() {
                *guard = Some(MidiRecorder::new(&organ));
                let _ = tui_tx.send(TuiMessage::MidiLog("MIDI Recording Started".into()));
            }
        }
        AppMessage::StopMidiRecording => {
            // Take the recorder under a short-held lock, then drop the lock before
            // doing any file I/O — otherwise we'd block the audio thread on disk.
            let recorder_opt = shared_midi_recorder.lock().unwrap().take();
            if let Some(recorder) = recorder_opt {
                let tui_tx_bg = tui_tx.clone();
                thread::spawn(move || {
                    let result = recorder.save().map_err(|e| {
                        log::error!("MIDI recording failed: {:#}", e);
                        e.to_string()
                    });
                    let _ = tui_tx_bg.send(TuiMessage::MidiRecordingDone(result));
                });
            }
        }
        AppMessage::SetReverbWetDry(r) => *wet_dry_ratio = r.clamp(0.0, 1.0),
        AppMessage::SetReverbIr(file) => {
            // Files take different times to load, so only the last one that was asked for counts
            *ir_request += 1;
            let request = *ir_request;
            let Some(path) = file else {
                let _ = ir_loader_tx.send((request, Ok(Vec::new())));
                return;
            };
            let tx = ir_loader_tx.clone();
            thread::spawn(move || {
                let convolver = StereoConvolver::from_file(&path, sample_rate, buffer_size_frames, pair_count)
                    .inspect_err(|e| log::error!("The reverb file can't be used: {:#}", e))
                    .map_err(|e| (path, format!("{:#}", e)));
                let _ = tx.send((request, convolver));
            });
        }
        AppMessage::SetGain(g) => *system_gain = g,
        AppMessage::SetPolyphony(p) => *polyphony = p,
        AppMessage::Quit => {
            // tell the Logic Thread to close the Window.
            // This allows main.rs to finish the loop and handle the respawn.
            let _ = tui_tx.send(TuiMessage::ForceClose);
        }
        _ => {}
    }
}
