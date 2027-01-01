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

use crate::organ::{PreloadedSample, valid_loop_range};
use crate::organ_flac::FlacFrameReader;
use crate::voice::{CHANNEL_COUNT, VOICE_BUFFER_FRAMES, VoiceStream};
use crate::wav::{WavSampleReader, find_loop_info, parse_wav_metadata};

/// Each thread serves many voices, so this doesn't limit the polyphony.
const LOADER_THREADS: usize = 4;
/// Frames to read for a voice before moving on to the next one
pub(crate) const FRAMES_PER_READ: usize = 2048;
/// About a quarter of a second of 24-bit stereo at 48 kHz
const READ_BUFFER_BYTES: usize = 64 * 1024;

/// Asks a loader thread for what follows the preloaded part of a sample. It is decoded
/// from memory if the sample is there in compressed form, and read from disk otherwise.
pub struct StreamJob {
    pub path: PathBuf,
    pub sample_rate: u32,
    pub is_looping: bool,
    pub preloaded: Option<Arc<PreloadedSample>>,
    pub stream: Arc<VoiceStream>,
}

/// Threads that keep the ring buffers of all voices filled that need more than the preloaded part.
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

/// Provides stereo frames from a file or from memory.
enum FrameReader {
    Wav {
        reader: WavSampleReader<BufReader<File>>,
    },
    Flac(FlacFrameReader),
}

impl FrameReader {
    /// Reads up to `out.len() / 2` stereo frames and returns how many.
    fn read_stereo_frames(&mut self, out: &mut [f32]) -> usize {
        match self {
            Self::Wav { reader, .. } => reader.read_stereo_frames(out),
            Self::Flac(reader) => {
                let mut frames = 0;
                for stereo in out.chunks_exact_mut(CHANNEL_COUNT) {
                    let Some(frame) = reader.next_frame() else {
                        break;
                    };
                    stereo.copy_from_slice(&frame);
                    frames += 1;
                }
                frames
            }
        }
    }

    fn seek_to_frame(&mut self, frame: usize) -> Result<()> {
        match self {
            Self::Wav { reader, .. } => reader.seek_to_frame(frame),
            Self::Flac(reader) => reader.seek_to_frame(frame),
        }
    }
}

/// A sample that is being loaded for one voice.
struct SampleStream {
    reader: FrameReader,
    position: usize,
    loop_range: Option<(usize, usize)>,
    producer: HeapProd<f32>,
    stream: Arc<VoiceStream>,
}

impl SampleStream {
    fn open(job: &StreamJob) -> Result<Self> {
        let compressed = job
            .preloaded
            .as_ref()
            .and_then(|preloaded| Some((preloaded.compressed()?, preloaded.loop_range())));
        let start_frame = job.preloaded.as_ref().map_or(0, |p| p.frames_in_memory());
        let (reader, loop_range) = if let Some((flac, loop_range)) = compressed {
            let reader = FlacFrameReader::new(Arc::clone(flac), start_frame)?;
            (FrameReader::Flac(reader), loop_range)
        } else {
            let (mut reader, loop_range) = Self::open_wav(job)?;
            reader.seek_to_frame(start_frame)?;
            (reader, loop_range)
        };

        let (producer, consumer) = HeapRb::<f32>::new(VOICE_BUFFER_FRAMES * CHANNEL_COUNT).split();
        *job.stream.consumer.lock().unwrap() = Some(consumer);

        Ok(Self {
            reader,
            position: start_frame,
            loop_range: loop_range.filter(|_| job.is_looping),
            producer,
            stream: Arc::clone(&job.stream),
        })
    }

