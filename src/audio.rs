use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, ErrorKind, FromSample, HostId, SampleFormat, SizedSample, Stream,
    StreamConfig, SupportedBufferSize,
};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::TuiMessage;
use crate::app::{ActiveNote, AppMessage};
use crate::midi_recorder::MidiRecorder;
use crate::organ::Organ;

use crate::audio_convolver::StereoConvolver;
use crate::audio_event::{enforce_voice_limit, process_message, process_note_on};
use crate::audio_loader::run_loader_job;
use crate::audio_recorder::AudioRecorder;
use crate::voice::{CHANNEL_COUNT, SpawnJob, TREMULANT_AM_BOOST, TremulantLfo, Voice};

// Handle struct that manages the lifecycle for the audio thread
#[allow(dead_code)]
pub struct AudioHandle {
    stream: Stream,
    stop_signal: Arc<AtomicBool>,
}

// When main.rs drops this handle, we signal the thread to quit
impl Drop for AudioHandle {
    fn drop(&mut self) {
        log::info!("[Audio] Stopping audio processing thread...");
        self.stop_signal.store(true, Ordering::SeqCst);
    }
}

/// Helper to format the unique identifier for a device: "[Host] DeviceName"
fn format_device_id(host_id: HostId, device_name: &str) -> String {
    format!("[{:?}] {}", host_id, device_name)
}

/// Helper to parse "[Host] DeviceName" back into a HostId and a Device Name
fn parse_device_id(full_id: &str) -> Option<(HostId, String)> {
    let start_bracket = full_id.find('[')?;
    let end_bracket = full_id.find(']')?;

    if start_bracket != 0 || end_bracket <= start_bracket {
        return None;
    }

    let host_str = &full_id[1..end_bracket];
    let device_name = full_id[end_bracket + 1..].trim().to_string();

    // Determine HostId from string (Case sensitive debug matching)
    let available = cpal::available_hosts();
    for host_id in available {
        if format!("{:?}", host_id) == host_str {
            return Some((host_id, device_name));
        }
    }
    None
}

/// Returns the backend's device ID from "[Host] "Name"/Ok(DeviceId(Host, "ID"))"
fn backend_device_id(full_name: &str) -> Option<&str> {
    let (_, id) = full_name.rsplit_once("/Ok(DeviceId(")?;
    let (_, id) = id.split_once(", ")?;
    let id = id.strip_suffix("))")?.trim_matches('"');
    // cpal before 0.18 named the JACK output after its client
    Some(if id == "cpal_client_out" {
        "output"
    } else {
        id
    })
}

/// Checks if two identifiers mean the same device, even if its display name has changed.
/// cpal updates and driver updates can do that, while the ID stays the same.
pub fn is_same_device(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let host = |name: &str| name.split_once(']').map(|(host, _)| host.to_string());
    match (backend_device_id(a), backend_device_id(b)) {
        (Some(id_a), Some(id_b)) => host(a) == host(b) && id_a.eq_ignore_ascii_case(id_b),
        _ => false,
    }
}

/// Buffer sizes to try when opening a stream, in order of preference.
/// The reported minimum is respected, as WASAPI accepts smaller sizes but still asks for
/// that many frames at once. The maximum is not, as WASAPI accepts and uses larger ones.
/// Limits can also be wrong for the chosen sample rate, so other sizes follow.
fn buffer_size_candidates(requested: u32, supported: &SupportedBufferSize) -> Vec<u32> {
    let mut sizes = Vec::new();
    if let SupportedBufferSize::Range { min, max } = supported {
        let at_least_min = requested.max(*min);
        sizes.extend([at_least_min, at_least_min.min(*max)]);
    }
    sizes.push(requested);
    // Prefer larger sizes, as smaller ones are more likely to cause underruns
    sizes.extend((1..=4).filter_map(|n| requested.checked_mul(1 << n)));
    sizes.extend((1..=4).map(|n| requested >> n));

    let mut seen = HashSet::new();
    sizes.retain(|&size| size > 0 && seen.insert(size));
    sizes
}

