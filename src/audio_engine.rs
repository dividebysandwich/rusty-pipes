use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use crate::TuiMessage;
use crate::app::{ActiveNote, AppMessage};
use crate::audio_convolver::{LoadedReverb, StereoConvolver};
use crate::audio_event::{
    EngineClock, enforce_voice_limit, fade_tremmed_pipes, list_held_in, process_message,
    process_note_on,
};
use crate::audio_loader::LoaderPool;
use crate::audio_outputs::OutputMixer;
use crate::audio_pipes::HeldPipes;
use crate::audio_recorder::AudioRecorder;
use crate::midi_recorder::MidiRecorder;
use crate::organ::{Organ, StopRankLink};
use crate::voice::{CHANNEL_COUNT, TREMULANT_AM_BOOST, TremulantLfo, Voice};
use crate::wind::WindState;

/// The most that a slider of a console can add to the overtones of a pipe or
/// take off them.
const MAX_TONE_DB: f32 = 24.0;

/// How long a perspective fades out and in again when it moves to other outputs.
const MOVE_FADE_SECS: f32 = 0.05;

/// How hard a key counts as pressed whose perspective is turned up later.
const JOIN_VELOCITY: u8 = 100;

/// The sample-mixing engine. Owns all voices and renders one block of
/// interleaved audio, in stereo for each pair of outputs, per `process_block` call. It has no knowledge of
/// the audio device, so it can be driven by the real-time thread or offline.
pub struct AudioEngine {
    organ: Arc<Organ>,
    sample_rate: u32,
    buffer_size_frames: usize,
    system_gain: f32,
    polyphony: usize,
    max_new_voices_per_block: usize,
    tui_tx: mpsc::Sender<TuiMessage>,
    shared_midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,

    ir_loader_tx: mpsc::Sender<(u64, LoadedReverb)>,
    ir_loader_rx: mpsc::Receiver<(u64, LoadedReverb)>,
    /// Counts the reverbs that were asked for.
    ir_request: u64,
    loader_pool: LoaderPool,
    /// Finished voices are dropped on their own thread, as freeing memory can take a while.
    finished_voice_tx: mpsc::Sender<Voice>,

    /// Rank links per stop index, resolved once so note-ons don't allocate.
    stop_links: Vec<Vec<StopRankLink>>,
    /// Keys and stops that are held while a perspective is turned up.
    joining: BTreeSet<(u8, usize)>,
    /// All keys that are held, with their stops, even if nothing of them sounds.
    held_keys: BTreeSet<(u8, usize)>,
    /// Mixes the perspectives for the outputs that play them.
    outputs: OutputMixer,
    /// How far each perspective is faded in. It is only silent for a moment, while it moves to
    /// other outputs. `*_prev` is the value the previous block ended on, here and below.
    perspective_gain: Vec<f32>,
    perspective_gain_prev: Vec<f32>,
    enclosure_gain: Vec<f32>,
    enclosure_gain_prev: Vec<f32>,
    enclosure_position: Vec<f32>,
    enclosure_position_prev: Vec<f32>,
    /// What sliders of the console do to the pitch (in steps of their control)
    /// and to the overtones (as a gain) of the pipes that follow them.
    pipe_pitch: Vec<f32>,
    pipe_pitch_prev: Vec<f32>,
    pipe_tone: Vec<f32>,
    pipe_tone_prev: Vec<f32>,
    /// Whether pipes wait before they speak, if their organ says how long.
    delays_pipes: bool,
    /// The wind of the organ, its pressures at the end of the previous block
    /// and what the sounding pipes take from each compartment.
    wind: Option<WindState>,
    wind_prev: Vec<f32>,
    wind_demand: Vec<f32>,
    active_notes: HashMap<u8, Vec<ActiveNote>>,
    held_pipes: HeldPipes,
    voices: HashMap<u64, Voice>,
    voice_counter: u64,

    stereo_buffer: Vec<f32>,
    output_buffer: Vec<f32>,
    reverb_dry_l: Vec<f32>,
    reverb_dry_r: Vec<f32>,
    wet_buffer_l: Vec<f32>,
    wet_buffer_r: Vec<f32>,
    /// One for each pair of outputs, or none without reverb.
    convolvers: Vec<StereoConvolver>,
    wet_dry_ratio: f32,

