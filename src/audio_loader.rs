use anyhow::{Result, anyhow};
use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::{HeapProd, HeapRb};
use std::fs::File;
use std::io::BufReader;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use crate::organ::valid_loop_range;
use crate::voice::{CHANNEL_COUNT, VOICE_BUFFER_FRAMES, VoiceStream};
use crate::wav::{WavSampleReader, find_loop_info, parse_wav_metadata};

/// Each thread serves many voices, so this doesn't limit the polyphony.
const LOADER_THREADS: usize = 4;
/// Frames to read for a voice before moving on to the next one
pub(crate) const FRAMES_PER_READ: usize = 2048;
/// About a quarter of a second of 24-bit stereo at 48 kHz
const READ_BUFFER_BYTES: usize = 64 * 1024;

/// Asks a loader thread to read a sample from disk, starting after the preloaded part.
pub struct StreamJob {
    pub path: PathBuf,
    pub sample_rate: u32,
    pub is_looping: bool,
    pub start_frame: usize,
    pub stream: Arc<VoiceStream>,
}

/// Threads that keep the ring buffers of all streaming voices filled.
/// They stop when the pool is dropped and the last voice has ended.
pub struct LoaderPool {
    senders: Vec<mpsc::Sender<StreamJob>>,
    next: AtomicUsize,
}

impl LoaderPool {
    pub fn new() -> Self {
        let senders = (0..LOADER_THREADS)
            .map(|_| {
                let (tx, rx) = mpsc::channel();
                thread::spawn(move || run_loader_thread(rx));
                tx
            })
            .collect();
        Self {
            senders,
            next: AtomicUsize::new(0),
        }
    }

    pub fn send(&self, job: StreamJob) {
        let index = self.next.fetch_add(1, Ordering::Relaxed) % self.senders.len();
        if let Err(e) = self.senders[index].send(job) {
            log::error!("Failed to queue sample for loading: {}", e);
            e.0.stream.is_finished.store(true, Ordering::Release);
        }
    }
}