/// Helper to locate a specific device based on our custom identifier string
fn get_device_by_name(name_opt: Option<String>) -> Result<(Device, StreamConfig)> {
    // If no name provided, use system default
    let (device, config) = if let Some(full_name) = name_opt {
        // Parse the "[Host] Name" format
        if let Some((host_id, dev_name)) = parse_device_id(&full_name) {
            log::info!(
                "[Audio] Attempting to find device on host {:?}: '{}'",
                host_id,
                dev_name
            );
            let host = cpal::host_from_id(host_id)?;

            let mut found_device = None;

            // Iterate devices on this specific host
            if let Ok(devices) = host.output_devices() {
                for d in devices {
                    match d.supported_output_configs() {
                        Ok(mut configs) => {
                            if configs.next().is_some() {
                                if let Ok(description) = d.description() {
                                    let candidate = format_device_id(
                                        host_id,
                                        &format!("{:?}/{:?}", description.name(), d.id()),
                                    );
                                    if is_same_device(&candidate, &full_name) {
                                        found_device = Some(d);
                                        break;
                                    }
                                }
                            } else {
                                log::warn!(
                                    "[Audio] Device {:?} found, but it has 0 supported configs. Skipping.",
                                    d.id()
                                );
                            }
                        }
                        Err(e) => {
                            log::warn!(
                                "[Audio] Device '{:?}' failed config query: {}. Skipping.",
                                d.id(),
                                e
                            );
                        }
                    }
                }
            }

            let device = found_device
                .ok_or_else(|| anyhow!("Device '{}' not found on host {:?}", dev_name, host_id))?;
            let config = device.default_output_config()?;
            (device, config)
        } else {
            // Fallback if parsing fails (legacy name or direct system default)
            log::warn!(
                "[Audio] Could not parse device string '{}', falling back to default host.",
                full_name
            );
            let host = cpal::default_host();
            let device = host
                .default_output_device()
                .ok_or_else(|| anyhow!("No default device available"))?;
            let config = device.default_output_config()?;
            (device, config)
        }
    } else {
        // Absolute Default
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow!("No default device available"))?;
        let config = device.default_output_config()?;
        (device, config)
    };

    Ok((device, config.into()))
}

pub fn get_supported_sample_rates(device_name: Option<String>) -> Result<Vec<u32>> {
    let (device, _) = get_device_by_name(device_name)?;

    let supported_configs = device.supported_output_configs()?;
    let mut available_rates = Vec::new();
    let standard_rates = [44100, 48000, 88200, 96000, 176400, 192000];
    for config_range in supported_configs {
        let min = config_range.min_sample_rate();
        let max = config_range.max_sample_rate();
        for &rate in &standard_rates {
            if rate >= min && rate <= max && !available_rates.contains(&rate) {
                available_rates.push(rate);
            }
        }
    }
    available_rates.sort();
    if available_rates.is_empty() {
        available_rates.push(48000);
    }
    Ok(available_rates)
}

/// Returns a list of all devices across all available hosts.
/// Format: "[HostID] DeviceName/DeviceID"
pub fn get_audio_device_names() -> Result<Vec<String>> {
    let available_hosts = cpal::available_hosts();
    let mut names = Vec::new();

    log::info!("[Audio] Scanning hosts: {:?}", available_hosts);

    for host_id in available_hosts {
        let host = match cpal::host_from_id(host_id) {
            Ok(h) => h,
            Err(e) => {
                log::warn!("[Audio] Failed to init host {:?}: {}", host_id, e);
                continue;
            }
        };

        match host.output_devices() {
            Ok(devices) => {
                for device in devices {
                    let dev_description = device.description()?;
                    let dev_id = device.id();
                    let dev_name = dev_description.name();
                    let full_id =
                        format_device_id(host_id, format!("{:?}/{:?}", dev_name, dev_id).as_str());
                    log::info!("Found device: {:?}", full_id);
                    names.push(full_id);
                }
            }
            Err(e) => {
                log::warn!("[Audio] Host {:?} failed to list devices: {}", host_id, e);
            }
        }
    }

    if names.is_empty() {
        return Err(anyhow!("No audio devices found on any host."));
    }

    Ok(names)
}

#[allow(non_snake_case)]
pub fn get_default_audio_device_name() -> Result<Option<String>> {
    let host = cpal::default_host();
    match host.default_output_device() {
        Some(device) => {
            let dev_description = device.description()?;
            let dev_id = device.id();
            let dev_name = dev_description.name();
            let full_id =
                format_device_id(host.id(), format!("{:?}/{:?}", dev_name, dev_id).as_str());
            Ok(Some(format_device_id(host.id(), &full_id)))
        }
        None => Ok(None),
    }
}