    voices_to_remove: Vec<u64>,
    pending_note_queue: VecDeque<AppMessage>,
    active_tremulants_ids: HashMap<String, bool>,
    tremulant_lfos: HashMap<String, TremulantLfo>,
    prev_windchest_mods: HashMap<String, f32>,
    audio_recorder: Option<AudioRecorder>,

    /// Frames rendered so far.
    frames_rendered: u64,
    /// When set, key-press durations are measured in rendered frames
    /// instead of wall-clock time (offline rendering).
    use_frame_clock: bool,
}

impl AudioEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        organ: Arc<Organ>,
        sample_rate: u32,
        buffer_size_frames: usize,
        pair_count: usize,
        system_gain: f32,
        polyphony: usize,
        max_new_voices_per_block: usize,
        tui_tx: mpsc::Sender<TuiMessage>,
        shared_midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    ) -> Self {
        let (ir_loader_tx, ir_loader_rx) = mpsc::channel::<(u64, LoadedReverb)>();
        let loader_pool = LoaderPool::new();

        // Freeing memory can take a while, so finished voices are dropped on their own thread
        let (finished_voice_tx, finished_voice_rx) = mpsc::channel::<Voice>();
        thread::spawn(move || finished_voice_rx.into_iter().for_each(drop));

        let stop_links: Vec<Vec<StopRankLink>> =
            organ.stops.iter().map(|s| s.effective_links()).collect();
        let perspective_count = organ.perspectives.len();
        let enclosure_count = organ.enclosures.len();
        let pitch_count = organ.voicing.pitches.len();
        let tone_count = organ.voicing.tones.len();
        let wind = organ.wind.as_ref().map(|model| WindState::new(Arc::clone(model)));
        let wind_prev = wind.as_ref().map_or(Vec::new(), |wind| wind.pressures().to_vec());

        Self {
            organ,
            sample_rate,
            buffer_size_frames,
            system_gain,
            polyphony,
            max_new_voices_per_block,
            tui_tx,
            shared_midi_recorder,
            ir_loader_tx,
            ir_loader_rx,
            ir_request: 0,
            loader_pool,
            finished_voice_tx,
            stop_links,
            joining: BTreeSet::new(),
            held_keys: BTreeSet::new(),
            outputs: OutputMixer::new(
                pair_count,
                perspective_count,
                buffer_size_frames,
                sample_rate,
            ),
            perspective_gain: vec![1.0; perspective_count],
            perspective_gain_prev: vec![1.0; perspective_count],
            enclosure_gain: vec![1.0; enclosure_count],
            enclosure_gain_prev: vec![1.0; enclosure_count],
            enclosure_position: vec![1.0; enclosure_count],
            enclosure_position_prev: vec![1.0; enclosure_count],
            pipe_pitch: vec![0.0; pitch_count],
            pipe_pitch_prev: vec![0.0; pitch_count],
            pipe_tone: vec![1.0; tone_count],
            pipe_tone_prev: vec![1.0; tone_count],
            delays_pipes: false,
            wind_demand: vec![0.0; wind_prev.len()],
            wind_prev,
            wind,
            active_notes: HashMap::new(),
            held_pipes: HeldPipes::default(),
            voices: HashMap::with_capacity(128),
            voice_counter: 0,
            stereo_buffer: vec![0.0; buffer_size_frames * CHANNEL_COUNT],
            output_buffer: vec![0.0; buffer_size_frames * pair_count.max(1) * CHANNEL_COUNT],
            reverb_dry_l: vec![0.0; buffer_size_frames],
            reverb_dry_r: vec![0.0; buffer_size_frames],
            wet_buffer_l: vec![0.0; buffer_size_frames],
            wet_buffer_r: vec![0.0; buffer_size_frames],
            convolvers: Vec::new(),
            wet_dry_ratio: 0.0,
            voices_to_remove: Vec::with_capacity(32),
            pending_note_queue: VecDeque::with_capacity(64),
            active_tremulants_ids: HashMap::new(),
            tremulant_lfos: HashMap::new(),
            prev_windchest_mods: HashMap::new(),
            audio_recorder: None,
            frames_rendered: 0,
            use_frame_clock: false,
        }
    }

    /// Switches key-press timing to the rendered-frame clock, for offline use.
    #[cfg(test)]
    pub fn set_offline(&mut self) {
        self.use_frame_clock = true;
    }

    fn clock(&self) -> EngineClock {
        if self.use_frame_clock {
            EngineClock::Frames(self.frames_rendered)
        } else {
            EngineClock::Wall
        }
    }

    pub fn voice_count(&self) -> usize {
        self.voices.len()
    }

    /// Feeds one control message into the engine. Note-ons are queued and
    /// started (throttled) by the next `process_block` calls.
    pub fn handle_message(&mut self, msg: AppMessage) {
        let clock = self.clock();
        match &msg {
            AppMessage::NoteOff(note, stop) => {
                self.held_keys.remove(&(*note, *stop));
            }
            AppMessage::AllNotesOff => self.held_keys.clear(),
            _ => {}
        }
        match msg {
            AppMessage::NoteOn(..) => self.pending_note_queue.push_back(msg),
            AppMessage::SetPerspectivePair(index, pair) => self.outputs.set_pair(index, pair),
            AppMessage::TestOutputPair(pair) => self.outputs.start_test_tone(pair),
            AppMessage::SetEnclosureLevel(index, level) => {
                if let Some(g) = self.enclosure_gain.get_mut(index) {
                    let was_shut = std::mem::replace(g, level.clamp(0.0, 1.0)) == 0.0;
                    if was_shut && *g > 0.0 {
                        self.joining.extend(list_held_in(
                            index,
                            &self.held_keys,
                            &self.organ,
                            &self.stop_links,
                        ));
                    }
                }
            }
            AppMessage::SetEnclosurePosition(index, position) => {
                if let Some(p) = self.enclosure_position.get_mut(index) {
                    *p = position.clamp(0.0, 1.0);
                }
            }
            AppMessage::SetPipePitch(index, steps) => {
                if let Some(p) = self.pipe_pitch.get_mut(index).filter(|_| steps.is_finite()) {
                    *p = steps;
                }
            }
            AppMessage::SetPipeTone(index, decibels) => {
                if let Some(t) = self.pipe_tone.get_mut(index).filter(|_| decibels.is_finite()) {
                    *t = 10f32.powf(decibels.clamp(-MAX_TONE_DB, MAX_TONE_DB) / 20.0);
                }
            }
            AppMessage::SetPipeDelays(on) => self.delays_pipes = on,
            AppMessage::SetWindValve(link, opening) => {
                if let Some(wind) = self.wind.as_mut().filter(|_| opening.is_finite()) {
                    wind.set_opening(link, opening);
                }
            }
            AppMessage::SetTremulantActive(id, is_on) => {
                let was_on = self.active_tremulants_ids.insert(id.clone(), is_on);
                if was_on.unwrap_or(false) != is_on {
                    fade_tremmed_pipes(
                        &id,
                        is_on,
                        clock,
                        &mut self.active_notes,
                        &mut self.held_pipes,
                        &self.organ,
                        &mut self.voices,
                        &mut self.voice_counter,
                        &self.stop_links,
                        self.sample_rate,
                        &self.loader_pool,
                    );
                }
            }
            _ => process_message(
                msg,
                clock,
                &mut self.wet_dry_ratio,
                &mut self.system_gain,
                &mut self.polyphony,
                &self.ir_loader_tx,
                &mut self.ir_request,
                self.sample_rate,
                self.buffer_size_frames,
                self.outputs.pair_count(),
                &mut self.active_notes,
                &mut self.held_pipes,
                &self.organ,
                &mut self.voices,
                &mut self.voice_counter,
                &self.loader_pool,
                &mut self.pending_note_queue,
                &mut self.active_tremulants_ids,
                &mut self.audio_recorder,
                &self.tui_tx,
                &self.shared_midi_recorder,
            ),
        }
    }

    /// Starts queued note-ons, at most `max_new_voices_per_block` per call.
    pub fn start_pending_notes(&mut self) {
        let max_new_voices_per_block = self.max_new_voices_per_block;
        let sample_rate = self.sample_rate;
        let clock = self.clock();
        let Self {
            organ,
            voices,
            active_notes,
            held_pipes,
            voice_counter,
            stop_links,
            active_tremulants_ids,
            loader_pool,
            pending_note_queue,
            delays_pipes,
            enclosure_gain,
            joining,
            held_keys,
            ..
        } = self;

        // Throttle Note Ons
        let mut new_voice_count = 0;
        while new_voice_count < max_new_voices_per_block {
            let new_note = pending_note_queue.pop_front().map(|msg| (msg, false));
            let next = new_note.or_else(|| {
                let (note, stop) = joining.pop_first()?;
                Some((AppMessage::NoteOn(note, JOIN_VELOCITY, stop), true))
            });
            if let Some((msg, is_joining)) = next {
                if let AppMessage::NoteOn(note, _, stop) = &msg {
                    let key = (*note, *stop);
                    if !is_joining {
                        held_keys.insert(key);
                    } else if !held_keys.contains(&key) {
                        continue;
                    }
                }
                process_note_on(
                    msg,
                    is_joining,
                    clock,
                    active_notes,
                    held_pipes,
                    organ,
                    voices,
                    voice_counter,
                    stop_links,
                    active_tremulants_ids,
                    *delays_pipes,
                    enclosure_gain,
                    sample_rate,
                    loader_pool,
                );
                new_voice_count += 1;
            } else {
                break;
            }
        }
    }

    /// Blocks until every voice can either play a full loader chunk ahead or
    /// has received everything there is, so that an offline render does not
    /// depend on thread timing.
    #[cfg(test)]
    pub fn wait_until_voices_ready(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        for voice in self.voices.values_mut() {
            while !voice.is_ready_for_offline_render() {
                assert!(std::time::Instant::now() < deadline, "voice loader stalled");
                thread::sleep(std::time::Duration::from_micros(200));
            }
        }
    }

    /// Loads an impulse response synchronously (the normal path loads it on a
    /// background thread and picks it up a few blocks later).
    #[cfg(test)]
    pub fn load_ir_blocking(&mut self, path: &std::path::Path) {
        let pair_count = self.outputs.pair_count();
        self.convolvers =
            StereoConvolver::from_file(path, self.sample_rate, self.buffer_size_frames, pair_count)
                .unwrap();
    }

    #[cfg(test)]
    pub fn has_reverb(&self) -> bool {
        !self.convolvers.is_empty()
    }

    /// Renders one block and returns it for all outputs, interleaved.
    pub fn process_block(&mut self) -> &[f32] {
        let sample_rate = self.sample_rate;
        let buffer_size_frames = self.buffer_size_frames;
        self.start_pending_notes();
        let polyphony = self.polyphony;
        let system_gain = self.system_gain;
        let Self {
            organ,
            voices,
            ir_loader_rx,
            ir_request,
            tui_tx,
            convolvers,
            wet_dry_ratio,
            outputs,
            stereo_buffer,
            output_buffer,
            reverb_dry_l,
            reverb_dry_r,
            wet_buffer_l,
            wet_buffer_r,
            voices_to_remove,
            active_tremulants_ids,
            tremulant_lfos,
            prev_windchest_mods,
            audio_recorder,
            finished_voice_tx,
            perspective_gain,
            perspective_gain_prev,
            enclosure_gain,
            enclosure_gain_prev,
            enclosure_position,
            enclosure_position_prev,
            pipe_pitch,
            pipe_pitch_prev,
            pipe_tone,
            pipe_tone_prev,
            wind,
            wind_prev,
            wind_demand,
            ..
        } = self;

        // Receive Reverb IR
        if let Ok((request, loaded)) = ir_loader_rx.try_recv()
            && request == *ir_request
        {
            *convolvers = loaded.unwrap_or_else(|(path, reason)| {
                let _ = tui_tx.send(TuiMessage::ReverbFailed(path, reason));
                Vec::new()
            });
        }

        outputs.clear();
        let fade_step = buffer_size_frames as f32 / sample_rate as f32 / MOVE_FADE_SECS;
        for (index, gain) in perspective_gain.iter_mut().enumerate() {
            let target = if outputs.is_settled(index, *gain) {
                1.0
            } else {
                0.0
            };
            *gain += (target - *gain).clamp(-fade_step, fade_step);
        }
        enforce_voice_limit(voices, sample_rate, polyphony);

        // Update Tremulants
        let dt = buffer_size_frames as f32 / sample_rate as f32;
        let mut current_windchest_mods: HashMap<String, f32> = HashMap::new();

        for (trem_id, trem_def) in &organ.tremulants {
            let is_active = *active_tremulants_ids.get(trem_id).unwrap_or(&false);
            let target_level = if is_active { 1.0 } else { 0.0 };
            let lfo = tremulant_lfos
                .entry(trem_id.clone())
                .or_insert(TremulantLfo {
                    phase: 0.0,
                    current_level: 0.0,
                    rate: crate::wind::FlutterState::new(1),
                    depth: crate::wind::FlutterState::new(2),
                });

            if lfo.current_level != target_level {
                let rate = if is_active {
                    if trem_def.start_rate > 0.0 {
                        trem_def.start_rate
                    } else {
                        1000.0
                    }
                } else {
                    if trem_def.stop_rate > 0.0 {
                        trem_def.stop_rate
                    } else {
                        1000.0
                    }
                };
                let change = rate * dt;
                if lfo.current_level < target_level {
                    lfo.current_level = (lfo.current_level + change).min(target_level);
                } else {
                    lfo.current_level = (lfo.current_level - change).max(target_level);
                }
            }

            if lfo.current_level <= 0.0 && !is_active {
                continue;
            }

            let freq = if trem_def.period > 0.0 {
                1000.0 / trem_def.period
            } else {
                0.0
            };
            // A tremulant can waver in its speed and in its depth
            let waver = |flutter: &Option<crate::wind::Flutter>, state: &mut crate::wind::FlutterState| {
                flutter.as_ref().map_or(1.0, |flutter| 1.0 + state.advance(flutter, dt))
            };
            let freq = freq * waver(&trem_def.rate_flutter, &mut lfo.rate);
            let phase_inc = (freq * buffer_size_frames as f32) / sample_rate as f32;
            lfo.phase = (lfo.phase + phase_inc) % 1.0;

            let sine_val = (lfo.phase * std::f32::consts::TAU).sin();
            let am_swing = trem_def.amp_mod_depth * 0.01 * TREMULANT_AM_BOOST;
            let am_swing = am_swing * waver(&trem_def.depth_flutter, &mut lfo.depth).max(0.0);
            let active_am = 1.0 + (sine_val * am_swing * 0.5);
            let final_am = 1.0 + (active_am - 1.0) * lfo.current_level;

            for wc_group in organ.windchest_groups.values() {
                if wc_group.tremulant_ids.contains(trem_id) {
                    let existing =
                        *current_windchest_mods.get(&wc_group.id_str).unwrap_or(&1.0);
                    let new_mod = existing * final_am;
                    current_windchest_mods.insert(wc_group.id_str.clone(), new_mod);
                    // Handle unpadded ID (e.g. "1" vs "01")
                    let unpadded = wc_group.id_str.trim_start_matches('0');
                    let key_unpadded = if unpadded.is_empty() { "0" } else { unpadded };
                    if key_unpadded != wc_group.id_str {
                        current_windchest_mods.insert(key_unpadded.to_string(), new_mod);
                    }
                }
            }
        }

        // Crossfade Logic
        // Checks if any attack voices are waiting for their release samples to be ready
        let mut crossfades_to_start: Vec<(u64, u64)> = Vec::with_capacity(16);
        let waiting_voices: Vec<(u64, u64)> = voices
            .iter()
            .filter(|(_, voice)| voice.is_awaiting_release_sample)
            .filter_map(|(id, voice)| Some((*id, voice.release_voice_id?)))
            .collect();
        for (attack_id, release_id) in waiting_voices {
            if let Some(rv) = voices.get_mut(&release_id) {
                // Check if the release voice has enough data to start playing.
                // We need more than one buffer worth of data to be safe.
                // Check for the end first, as data can arrive in between.
                let is_finished = rv.is_stream_finished();
                if rv.is_waiting() {
                    // The pipe goes on until its release begins
                } else if !rv.input_buffer.is_empty() || rv.has_frames(buffer_size_frames + 1) {
                    crossfades_to_start.push((attack_id, release_id));
                } else if is_finished {
                    // If the loader finished but gave us no data, abort the wait
                    crossfades_to_start.push((attack_id, u64::MAX));
                }
            } else {
                // Release voice died?
                crossfades_to_start.push((attack_id, u64::MAX));
            }
        }

        // Apply the crossfade state changes
        for (aid, rid) in crossfades_to_start {
            if let Some(av) = voices.get_mut(&aid) {
                av.is_fading_out = true;
                av.is_awaiting_release_sample = false;
                av.release_voice_id = None;
            }
            if rid != u64::MAX {
                if let Some(rv) = voices.get_mut(&rid) {
                    rv.is_fading_in = true;
                }
            }
        }

        // The wind: the pipes whose keys are held take from their chests
        if let Some(wind) = wind {
            wind_prev.copy_from_slice(wind.pressures());
            wind_demand.fill(0.0);
            let sounding = voices.values().filter(|voice| {
                voice.is_attack_sample && !voice.is_fading_out && !voice.is_waiting()
            });
            for pipe in sounding.filter_map(|voice| voice.wind) {
                if let Some(demand) = wind_demand.get_mut(pipe.compartment) {
                    *demand += pipe.demand();
                }
            }
            wind.advance(buffer_size_frames as f32 / sample_rate as f32, wind_demand);
        }
        let wind_now = wind.as_ref().map_or(&[][..], |wind| wind.pressures());

        // Voice Processing Loop
        for (voice_id, voice) in voices.iter_mut() {
            if voice.is_fading_out && voice.fade_level <= 0.0001 {
                voices_to_remove.push(*voice_id);
                continue;
            }

            // What the pipe does with its wind by itself: it gets less while
            // its key goes down slowly, and it can waver
            let (breath_start, breath_end) = match voice.wind {
                Some(wind) => voice.breath.advance(&wind, dt),
                None => ((1.0, 1.0), (1.0, 1.0)),
            };

            // Calculate Tremulant Impact
            let (trem_start_am, trem_end_am) = if let Some(wc_id) = &voice.windchest_group_id {
                let start = *prev_windchest_mods.get(wc_id).unwrap_or(&1.0);
                let end = *current_windchest_mods.get(wc_id).unwrap_or(&1.0);
                (1.0 + (start - 1.0) * breath_start.1, 1.0 + (end - 1.0) * breath_end.1)
            } else {
                (1.0, 1.0)
            };

            // A slider of the console can retune the pipe
            let (tuned_start, tuned_end) = voice.pitch.map_or((1.0, 1.0), |(index, per_step)| {
                let tuned = |steps: &[f32]| {
                    let steps = steps.get(index).copied().unwrap_or(0.0);
                    (1.0 + steps * per_step).clamp(0.5, 2.0)
                };
                (tuned(pipe_pitch_prev), tuned(pipe_pitch))
            });
            // No pipe is tuned perfectly
            let out_of_tune = 1.0 + voice.detune.clamp(-0.15, 0.15);
            let (tuned_start, tuned_end) = (tuned_start * out_of_tune, tuned_end * out_of_tune);
            // Weak wind makes the pipe softer, lower and duller
            let blown_at = |pressures: &[f32], flow: f32| {
                let wind = voice.wind.as_ref();
                let pressure = wind.and_then(|w| pressures.get(w.compartment));
                match (wind, pressure) {
                    (Some(wind), Some(pressure)) => wind.sound_with(*pressure, flow),
                    _ => (1.0, 1.0, 1.0),
                }
            };
            let blown_start = blown_at(wind_prev, breath_start.0);
            let blown_end = blown_at(wind_now, breath_end.0);
            let pitch_start = (1.0 + (trem_start_am - 1.0) * 0.1) * tuned_start * blown_start.1;
            let pitch_end = (1.0 + (trem_end_am - 1.0) * 0.1) * tuned_end * blown_end.1;
            let avg_pitch = (pitch_start + pitch_end) * 0.5;

            let needed_frames_float = buffer_size_frames as f32 * avg_pitch;
            let needed_frames = needed_frames_float.ceil() as usize + 2; // +2 for interpolation safety
            let needed_samples = needed_frames * CHANNEL_COUNT;

            // Fill Buffer. A few extra frames are for rounding while the pitch changes.
            // Check for the end first, as data can arrive in between.
            let is_finished = voice.is_stream_finished();
            voice.fill_input_buffer(needed_frames + 4);

            // Check actual available data
            let total_valid_samples = voice.input_buffer.len() - voice.buffer_start_idx;
            if total_valid_samples < needed_samples {
                if is_finished {
                    voices_to_remove.push(*voice_id);
                }
                continue;
            }

            // Create a SAFE slice of the valid data we are about to read.
            let input_slice = &voice.input_buffer[voice.buffer_start_idx..];

            // Envelope
            let env_start = voice.fade_level;
            let mut env_end = env_start;
            if voice.is_fading_in {
                env_end =
                    (env_start + voice.fade_increment * buffer_size_frames as f32).min(1.0);
                if env_end >= 1.0 {
                    voice.is_fading_in = false;
                }
            } else if voice.is_fading_out {
                env_end =
                    (env_start - voice.fade_increment * buffer_size_frames as f32).max(0.0);
            }
            voice.fade_level = env_end;

            // Swell-box position and the fade of the perspective, ramped like
            // the tremulant so that changes never click.
            let fade_in = |gains: &[f32]| voice.perspective.map_or(1.0, |p| gains[p]);
            let mut dyn_start = fade_in(perspective_gain_prev);
            let mut dyn_end = fade_in(perspective_gain);
            for &e in voice.enclosures.iter() {
                dyn_start *= enclosure_gain_prev.get(e).copied().unwrap_or(1.0);
                dyn_end *= enclosure_gain.get(e).copied().unwrap_or(1.0);
            }
            dyn_start *= blown_start.0;
            dyn_end *= blown_end.0;

            // A closing swell box also dulls the tone, and a slider can change it
            let tone = voice.swell_tone.as_ref();
            let treble_at = |positions: &[f32], tones: &[f32]| {
                tone.map_or(1.0, |t| t.treble_at(positions, tones))
            };
            // (what is too little to be heard isn't worth the filter)
            let blown_tone = |tone: f32| if (tone - 1.0).abs() < 0.01 { 1.0 } else { tone };
            let mut treble =
                treble_at(enclosure_position_prev, pipe_tone_prev) * blown_tone(blown_start.2);
            let treble_end = treble_at(enclosure_position, pipe_tone) * blown_tone(blown_end.2);
            let treble_delta = (treble_end - treble) / buffer_size_frames as f32;
            let is_box_open = treble == 1.0 && treble_end == 1.0;
            if is_box_open {
                if let Some(tone) = voice.swell_tone.as_mut() {
                    tone.pause();
                }
            }
            let mut swell_tone = voice.swell_tone.as_mut().filter(|_| !is_box_open);

            let gain_delta = (trem_end_am * env_end * dyn_end
                - trem_start_am * env_start * dyn_start)
                / buffer_size_frames as f32;
            let mut current_gain_scalar = trem_start_am * env_start * dyn_start * voice.gain;

            let mix_buffer = outputs.buffer_of(voice.perspective);
            let mix_chunks = mix_buffer.chunks_exact_mut(CHANNEL_COUNT);
            let is_fast_path = (avg_pitch - 1.0).abs() < 0.00001;

            if is_fast_path {
                // Safe Fast Path
                // No resampling. We map input samples 1:1 to output samples.
                let start_offset = voice.cursor_pos.round() as usize * CHANNEL_COUNT;
                let end_offset = start_offset + buffer_size_frames * CHANNEL_COUNT;

                // Ensure we don't read past the end (should be covered by needed_samples check, but strict safety requires this)
                if let Some(valid_chunk) = input_slice.get(start_offset..end_offset) {
                    // ZIP allows the compiler to remove bounds checks and use SIMD
                    let frames = mix_chunks.zip(valid_chunk.chunks_exact(CHANNEL_COUNT));
                    if let Some(tone) = &mut swell_tone {
                        for (mix, input_frame) in frames {
                            let (l, r) = tone.process(input_frame[0], input_frame[1], treble);
                            mix[0] += l * current_gain_scalar;
                            mix[1] += r * current_gain_scalar;

                            current_gain_scalar += gain_delta;
                            treble += treble_delta;
                        }
                    } else {
                        for (mix, input_frame) in frames {
                            // input_frame is guaranteed to have 2 elements [L, R]
                            let l = input_frame[0];
                            let r = input_frame[1];
                            mix[0] += l * current_gain_scalar;
                            mix[1] += r * current_gain_scalar;

                            current_gain_scalar += gain_delta;
                        }
                    }
                }

                // Advance cursor
                voice.cursor_pos =
                    (voice.cursor_pos.round() as usize + buffer_size_frames) as f32;
            } else {
                // Safe Slow Path
                // Linear Interpolation.
                let pitch_delta = (pitch_end - pitch_start) / buffer_size_frames as f32;
                let mut current_pitch_rate = pitch_start;

                // We hinted to the compiler earlier that we have 'needed_samples'.
                // This assert helps the optimizer hoist bounds checks out of the loop.
                assert!(input_slice.len() >= needed_samples);

                for mix in mix_chunks {
                    let idx = voice.cursor_pos.floor() as usize;
                    let frac = voice.cursor_pos - idx as f32;
                    let idx_stereo = idx * CHANNEL_COUNT;

                    // Standard indexing is safe here.
                    // Because of the assert above, LLVM knows these indices are valid.
                    let s0_l = input_slice[idx_stereo];
                    let s0_r = input_slice[idx_stereo + 1];
                    let s1_l = input_slice[idx_stereo + 2];
                    let s1_r = input_slice[idx_stereo + 3];

                    let mut out_l = s0_l + (s1_l - s0_l) * frac;
                    let mut out_r = s0_r + (s1_r - s0_r) * frac;
                    if let Some(tone) = &mut swell_tone {
                        (out_l, out_r) = tone.process(out_l, out_r, treble);
                        treble += treble_delta;
                    }

                    mix[0] += out_l * current_gain_scalar;
                    mix[1] += out_r * current_gain_scalar;

                    voice.cursor_pos += current_pitch_rate;
                    current_gain_scalar += gain_delta;
                    current_pitch_rate += pitch_delta;
                }
            }

            if let Some(tone) = swell_tone {
                tone.settle();
            }

            // Lazy Cleanup
            // Instead of draining, just advance the integer start index
            let samples_consumed_int = voice.cursor_pos.floor() as usize;
            if samples_consumed_int > 0 {
                // Move the "virtual" start of the buffer forward
                voice.buffer_start_idx += samples_consumed_int * CHANNEL_COUNT;
                // Adjust cursor to be relative to the new start
                voice.cursor_pos -= samples_consumed_int as f32;
            }

            if voice.is_fading_out && voice.fade_level == 0.0 {
                voices_to_remove.push(*voice_id);
            }
        }

        *prev_windchest_mods = current_windchest_mods;
        perspective_gain_prev.copy_from_slice(perspective_gain);
        enclosure_gain_prev.copy_from_slice(enclosure_gain);
        enclosure_position_prev.copy_from_slice(enclosure_position);
        pipe_pitch_prev.copy_from_slice(pipe_pitch);
        pipe_tone_prev.copy_from_slice(pipe_tone);

        // Remove voices
        if !voices_to_remove.is_empty() {
            for vid in voices_to_remove.iter() {
                if let Some(voice) = voices.remove(vid) {
                    let _ = finished_voice_tx.send(voice);
                }
            }
            voices_to_remove.clear();
        }

        // Apply Reverb & Global Gain
        let wet_dry_ratio = *wet_dry_ratio;
        if wet_dry_ratio > 0.0 && !convolvers.is_empty() {
            let dl = (1.0 - wet_dry_ratio) * system_gain;
            let wl = wet_dry_ratio * system_gain;
            for (mix_buffer, convolver) in outputs.buffers().zip(convolvers) {
                for i in 0..buffer_size_frames {
                    reverb_dry_l[i] = mix_buffer[i * 2];
                    reverb_dry_r[i] = mix_buffer[i * 2 + 1];
                }
                convolver.process(reverb_dry_l, reverb_dry_r, wet_buffer_l, wet_buffer_r);
                for i in 0..buffer_size_frames {
                    mix_buffer[i * 2] = (mix_buffer[i * 2] * dl) + (wet_buffer_l[i] * wl);
                    mix_buffer[i * 2 + 1] = (mix_buffer[i * 2 + 1] * dl) + (wet_buffer_r[i] * wl);
                }
            }
        } else {
            for s in outputs.buffers().flatten() {
                *s *= system_gain;
            }
        }

        // Recording & Monitoring
        if audio_recorder.is_some() {
            outputs.write_stereo(stereo_buffer);
        }
        audio_recorder.take_if(|recorder| !recorder.push(stereo_buffer));
        outputs.add_test_tone();
        outputs.interleave(output_buffer);

        self.frames_rendered += buffer_size_frames as u64;
        &self.output_buffer
    }
}
