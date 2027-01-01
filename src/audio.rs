use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, FromSample, HostId, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedBufferSize,
};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Producer, Split};
use std::cmp::Ordering as CmpOrdering;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::TuiMessage;
use crate::app::AppMessage;
use crate::midi_recorder::MidiRecorder;
use crate::organ::Organ;

use crate::audio_engine::AudioEngine;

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
                                    if format!("{:?}/{:?}", description.name(), d.id())
                                        .eq_ignore_ascii_case(dev_name.as_str())
                                    {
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
    system_gain: f32,
    polyphony: usize,
    max_new_voices_per_block: usize,
    tui_tx: mpsc::Sender<TuiMessage>,
    shared_midi_recorder: Arc<Mutex<Option<MidiRecorder>>>,
    stop_signal: Arc<AtomicBool>,
) where
    P: Producer<Item = f32> + Send + 'static,
{
    // Real-time Audio Processing Thread
    thread::spawn(move || {
        let mut engine = AudioEngine::new(
            organ,
            sample_rate,
            buffer_size_frames,
            system_gain,
            polyphony,
            max_new_voices_per_block,
            tui_tx.clone(),
            shared_midi_recorder,
        );
        let buffer_duration_secs = buffer_size_frames as f32 / sample_rate as f32;

        let mut last_ui_update = Instant::now();
        let ui_update_interval = Duration::from_millis(250);
        let mut last_reported_voice_count: usize = usize::MAX;
        let mut max_load_accumulator = 0.0f32;

        loop {
            // Check for stop signal
            if stop_signal.load(Ordering::Relaxed) {
                log::info!("[AudioThread] Stop signal received. Exiting.");
                break;
            }

            let start_time = Instant::now();

            // Drain incoming messages from UI
            while let Ok(msg) = rx.try_recv() {
                if stop_signal.load(Ordering::Relaxed) {
                    log::info!("[AudioThread] Stop signal received. Exiting.");
                    break;
                }
                engine.handle_message(msg);
            }

            let mix_buffer = engine.process_block();

            let duration = start_time.elapsed();
            let load = duration.as_secs_f32() / buffer_duration_secs;
            if load > max_load_accumulator {
                max_load_accumulator = load;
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
            let current_voice_count = engine.voice_count();

            if last_ui_update.elapsed() >= ui_update_interval {
                if current_voice_count != last_reported_voice_count {
                    let _ = tui_tx.send(TuiMessage::ActiveVoicesUpdate(current_voice_count));
                    last_reported_voice_count = current_voice_count;
                }
                let _ = tui_tx.send(TuiMessage::CpuLoadUpdate(max_load_accumulator));
                max_load_accumulator = 0.0;
                last_ui_update = Instant::now();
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

    valid_configs.sort_by(|a, b| {
        if a.sample_format() == SampleFormat::F32 {
            CmpOrdering::Less
        } else if b.sample_format() == SampleFormat::F32 {
            CmpOrdering::Greater
        } else {
            CmpOrdering::Equal
        }
    });

    let best_config_range = &valid_configs[0];
    let sample_format = best_config_range.sample_format();

    // Configure Buffer Size
    let buffer_size = match best_config_range.buffer_size() {
        SupportedBufferSize::Range { min, max } => {
            let clamped = (requested_buffer_size as u32).clamp(*min, *max);
            if clamped != requested_buffer_size as u32 {
                log::warn!(
                    "[Cpal] Requested buffer {}, clamped to hardware limits: {}",
                    requested_buffer_size,
                    clamped
                );
            }
            BufferSize::Fixed(clamped)
        }
        SupportedBufferSize::Unknown => BufferSize::Fixed(requested_buffer_size as u32),
    };

    // Update the config with our specific rate and buffer size
    stream_config.buffer_size = buffer_size;
    stream_config.sample_rate = sample_rate;

    log::info!(
        "[Cpal] Final Config: Rate={}Hz, Channels={}, Format={:?}, Buffer={:?}",
        stream_config.sample_rate,
        stream_config.channels,
        sample_format,
        stream_config.buffer_size
    );

    // Setup Ring Buffer
    let mix_channels = 2;
    let actual_buffer_frames = match stream_config.buffer_size {
        BufferSize::Fixed(v) => v as usize,
        _ => requested_buffer_size,
    };

    let ring_buf_capacity = actual_buffer_frames * mix_channels * 3;
    let ring_buf = HeapRb::<f32>::new(ring_buf_capacity);
    let (producer, consumer) = ring_buf.split();

    let stop_signal = Arc::new(AtomicBool::new(false));

    spawn_audio_processing_thread(
        rx,
        producer,
        organ,
        stream_config.sample_rate,
        actual_buffer_frames,
        gain,
        polyphony,
        max_new_voices_per_block,
        tui_tx.clone(),
        shared_midi_recorder,
        stop_signal.clone(),
    );

    let err_callback = |err| log::error!("[Stream Error] {}", err);
    let device_channels = stream_config.channels as usize;

    let stream = match sample_format {
        SampleFormat::F32 => build_stream::<f32>(
            &device,
            &stream_config,
            consumer,
            device_channels,
            tui_tx,
            err_callback,
        )?,
        SampleFormat::I32 => build_stream::<i32>(
            &device,
            &stream_config,
            consumer,
            device_channels,
            tui_tx,
            err_callback,
        )?,
        SampleFormat::I16 => build_stream::<i16>(
            &device,
            &stream_config,
            consumer,
            device_channels,
            tui_tx,
            err_callback,
        )?,
        SampleFormat::U16 => build_stream::<u16>(
            &device,
            &stream_config,
            consumer,
            device_channels,
            tui_tx,
            err_callback,
        )?,
        _ => {
            let errormessage = format!("Unsupported sample format: {:?}", sample_format);
            log::error!("{:?}", errormessage.to_string());
            return Err(anyhow!(errormessage));
        }
    };

    stream.play()?;
    Ok(AudioHandle {
        stream,
        stop_signal,
    })
}

// Helper to handle different sample formats (F32, I16, U16) in a generic way
fn build_stream<T>(
    device: &Device,
    config: &StreamConfig,
    mut consumer: impl Consumer<Item = f32> + Send + 'static,
    device_channels: usize,
    tui_tx: mpsc::Sender<TuiMessage>,
    err_fn: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let mut stereo_read_buffer: Vec<f32> = Vec::with_capacity(1024);

    let stream = device.build_output_stream(
        config.clone(),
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