/// Spawns the dedicated audio processing thread.
fn spawn_audio_processing_thread<P>(
    rx: mpsc::Receiver<AppMessage>,
    mut producer: P,
    organ: Arc<Organ>,
    sample_rate: u32,
    buffer_size_frames: usize,
    mut system_gain: f32,
    mut polyphony: usize,
    max_new_voices_per_block: usize,
    tui_tx: mpsc::Sender<TuiMessage>,
    shared_midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    stop_signal: Arc<AtomicBool>,
) where
    P: Producer<Item = f32> + Send + 'static,
{
    let (ir_loader_tx, ir_loader_rx) = mpsc::channel::<Result<StereoConvolver>>();
    let (spawner_tx, spawner_rx) = mpsc::channel::<SpawnJob>();

    // Background Thread: Spawner / Loader
    thread::spawn(move || {
        log::info!("[SpawnerThread] Started.");
        for job in spawner_rx {
            // Detached thread for each voice load to allow concurrency
            thread::spawn(move || {
                run_loader_job(job);
            });
        }
        log::info!("[SpawnerThread] Shutting down.");
    });

    // Real-time Audio Processing Thread
    thread::spawn(move || {
        let stop_name_to_index_map: HashMap<String, usize> = organ
            .stops
            .iter()
            .enumerate()
            .map(|(i, stop)| (stop.name.clone(), i))
            .collect();

        let mut active_notes: HashMap<u8, Vec<ActiveNote>> = HashMap::new();
        let mut voices: HashMap<u64, Voice> = HashMap::with_capacity(128);
        let mut voice_counter: u64 = 0;

        let mut mix_buffer: Vec<f32> = vec![0.0; buffer_size_frames * CHANNEL_COUNT];
        // Scratch buffers for Reverb
        let mut reverb_dry_l: Vec<f32> = vec![0.0; buffer_size_frames];
        let mut reverb_dry_r: Vec<f32> = vec![0.0; buffer_size_frames];
        let mut wet_buffer_l: Vec<f32> = vec![0.0; buffer_size_frames];
        let mut wet_buffer_r: Vec<f32> = vec![0.0; buffer_size_frames];

        let mut convolver = StereoConvolver::new(buffer_size_frames);
        let mut wet_dry_ratio: f32 = 0.0;

        let mut voices_to_remove: Vec<u64> = Vec::with_capacity(32);
        let buffer_duration_secs = buffer_size_frames as f32 / sample_rate as f32;

        let mut last_ui_update = Instant::now();
        let ui_update_interval = Duration::from_millis(250);
        let mut last_reported_voice_count: usize = usize::MAX;
        let mut max_load_accumulator = 0.0f32;

        let mut pending_note_queue: VecDeque<AppMessage> = VecDeque::with_capacity(64);
        let mut active_tremulants_ids: HashMap<String, bool> = HashMap::new();
        let mut tremulant_lfos: HashMap<String, TremulantLfo> = HashMap::new();
        let mut prev_windchest_mods: HashMap<String, f32> = HashMap::new();
        // Worst-case: needed_frames = ceil(buffer_size_frames * pitch_max) + 2, and
        // to_read = min(available, needed_frames * 2). Sized for pitch_max = 2.0 (well
        // beyond any realistic tremulant modulation) so resize never fires on the audio thread.
        let scratch_capacity = (buffer_size_frames * 2 + 2) * 2 * CHANNEL_COUNT;
        let mut scratch_read_buffer: Vec<f32> = vec![0.0; scratch_capacity];
        let mut audio_recorder: Option<AudioRecorder> = None;

        loop {
            // Check for stop signal
            if stop_signal.load(Ordering::Relaxed) {
                log::info!("[AudioThread] Stop signal received. Exiting.");
                break;
            }

            let start_time = Instant::now();

            // Drain incoming messages from UI to internal queue
            // We differentiate "Immediate" vs "Deferrable" events
            while let Ok(msg) = rx.try_recv() {
                if stop_signal.load(Ordering::Relaxed) {
                    log::info!("[AudioThread] Stop signal received. Exiting.");
                    break;
                }
                match msg {
                    AppMessage::NoteOn(..) => pending_note_queue.push_back(msg),
                    _ => process_message(
                        msg,
                        &mut wet_dry_ratio,
                        &mut system_gain,
                        &mut polyphony,
                        &ir_loader_tx,
                        sample_rate,
                        buffer_size_frames,
                        &mut active_notes,
                        &organ,
                        &mut voices,
                        &mut voice_counter,
                        &stop_name_to_index_map,
                        &spawner_tx,
                        &mut pending_note_queue,
                        &mut active_tremulants_ids,
                        &mut audio_recorder,
                        &tui_tx,
                        &shared_midi_recorder,
                    ),
                }
            }

            // Throttle Note Ons
            let mut new_voice_count = 0;
            while new_voice_count < max_new_voices_per_block {
                if let Some(msg) = pending_note_queue.pop_front() {
                    process_note_on(
                        msg,
                        &mut active_notes,
                        &organ,
                        &mut voices,
                        &mut voice_counter,
                        &stop_name_to_index_map,
                        sample_rate,
                        &spawner_tx,
                    );
                    new_voice_count += 1;
                } else {
                    break;
                }
            }

            // Receive Reverb IR
            if let Ok(Ok(conv)) = ir_loader_rx.try_recv() {
                convolver = conv;
                if wet_dry_ratio == 0.0 {
                    wet_dry_ratio = 0.3;
                }
            }

            mix_buffer.fill(0.0);
            enforce_voice_limit(&mut voices, sample_rate, polyphony);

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
                let phase_inc = (freq * buffer_size_frames as f32) / sample_rate as f32;
                lfo.phase = (lfo.phase + phase_inc) % 1.0;

                let sine_val = (lfo.phase * std::f32::consts::TAU).sin();
                let am_swing = trem_def.amp_mod_depth * 0.01 * TREMULANT_AM_BOOST;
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
            for (attack_id, attack_voice) in voices.iter() {
                if attack_voice.is_awaiting_release_sample {
                    if let Some(release_id) = attack_voice.release_voice_id {
                        if let Some(rv) = voices.get(&release_id) {
                            // Check if the release voice has buffered enough data to start playing
                            // We need at least one buffer worth of data to be safe
                            let frames_buffered = rv.input_buffer.len() / CHANNEL_COUNT;
                            let rb_available = rv.consumer.occupied_len() / CHANNEL_COUNT;

                            // Condition: Either we have data in the input buffer,
                            // OR the ringbuffer has enough to fill it.
                            if frames_buffered > 0 || rb_available > buffer_size_frames {
                                crossfades_to_start.push((*attack_id, release_id));
                            } else if rv.is_finished.load(Ordering::Relaxed) {
                                // If the loader finished but gave us no data, abort the wait
                                crossfades_to_start.push((*attack_id, u64::MAX));
                            }
                        } else {
                            // Release voice died?
                            crossfades_to_start.push((*attack_id, u64::MAX));
                        }
                    }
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

            // Voice Processing Loop
            for (voice_id, voice) in voices.iter_mut() {
                if voice.is_fading_out && voice.fade_level <= 0.0001 {
                    voices_to_remove.push(*voice_id);
                    continue;
                }

                // Calculate Tremulant Impact
                let (trem_start_am, trem_end_am) = if let Some(wc_id) = &voice.windchest_group_id {
                    let start = *prev_windchest_mods.get(wc_id).unwrap_or(&1.0);
                    let end = *current_windchest_mods.get(wc_id).unwrap_or(&1.0);
                    (start, end)
                } else {
                    (1.0, 1.0)
                };

                let pitch_start = 1.0 + (trem_start_am - 1.0) * 0.1;
                let pitch_end = 1.0 + (trem_end_am - 1.0) * 0.1;
                let avg_pitch = (pitch_start + pitch_end) * 0.5;

                // Buffer Management (Lazy Compaction)
                let needed_frames_float = buffer_size_frames as f32 * avg_pitch;
                let needed_frames = needed_frames_float.ceil() as usize + 2; // +2 for interpolation safety
                let needed_samples = needed_frames * CHANNEL_COUNT;

                // If the buffer is getting too full/fragmented, compact it now.
                // We keep valid data from buffer_start_idx onwards.
                if voice.buffer_start_idx + needed_samples > voice.input_buffer.capacity() {
                    let remaining = voice.input_buffer.len() - voice.buffer_start_idx;
                    voice.input_buffer.copy_within(voice.buffer_start_idx.., 0);
                    voice.input_buffer.truncate(remaining);
                    voice.buffer_start_idx = 0;
                }

                // Fill Buffer
                let available = voice.consumer.occupied_len() / CHANNEL_COUNT;
                let to_read = available.min(needed_frames * 2);

                if to_read > 0 {
                    let read_samples = to_read * CHANNEL_COUNT;
                    debug_assert!(read_samples <= scratch_read_buffer.len());
                    let _ = voice
                        .consumer
                        .pop_slice(&mut scratch_read_buffer[..read_samples]);
                    voice
                        .input_buffer
                        .extend_from_slice(&scratch_read_buffer[..read_samples]);
                }

                // Check actual available data
                let total_valid_samples = voice.input_buffer.len() - voice.buffer_start_idx;
                if total_valid_samples < needed_samples {
                    if voice.is_finished.load(Ordering::Relaxed) {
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

                let gain_delta =
                    (trem_end_am * env_end - trem_start_am * env_start) / buffer_size_frames as f32;
                let mut current_gain_scalar = trem_start_am * env_start * voice.gain;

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
                        for (mix, input_frame) in
                            mix_chunks.zip(valid_chunk.chunks_exact(CHANNEL_COUNT))
                        {
                            // input_frame is guaranteed to have 2 elements [L, R]
                            let l = input_frame[0];
                            let r = input_frame[1];
                            mix[0] += l * current_gain_scalar;
                            mix[1] += r * current_gain_scalar;

                            current_gain_scalar += gain_delta;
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

                        let out_l = s0_l + (s1_l - s0_l) * frac;
                        let out_r = s0_r + (s1_r - s0_r) * frac;

                        mix[0] += out_l * current_gain_scalar;
                        mix[1] += out_r * current_gain_scalar;

                        voice.cursor_pos += current_pitch_rate;
                        current_gain_scalar += gain_delta;
                        current_pitch_rate += pitch_delta;
                    }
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

            prev_windchest_mods = current_windchest_mods;

            // Remove voices
            if !voices_to_remove.is_empty() {
                for vid in voices_to_remove.iter() {
                    voices.remove(vid);
                }
                voices_to_remove.clear();
            }

            // Apply Reverb & Global Gain
            let apply_reverb = wet_dry_ratio > 0.0 && convolver.is_loaded;
            if apply_reverb {
                for i in 0..buffer_size_frames {
                    reverb_dry_l[i] = mix_buffer[i * 2];
                    reverb_dry_r[i] = mix_buffer[i * 2 + 1];
                }
                convolver.process(
                    &reverb_dry_l,
                    &reverb_dry_r,
                    &mut wet_buffer_l,
                    &mut wet_buffer_r,
                );
                let dl = (1.0 - wet_dry_ratio) * system_gain;
                let wl = wet_dry_ratio * system_gain;
                for i in 0..buffer_size_frames {
                    mix_buffer[i * 2] = (mix_buffer[i * 2] * dl) + (wet_buffer_l[i] * wl);
                    mix_buffer[i * 2 + 1] = (mix_buffer[i * 2 + 1] * dl) + (wet_buffer_r[i] * wl);
                }
            } else {
                for s in mix_buffer.iter_mut() {
                    *s *= system_gain;
                }
            }

            // Recording & Monitoring
            if let Some(rec) = &mut audio_recorder {
                rec.push(&mix_buffer);
            }

            let duration = start_time.elapsed();
            let load = duration.as_secs_f32() / buffer_duration_secs;
            if load > max_load_accumulator {
                max_load_accumulator = load;
            }

            if last_ui_update.elapsed() >= ui_update_interval {
                let current_voice_count = voices.len();
                if current_voice_count != last_reported_voice_count {
                    let _ = tui_tx.send(TuiMessage::ActiveVoicesUpdate(current_voice_count));
                    last_reported_voice_count = current_voice_count;
                }
                let _ = tui_tx.send(TuiMessage::CpuLoadUpdate(max_load_accumulator));
                max_load_accumulator = 0.0;
                last_ui_update = Instant::now();
            }

            // Push to Audio Driver
            let mut offset = 0;
            let needed = mix_buffer.len();
            while offset < needed {
                if stop_signal.load(Ordering::Relaxed) {
                    log::info!("[AudioThread] Stop signal received. Exiting.");
                    break;
                }
                let pushed = producer.push_slice(&mix_buffer[offset..needed]);
                offset += pushed;
                if offset < needed {
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
    });
}

pub fn start_audio_playback(
    rx: mpsc::Receiver<AppMessage>,
    organ: Arc<Organ>,
    requested_buffer_size: usize,
    gain: f32,
    polyphony: usize,
    max_new_voices_per_block: usize,
    audio_device_name: Option<String>,
    sample_rate: u32,
    tui_tx: mpsc::Sender<TuiMessage>,
    shared_midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
) -> Result<AudioHandle> {
    let (device, mut stream_config) = get_device_by_name(audio_device_name)?;

    let device_description = device.description()?;
    let device_name = device_description.name();
    log::info!("[Cpal] Using device: {}", device_name);

    // Find Best Config
    let supported_configs = device.supported_output_configs()?;

    let mut valid_configs: Vec<_> = supported_configs
        .filter(|c| {
            c.channels() >= 2
                && c.min_sample_rate() <= sample_rate
                && c.max_sample_rate() >= sample_rate
        })
        .collect();

    if valid_configs.is_empty() {
        return Err(anyhow!(
            "No supported config found for {}Hz with 2+ channels",
            sample_rate
        ));
    }

    // Prefer the channel count the stream is opened with, as limits can differ between them
    valid_configs.sort_by_key(|c| {
        (
            c.sample_format() != SampleFormat::F32,
            c.channels() != stream_config.channels,
        )
    });

    let best_config_range = &valid_configs[0];
    let sample_format = best_config_range.sample_format();

    stream_config.sample_rate = sample_rate;

    let mix_channels = 2;
    let stop_signal = Arc::new(AtomicBool::new(false));
    let err_callback = |err: cpal::Error| log::error!("[Stream Error] {}", err);
    let device_channels = stream_config.channels as usize;

    // Open the stream with the first buffer size the device accepts
    let mut buffer_sizes = buffer_size_candidates(
        requested_buffer_size as u32,
        best_config_range.buffer_size(),
    )
    .into_iter()
    .peekable();
    let (stream, producer, actual_buffer_frames) = loop {
        let buffer_frames = buffer_sizes
            .next()
            .ok_or_else(|| anyhow!("Invalid audio buffer size: {}", requested_buffer_size))?;
        stream_config.buffer_size = BufferSize::Fixed(buffer_frames);

        // Setup Ring Buffer
        let ring_buf = HeapRb::<f32>::new(buffer_frames as usize * mix_channels * 3);
        let (producer, consumer) = ring_buf.split();

        let result = match sample_format {
            SampleFormat::F32 => build_stream::<f32>(
                &device,
                stream_config,
                consumer,
                device_channels,
                tui_tx.clone(),
                err_callback,
            ),
            SampleFormat::I32 => build_stream::<i32>(
                &device,
                stream_config,
                consumer,
                device_channels,
                tui_tx.clone(),
                err_callback,
            ),
            SampleFormat::I16 => build_stream::<i16>(
                &device,
                stream_config,
                consumer,
                device_channels,
                tui_tx.clone(),
                err_callback,
            ),
            SampleFormat::U16 => build_stream::<u16>(
                &device,
                stream_config,
                consumer,
                device_channels,
                tui_tx.clone(),
                err_callback,
            ),
            _ => {
                let errormessage = format!("Unsupported sample format: {:?}", sample_format);
                log::error!("{:?}", errormessage.to_string());
                return Err(anyhow!(errormessage));
            }
        };

        match result {
            Ok(stream) => break (stream, producer, buffer_frames as usize),
            Err(e) if e.kind() == ErrorKind::UnsupportedConfig && buffer_sizes.peek().is_some() => {
                log::warn!("[Cpal] Buffer size {} not accepted: {}", buffer_frames, e);
            }
            Err(e) => return Err(e.into()),
        }
    };

    log::info!(
        "[Cpal] Final Config: Rate={}Hz, Channels={}, Format={:?}, Buffer={:?}",
        stream_config.sample_rate,
        stream_config.channels,
        sample_format,
        stream_config.buffer_size
    );

    spawn_audio_processing_thread(
        rx,
        producer,
        organ,
        stream_config.sample_rate,
        actual_buffer_frames,
        gain,
        polyphony,
        max_new_voices_per_block,
        tui_tx,
        shared_midi_recorder,
        stop_signal.clone(),
    );

    stream.play()?;
    Ok(AudioHandle {
        stream,
        stop_signal,
    })
}

// Helper to handle different sample formats (F32, I16, U16) in a generic way
fn build_stream<T>(
    device: &Device,
    config: StreamConfig,
    mut consumer: impl Consumer<Item = f32> + Send + 'static,
    device_channels: usize,
    tui_tx: mpsc::Sender<TuiMessage>,
    err_fn: impl Fn(cpal::Error) + Send + 'static,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let mut stereo_read_buffer: Vec<f32> = Vec::with_capacity(1024);

    let stream = device.build_output_stream(
        config,
        move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
            let out_channels = device_channels;
            let in_channels = 2;
            let frames_to_write = output.len() / out_channels;
            let samples_to_read = frames_to_write * in_channels;

            if stereo_read_buffer.len() < samples_to_read {
                stereo_read_buffer.resize(samples_to_read, 0.0);
            }

            let read_count = consumer.pop_slice(&mut stereo_read_buffer[..samples_to_read]);
            let frames_processed = read_count / in_channels;

            let mut in_idx = 0;
            let mut out_idx = 0;

            for _ in 0..frames_processed {
                let l_f32 = stereo_read_buffer[in_idx + 0];
                let r_f32 = stereo_read_buffer[in_idx + 1];

                output[out_idx + 0] = T::from_sample(l_f32);
                output[out_idx + 1] = T::from_sample(r_f32);

                for ch in 2..out_channels {
                    output[out_idx + ch] = T::from_sample(0.0f32);
                }

                in_idx += in_channels;
                out_idx += out_channels;
            }

            if frames_processed < frames_to_write {
                let silence_start = frames_processed * out_channels;
                for sample in &mut output[silence_start..] {
                    *sample = T::from_sample(0.0f32);
                }
                if frames_processed == 0 {
                    let _ = tui_tx.send(TuiMessage::AudioUnderrun);
                }
            }
        },
        err_fn,
        None,
    )?;

    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_device_after_display_name_change() {
        assert!(is_same_device(
            r#"[Wasapi] "Speakers"/Ok(DeviceId(Wasapi, "{0.0.0}.{abc}"))"#,
            r#"[Wasapi] "Speakers (USB Audio)"/Ok(DeviceId(Wasapi, "{0.0.0}.{abc}"))"#,
        ));
    }

    #[test]
    fn matches_jack_output_saved_by_older_versions() {
        assert!(is_same_device(
            r#"[Jack] "cpal_client_out"/Ok(DeviceId(Jack, "cpal_client_out"))"#,
            r#"[Jack] "JACK Output"/Ok(DeviceId(Jack, "output"))"#,
        ));
    }

    #[test]
    fn does_not_mix_up_devices_or_hosts() {
        let device = r#"[Alsa] "Card"/Ok(DeviceId(Alsa, "hw:0,0"))"#;
        assert!(is_same_device(device, device));
        assert!(!is_same_device(
            device,
            r#"[Alsa] "Card"/Ok(DeviceId(Alsa, "hw:1,0"))"#
        ));
        assert!(!is_same_device(
            device,
            r#"[Jack] "Card"/Ok(DeviceId(Jack, "hw:0,0"))"#
        ));
        assert!(!is_same_device("Card", "Other card"));
    }

    #[test]
    fn prefers_requested_buffer_size_above_minimum() {
        let fixed = SupportedBufferSize::Range { min: 480, max: 480 };
        assert_eq!(buffer_size_candidates(1024, &fixed)[..2], [1024, 480]);
        assert_eq!(buffer_size_candidates(128, &fixed)[0], 480);
        // At 192 kHz the real minimum can be 195, although 4 was reported
        let wide = SupportedBufferSize::Range { min: 4, max: 8192 };
        assert_eq!(buffer_size_candidates(128, &wide)[..2], [128, 256]);
        assert!(buffer_size_candidates(0, &SupportedBufferSize::Unknown).is_empty());
    }
}