    fn open_wav(job: &StreamJob) -> Result<(FrameReader, Option<(usize, usize)>)> {
        let mut reader = BufReader::with_capacity(READ_BUFFER_BYTES, File::open(&job.path)?);
        let (fmt, chunks, data_start, data_size) = parse_wav_metadata(&mut reader, &job.path)?;
        if fmt.sample_rate != job.sample_rate {
            return Err(anyhow!("Rate mismatch"));
        }

        let loop_range = valid_loop_range(find_loop_info(&chunks), fmt.frame_count(data_size));
        let reader = FrameReader::Wav {
            reader: WavSampleReader::new(reader, fmt, data_start, data_size)?,
        };
        Ok((reader, loop_range))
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
        while frames_read < FRAMES_PER_READ {
            let mut wanted = FRAMES_PER_READ - frames_read;
            if let Some((loop_start, loop_end)) = self.loop_range {
                if self.position >= loop_end {
                    if let Err(e) = self.reader.seek_to_frame(loop_start) {
                        log::error!("Failed to loop sample: {}", e);
                        break;
                    }
                    self.position = loop_start;
                }
                wanted = wanted.min(loop_end - self.position);
            }

            // Whole blocks at a time: converting sample by sample through
            // the buffered reader costs several times more CPU.
            let start = frames_read * CHANNEL_COUNT;
            let got = self
                .reader
                .read_stereo_frames(&mut frames[start..start + wanted * CHANNEL_COUNT]);
            if got == 0 {
                break;
            }
            self.position += got;
            frames_read += got;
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
        play_preloaded(path, Arc::new(preloaded), is_attack, frames)
    }

    /// Compresses a sample or reads it from the cache file.
    fn compress(path: &Path, cache_path: &Path) -> Arc<PreloadedSample> {
        let paths = [path.to_path_buf()];
        crate::organ_flac::load_samples(&paths, 48_000, Some(cache_path), &None)[path].clone()
    }

    fn play_preloaded(
        path: &Path,
        preloaded: Arc<PreloadedSample>,
        is_attack: bool,
        frames: usize,
    ) -> Vec<f32> {
        let pool = LoaderPool::new();
        let mut voice = Voice::new(
            path,
            48_000,
            0.0,
            false,
            is_attack,
            Instant::now(),
            Some(preloaded),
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

    #[test]
    fn plays_the_same_when_compressed() {
        // No loop, loops within a FLAC block and across blocks, and long ones
        for (i, loop_info) in [
            None,
            Some((9_000, 9_100)),
            Some((12_200, 12_400)),
            Some((500, 39_000)),
            Some((5_000, 39_000)),
        ]
        .into_iter()
        .enumerate()
        {
            let path = write_wav(&format!("compressed{i}.wav"), loop_info);
            let cache_path = path.with_extension("flac.bin");
            let expected_attack = play(&path, TOTAL_FRAMES, true, 100_000);
            let expected_release = play(&path, TOTAL_FRAMES, false, TOTAL_FRAMES);

            // The second time, the sample comes from the cache file
            for _ in 0..2 {
                let sample = compress(&path, &cache_path);
                assert!(sample.compressed().is_some());
                assert!(cache_path.exists());
                assert!(play_preloaded(&path, sample.clone(), true, 100_000) == expected_attack);
                assert!(play_preloaded(&path, sample, false, usize::MAX / 2) == expected_release);
            }
            std::fs::remove_file(path).unwrap();
            std::fs::remove_file(cache_path).unwrap();
        }
    }

    #[test]
    fn replaces_outdated_or_damaged_compressed_samples() {
        let path = write_wav("replaced.wav", None);
        let cache_path = path.with_extension("flac.bin");
        compress(&path, &cache_path);

        // Change the first sample and the length of the file
        let mut file = std::fs::read(&path).unwrap();
        file[44..46].copy_from_slice(&123i16.to_le_bytes());
        file.push(0);
        std::fs::write(&path, file).unwrap();
        let expected = play(&path, TOTAL_FRAMES, false, TOTAL_FRAMES);
        let sample = compress(&path, &cache_path);
        assert!(play_preloaded(&path, sample, false, TOTAL_FRAMES) == expected);

        let cache = std::fs::read(&cache_path).unwrap();
        let mut changed = cache.clone();
        let middle = cache.len() / 2;
        changed[middle] ^= 1;
        for damaged in [&changed, &cache[..middle], &cache[..3], b"some other file"] {
            std::fs::write(&cache_path, damaged).unwrap();
            let sample = compress(&path, &cache_path);
            assert!(play_preloaded(&path, sample, false, TOTAL_FRAMES) == expected);
            assert!(std::fs::read(&cache_path).unwrap() == cache);
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(cache_path).unwrap();
    }
}
