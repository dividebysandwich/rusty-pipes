use anyhow::Result;
use decibel::{AmplitudeRatio, DecibelRatio};
use ringbuf::HeapCons;
use ringbuf::traits::{Consumer, Observer};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::audio_loader::{LoaderPool, StreamJob};
use crate::audio_swell::SwellTone;
use crate::organ::PreloadedSample;

// Common Audio Constants
pub const CHANNEL_COUNT: usize = 2;
pub const VOICE_BUFFER_FRAMES: usize = 14400;
pub const CROSSFADE_TIME: f32 = 0.10;
pub const VOICE_STEALING_FADE_TIME: f32 = 1.00;
pub const MAX_NEW_VOICES_PER_BLOCK: usize = 28;
pub const TREMULANT_AM_BOOST: f32 = 1.0;

pub struct TremulantLfo {
    pub phase: f32,
    pub current_level: f32,
    /// How its speed and its depth waver at the moment
    pub rate: crate::wind::FlutterState,
    pub depth: crate::wind::FlutterState,
}

/// Connects a voice to the loader thread that provides the rest of its sample.
#[derive(Default)]
pub struct VoiceStream {
    /// Set by the loader once it has allocated the ring buffer, so that the
    /// audio thread doesn't have to. Taken by the voice.
    pub consumer: Mutex<Option<HeapCons<f32>>>,
    pub is_finished: AtomicBool,
    pub is_cancelled: AtomicBool,
}

/// Represents one playing sample, either attack or release.
pub struct Voice {
    pub gain: f32,

    /// Part of the sample that is in memory, played first
    preloaded: Option<Arc<PreloadedSample>>,
    preloaded_position: usize,
    /// Provides what follows the preloaded part, if anything does
    stream: Option<Arc<VoiceStream>>,
    stream_consumer: Option<HeapCons<f32>>,

    pub fade_level: f32,
    pub is_fading_out: bool,
    pub is_fading_in: bool,
    pub is_awaiting_release_sample: bool,
    pub release_voice_id: Option<u64>,

    pub note_on_time: Instant,
    pub is_attack_sample: bool,
    pub fade_increment: f32,

    pub windchest_group_id: Option<String>,
    /// Index into `Organ::perspectives`, for the outputs that play it.
    pub perspective: Option<usize>,
    /// Indices into the engine's enclosure gains, empty if the rank isn't enclosed.
    pub enclosures: Arc<[usize]>,
    /// Set if closing these enclosures also dulls the tone.
    pub swell_tone: Option<SwellTone>,

    /// Index into the engine's pitches of pipes, and the part of its
    /// frequency that the sample gets higher by with each step of that pitch.
    pub pitch: Option<(usize, f32)>,
    /// The part of its frequency that the pipe is out of tune by
    pub detune: f32,
    /// What the wind of the organ does to the pipe, and what the pipe does
    /// with it at the moment
    pub wind: Option<crate::wind::PipeWind>,
    pub breath: crate::wind::Breath,
    /// Frames of silence that are still to come before the sample
    lead_in: usize,
    /// How long the release of this pipe waits after its key
    pub release_delay_frames: usize,

    pub input_buffer: Vec<f32>,
    pub buffer_start_idx: usize,
    pub cursor_pos: f32,
}

impl Voice {
    /// Called on the audio thread, so this must not read files or copy samples.
    #[cfg_attr(feature = "hotpath", hotpath::measure)]
    pub fn new(
        path: &Path,
        sample_rate: u32,
        gain_db: f32,
        start_fading_in: bool,
        is_attack_sample: bool,
        note_on_time: Instant,
        preloaded: Option<Arc<PreloadedSample>>,
        loader_pool: &LoaderPool,
        windchest_group_id: Option<String>,
    ) -> Result<Self> {
        let fade_frames = (sample_rate as f32 * CROSSFADE_TIME) as usize;
        let fade_increment = if fade_frames > 0 {
            1.0 / fade_frames as f32
        } else {
            1.0
        };

        let amplitude_ratio: AmplitudeRatio<f64> = DecibelRatio(gain_db as f64).into();
        let gain = amplitude_ratio.amplitude_value() as f32;

        // Only attack samples loop, as they have to last as long as the key is held
        let is_in_memory = preloaded
            .as_ref()
            .is_some_and(|p| p.is_complete(is_attack_sample));
        let stream = if is_in_memory {
            None
        } else {
            let stream = Arc::new(VoiceStream::default());
            loader_pool.send(StreamJob {
                path: path.to_path_buf(),
                sample_rate,
                is_looping: is_attack_sample,
                preloaded: preloaded.clone(),
                stream: Arc::clone(&stream),
            });
            Some(stream)
        };

        Ok(Self {
            gain,
            preloaded,
            preloaded_position: 0,
            stream,
            stream_consumer: None,
            fade_level: if start_fading_in { 0.0 } else { 1.0 },
            is_fading_out: false,
            is_fading_in: start_fading_in,
            is_awaiting_release_sample: false,
            release_voice_id: None,
            note_on_time,
            is_attack_sample,
            fade_increment,
            windchest_group_id,
            perspective: None,
            enclosures: Arc::default(),
            swell_tone: None,
            pitch: None,
            detune: 0.0,
            wind: None,
            breath: crate::wind::Breath::new(0),
            lead_in: 0,
            release_delay_frames: 0,
            input_buffer: Vec::new(),
            buffer_start_idx: 0,
            cursor_pos: 0.0,
        })
    }