fn run_loader_thread(jobs: mpsc::Receiver<StreamJob>) {
    let mut streams: Vec<SampleStream> = Vec::new();
    loop {
        if streams.is_empty() {
            match jobs.recv() {
                Ok(job) => streams.extend(open_stream(job)),
                Err(_) => return,
            }
        }
        // Open one file at a time, so that a slow disk doesn't starve the other voices
        let mut is_idle = true;
        if let Ok(job) = jobs.try_recv() {
            streams.extend(open_stream(job));
            is_idle = false;
        }

        streams.retain_mut(|stream| {
            let voice_stream = Arc::clone(&stream.stream);
            match catch_panic(&voice_stream, || stream.fill()) {
                Some(FillResult::Added) => {
                    is_idle = false;
                    true
                }
                Some(FillResult::Full) => true,
                Some(FillResult::Finished) | None => false,
            }
        });

        if is_idle && !streams.is_empty() {
            thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Keeps a damaged sample from ending the thread, which serves many other voices.
/// After a panic the voice ends with what it has.
fn catch_panic<T>(stream: &VoiceStream, load: impl FnOnce() -> T) -> Option<T> {
    let result = catch_unwind(AssertUnwindSafe(load)).ok();
    if result.is_none() {
        log::error!("A sample loader panicked, the sample is skipped.");
        stream.is_finished.store(true, Ordering::Release);
    }
    result
}

fn open_stream(job: StreamJob) -> Option<SampleStream> {
    if !job.stream.is_cancelled.load(Ordering::Relaxed) {
        match catch_panic(&job.stream, || SampleStream::open(&job)) {
            Some(Ok(stream)) => return Some(stream),
            Some(Err(e)) => log::error!("Failed to load {:?}: {}", job.path, e),
            None => log::error!("Failed to load {:?}", job.path),
        }
    }
    job.stream.is_finished.store(true, Ordering::Release);
    None
}

enum FillResult {
    Added,
    Full,
    Finished,
}

/// A sample that is being read from disk for one voice.
struct SampleStream {
    reader: WavSampleReader<BufReader<File>>,
    channels: usize,
    position: usize,
    loop_range: Option<(usize, usize)>,
    producer: HeapProd<f32>,
    stream: Arc<VoiceStream>,
}

impl SampleStream {
    fn open(job: &StreamJob) -> Result<Self> {
        let mut reader = BufReader::with_capacity(READ_BUFFER_BYTES, File::open(&job.path)?);
        let (fmt, chunks, data_start, data_size) = parse_wav_metadata(&mut reader, &job.path)?;
        if fmt.sample_rate != job.sample_rate {
            return Err(anyhow!("Rate mismatch"));
        }

        let loop_range = if job.is_looping {
            valid_loop_range(find_loop_info(&chunks), fmt.frame_count(data_size))
        } else {
            None
        };

        let mut reader = WavSampleReader::new(reader, fmt, data_start, data_size)?;
        reader.seek_to_frame(job.start_frame)?;

        let (producer, consumer) = HeapRb::<f32>::new(VOICE_BUFFER_FRAMES * CHANNEL_COUNT).split();
        *job.stream.consumer.lock().unwrap() = Some(consumer);

        Ok(Self {
            reader,
            channels: fmt.num_channels as usize,
            position: job.start_frame,
            loop_range,
            producer,
            stream: Arc::clone(&job.stream),
        })
    }

    /// Reads the next part of the sample if there is room for it.
    fn fill(&mut self) -> FillResult {
        if self.stream.is_cancelled.load(Ordering::Relaxed) {
            return self.finish();
        }
        if self.producer.vacant_len() < FRAMES_PER_READ * CHANNEL_COUNT {
            return FillResult::Full;
        }

        let mut frames = [0.0f32; FRAMES_PER_READ * CHANNEL_COUNT];
        let mut frames_read = 0;
        for frame in frames.chunks_exact_mut(CHANNEL_COUNT) {
            if let Some((loop_start, loop_end)) = self.loop_range {
                if self.position >= loop_end {
                    if let Err(e) = self.reader.seek_to_frame(loop_start) {
                        log::error!("Failed to loop sample: {}", e);
                        break;
                    }
                    self.position = loop_start;
                }
            }

            let Some(left) = self.reader.next() else {
                break;
            };
            frame[0] = left;
            frame[1] = if self.channels == 1 {
                left
            } else {
                self.reader.next().unwrap_or(0.0)
            };
            // Only the first two channels are used
            for _ in CHANNEL_COUNT..self.channels {
                self.reader.next();
            }
            self.position += 1;
            frames_read += 1;
        }

        self.producer
            .push_slice(&frames[..frames_read * CHANNEL_COUNT]);
        if frames_read < FRAMES_PER_READ {
            self.finish()
        } else {
            FillResult::Added
        }
    }

    fn finish(&self) -> FillResult {
        self.stream.is_finished.store(true, Ordering::Release);
        FillResult::Finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::PreloadedSample;
    use crate::voice::Voice;
    use std::path::Path;
    use std::time::Instant;

    const TOTAL_FRAMES: usize = 40_000;

    #[test]
    fn a_panic_only_ends_its_own_voice() {
        let stream = VoiceStream::default();
        assert_eq!(catch_panic(&stream, || 1), Some(1));
        assert!(!stream.is_finished.load(Ordering::Acquire));
        assert_eq!(catch_panic(&stream, || -> i32 { panic!("damaged") }), None);
        assert!(stream.is_finished.load(Ordering::Acquire));
    }

    /// Writes a stereo 16-bit WAV file with a different value in every sample.
    fn write_wav(name: &str, loop_info: Option<(u32, u32)>) -> PathBuf {
        let data: Vec<u8> = (0..TOTAL_FRAMES * CHANNEL_COUNT)
            .flat_map(|i| (((i % 60_000) as i32 - 30_000) as i16).to_le_bytes())
            .collect();
        let mut chunks = Vec::new();
        chunks.extend(b"fmt ");
        chunks.extend(16u32.to_le_bytes());
        for value in [1u16, 2] {
            chunks.extend(value.to_le_bytes());
        }
        for value in [48_000u32, 48_000 * 4] {
            chunks.extend(value.to_le_bytes());
        }
        for value in [4u16, 16] {
            chunks.extend(value.to_le_bytes());
        }
        if let Some((start, end)) = loop_info {
            chunks.extend(b"smpl");
            chunks.extend(60u32.to_le_bytes());
            for value in [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, start, end, 0, 0] {
                chunks.extend(value.to_le_bytes());
            }
        }
        chunks.extend(b"data");
        chunks.extend((data.len() as u32).to_le_bytes());
        chunks.extend(data);

        let mut file = b"RIFF".to_vec();
        file.extend((chunks.len() as u32 + 4).to_le_bytes());
        file.extend(b"WAVE");
        file.extend(chunks);
        let path = std::env::temp_dir().join(format!("rusty-pipes-{}-{name}", std::process::id()));
        std::fs::write(&path, file).unwrap();
        path
    }

    /// Plays `frames` frames, with only the start of the sample in memory.
    fn play(path: &Path, preloaded_frames: usize, is_attack: bool, frames: usize) -> Vec<f32> {
        let (total_frames, loop_info) = crate::wav::read_sample_info(path).unwrap();
        let head = crate::wav_converter::load_sample_head(path, 48_000, preloaded_frames).unwrap();
        let preloaded = PreloadedSample::new(Arc::new(head), 2, total_frames, loop_info);
        let pool = LoaderPool::new();
        let mut voice = Voice::new(
            path,
            48_000,
            0.0,
            false,
            is_attack,
            Instant::now(),
            Some(Arc::new(preloaded)),
            &pool,
            None,
        )
        .unwrap();

        let mut played = Vec::new();
        while played.len() < frames * CHANNEL_COUNT {
            let is_finished = voice.is_stream_finished();
            voice.fill_input_buffer(256);
            let available = &voice.input_buffer[voice.buffer_start_idx..];
            if available.is_empty() && is_finished {
                break;
            }
            played.extend_from_slice(available);
            voice.buffer_start_idx = voice.input_buffer.len();
        }
        played.truncate(frames * CHANNEL_COUNT);
        played
    }

    #[test]
    fn plays_the_same_from_disk_and_from_memory() {
        let path = write_wav("oneshot.wav", None);
        let from_memory = play(&path, TOTAL_FRAMES, false, usize::MAX / 2);
        assert_eq!(from_memory.len(), TOTAL_FRAMES * CHANNEL_COUNT);
        for preloaded_frames in [0, 1, 1000, 39_999] {
            assert!(play(&path, preloaded_frames, false, usize::MAX / 2) == from_memory);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn preloads_extensible_wav_files() {
        let path = write_wav("extensible.wav", None);
        let expected = play(&path, TOTAL_FRAMES, false, TOTAL_FRAMES);
        // Change the format tag to WAVE_FORMAT_EXTENSIBLE
        let mut file = std::fs::read(&path).unwrap();
        file[20..22].copy_from_slice(&0xFFFEu16.to_le_bytes());
        std::fs::write(&path, file).unwrap();
        assert!(play(&path, TOTAL_FRAMES, false, TOTAL_FRAMES) == expected);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn loops_the_same_from_disk_and_from_memory() {
        // A short loop, and one that is longer than the read buffer
        for (name, start, end) in [("short.wav", 20_000, 20_100), ("long.wav", 500, 39_000)] {
            let path = write_wav(name, Some((start, end)));
            let from_memory = play(&path, TOTAL_FRAMES, true, 100_000);
            assert_eq!(from_memory.len(), 100_000 * CHANNEL_COUNT);

            // The first frame after the end of the loop is its start
            let frame = |index: usize| &from_memory[index * CHANNEL_COUNT..][..CHANNEL_COUNT];
            assert_eq!(frame(end as usize), frame(start as usize));

            for preloaded_frames in [0, 1000, end as usize - 1, end as usize + 10] {
                assert!(play(&path, preloaded_frames, true, 100_000) == from_memory);
            }
            std::fs::remove_file(path).unwrap();
        }
    }
}