    /// Lets the sample start later, like a pipe that takes its time to speak.
    pub fn delay(&mut self, frames: usize) {
        self.lead_in = frames;
    }

    /// True as long as nothing of the sample has been asked for yet.
    pub fn is_waiting(&self) -> bool {
        self.lead_in > 0
    }

    /// Stops loading the rest of the sample. What is already in memory can still be played.
    pub fn cancel_stream(&self) {
        if let Some(stream) = &self.stream {
            stream.is_cancelled.store(true, Ordering::SeqCst);
        }
    }

    /// True if no more data will arrive from the loader thread.
    pub fn is_stream_finished(&self) -> bool {
        self.stream
            .as_ref()
            .is_none_or(|s| s.is_finished.load(Ordering::Acquire))
    }

    /// Picks up the ring buffer as soon as the loader has provided it. Never waits.
    fn connect_stream(&mut self) {
        if self.stream_consumer.is_none() {
            if let Some(stream) = &self.stream {
                if let Ok(mut consumer) = stream.consumer.try_lock() {
                    self.stream_consumer = consumer.take();
                }
            }
        }
    }

    /// True when nothing more will arrive from disk, or the loader has filled
    /// the ring buffer as far as it will before the voice consumes more.
    #[cfg(test)]
    pub fn is_ready_for_offline_render(&mut self) -> bool {
        self.connect_stream();
        match &self.stream {
            None => true,
            Some(stream) => {
                stream.is_finished.load(Ordering::Acquire)
                    || self.stream_consumer.as_ref().is_some_and(|c| {
                        c.vacant_len() < crate::audio_loader::FRAMES_PER_READ * CHANNEL_COUNT
                    })
            }
        }
    }

    /// Checks if at least `frames` more frames can be read right now.
    pub fn has_frames(&mut self, frames: usize) -> bool {
        self.connect_stream();
        let in_memory = self.preloaded.as_ref().map_or(0, |p| {
            p.frames_after(self.preloaded_position, self.is_attack_sample)
        });
        let in_stream = self
            .stream_consumer
            .as_ref()
            .map_or(0, |c| c.occupied_len() / CHANNEL_COUNT);
        in_memory.saturating_add(in_stream) >= frames
    }

    /// Tops up the input buffer to `frames` unread frames, or less if there aren't enough.
    pub fn fill_input_buffer(&mut self, frames: usize) {
        self.connect_stream();

        let wanted = frames * CHANNEL_COUNT;
        if self.buffer_start_idx + wanted > self.input_buffer.capacity() {
            // Move unread data to the front. This only allocates for a new voice.
            self.input_buffer.copy_within(self.buffer_start_idx.., 0);
            self.input_buffer
                .truncate(self.input_buffer.len() - self.buffer_start_idx);
            self.buffer_start_idx = 0;
            if self.input_buffer.capacity() < wanted * 2 {
                self.input_buffer
                    .reserve_exact(wanted * 2 - self.input_buffer.len());
            }
        }

        let end = self.buffer_start_idx + wanted;
        if self.lead_in > 0 {
            let missing = end.saturating_sub(self.input_buffer.len()) / CHANNEL_COUNT;
            let silent = missing.min(self.lead_in);
            let filled = self.input_buffer.len();
            self.input_buffer.resize(filled + silent * CHANNEL_COUNT, 0.0);
            self.lead_in -= silent;
        }
        if let Some(preloaded) = &self.preloaded {
            preloaded.read(
                &mut self.preloaded_position,
                self.is_attack_sample,
                end.saturating_sub(self.input_buffer.len()) / CHANNEL_COUNT,
                &mut self.input_buffer,
            );
        }
        if let Some(consumer) = &mut self.stream_consumer {
            let filled = self.input_buffer.len();
            let missing = end.saturating_sub(filled).min(consumer.occupied_len());
            // Whole frames only
            let missing = missing - missing % CHANNEL_COUNT;
            if missing > 0 {
                self.input_buffer.resize(filled + missing, 0.0);
                consumer.pop_slice(&mut self.input_buffer[filled..]);
            }
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.cancel_stream();
    }
}
