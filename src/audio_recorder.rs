use anyhow::{Result, anyhow};
use flac_codec::encode::{FlacSampleWriter, Options};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

use crate::recordings::{RecordingFormat, UnfinishedRecording, create_recording_file};

const CHANNELS: u8 = 2;
const FLAC_BITS: u32 = 24;
/// Space for the table that lets players jump. It is only known at the end of the
/// recording and is left out if it doesn't fit. Enough for 10 hours.
const FLAC_PADDING: u32 = 64 * 1024;
/// From -0.2 to 1.0. About 190 kbit/s, where hardly anyone hears a difference.
const OGG_QUALITY: f32 = 0.6;

/// How many recordings are still being written
static WRITERS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct Writer;

impl Writer {
    fn new() -> Self {
        *WRITERS.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Self
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        *WRITERS.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        WRITERS.1.notify_all();
    }
}

/// To be called before the program ends, when nothing records any more, or the last
/// recording could be left incomplete.
pub fn finish_writing() {
    let count = WRITERS.0.lock().unwrap_or_else(|e| e.into_inner());
    let waited = WRITERS.1.wait_timeout_while(count, Duration::from_secs(10), |count| *count > 0);
    if waited.is_ok_and(|(_, timeout)| timeout.timed_out()) {
        log::warn!("The last recording may be incomplete");
    }
}

/// Records until it is dropped.
pub struct AudioRecorder {
    sender: mpsc::Sender<Vec<f32>>,
}

impl AudioRecorder {
    /// `report` gets the finished file, nothing if there was no sound, or why the file
    /// isn't complete. That can be while the recording still runs.
    pub fn start(
        organ_name: String,
        sample_rate: u32,
        format: RecordingFormat,
        report: impl FnOnce(Result<Option<PathBuf>>) + Send + 'static,
    ) -> Self {
        let suffix = format!(".{}", format.extension());
        let create_file = move || create_recording_file(&organ_name, &suffix);
        Self::start_file(create_file, sample_rate, format, report)
    }

    fn start_file(
        create_file: impl FnOnce() -> Result<(File, UnfinishedRecording)> + Send + 'static,
        sample_rate: u32,
        format: RecordingFormat,
        report: impl FnOnce(Result<Option<PathBuf>>) + Send + 'static,
    ) -> Self {
        let (sender, buffers) = mpsc::channel();
        let writer = Writer::new();
        // This is called on the audio thread, which must never wait for the disk
        thread::spawn(move || {
            let _writer = writer;
            let write = || write_recording(create_file()?, sample_rate, format, buffers);
            let result = catch_unwind(AssertUnwindSafe(write));
            let result = result.unwrap_or_else(|_| Err(anyhow!("The writer has crashed")));
            // While the organ is switched, nobody receives the report
            if let Err(e) = &result {
                log::error!("Audio recording failed: {:#}", e);
            }
            report(result);
        });
        Self { sender }
    }

    /// Returns whether the recording still runs.
    pub fn push(&self, buffer: &[f32]) -> bool {
        self.sender.send(buffer.to_vec()).is_ok()
    }
}

fn write_recording(
    (file, recording): (File, UnfinishedRecording),
    sample_rate: u32,
    format: RecordingFormat,
    buffers: mpsc::Receiver<Vec<f32>>,
) -> Result<Option<PathBuf>> {
    let file = BufWriter::new(file);
    log::info!("Recording audio to {:?}", recording.path());
    let mut buffers = buffers.into_iter().peekable();
    if buffers.peek().is_none() {
        drop(file);
        fs::remove_file(recording.path())?;
        return Ok(None);
    }
    match format {
        RecordingFormat::Wav => write_wav(file, sample_rate, buffers)?,
        RecordingFormat::Flac => write_flac(file, sample_rate, buffers)?,
        RecordingFormat::Ogg => write_ogg(file, sample_rate, buffers)?,
    }
    log::info!("{} recording saved.", format.name());
    Ok(Some(recording.path().to_path_buf()))
}

fn write_wav(
    file: BufWriter<File>,
    sample_rate: u32,
    buffers: impl Iterator<Item = Vec<f32>>,
) -> Result<()> {
    let spec = hound::WavSpec {
        channels: CHANNELS as u16,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::new(file, spec)?;
    for buffer in buffers {
        for sample in buffer {
            writer.write_sample(sample)?;
        }
    }
    writer.finalize()?;
    Ok(())
}

fn write_flac(
    mut file: BufWriter<File>,
    sample_rate: u32,
    buffers: impl Iterator<Item = Vec<f32>>,
) -> Result<()> {
    let options = Options::default().padding(FLAC_PADDING)?;
    let mut writer =
        FlacSampleWriter::new(&mut file, options, sample_rate, FLAC_BITS, CHANNELS, None)?;
    for buffer in buffers {
        let samples: Vec<i32> = buffer.into_iter().map(to_flac_sample).collect();
        writer.write(&samples)?;
    }
    writer.finalize()?;
    // Dropping the file would hide that the disk is full
    file.flush()?;
    Ok(())
}

fn write_ogg(
    file: BufWriter<File>,
    sample_rate: u32,
    buffers: impl Iterator<Item = Vec<f32>>,
) -> Result<()> {
    let sample_rate = NonZeroU32::new(sample_rate).ok_or_else(|| anyhow!("No sample rate"))?;
    let channels = const { NonZeroU8::new(CHANNELS).unwrap() };
    let quality = VorbisBitrateManagementStrategy::QualityVbr {
        target_quality: OGG_QUALITY,
    };
    let mut encoder = VorbisEncoderBuilder::new(sample_rate, channels, file)?
        .bitrate_management_strategy(quality)
        .build()?;
    for buffer in buffers {
        let (left, right): (Vec<f32>, Vec<f32>) = buffer
            .chunks_exact(2)
            .map(|frame| (frame[0], frame[1]))
            .unzip();
        encoder.encode_audio_block([left, right])?;
    }
    encoder.finish()?.flush()?;
    Ok(())
}

/// FLAC only has whole numbers, so what is too loud for them is cut off.
fn to_flac_sample(sample: f32) -> i32 {
    const MAX: f32 = ((1 << (FLAC_BITS - 1)) - 1) as f32;
    (sample.clamp(-1.0, 1.0) * MAX).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use flac_codec::decode::FlacSampleReader;
    use flac_codec::metadata;
    use std::path::Path;

    fn get_test_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rp-rec-{}-{}", std::process::id(), name))
    }

    const FORMATS: [RecordingFormat; 3] = RecordingFormat::ALL;

    fn create(path: &Path) -> Result<(File, UnfinishedRecording)> {
        Ok((File::create(path)?, UnfinishedRecording::new(path)))
    }

    fn record<'a>(
        path: &Path,
        sample_rate: u32,
        format: RecordingFormat,
        buffers: impl IntoIterator<Item = &'a [f32]>,
    ) -> Result<Option<PathBuf>> {
        let (tx, rx) = mpsc::channel();
        for buffer in buffers {
            tx.send(buffer.to_vec()).unwrap();
        }
        drop(tx);
        write_recording(create(path)?, sample_rate, format, rx)
    }

    #[test]
    fn the_file_is_complete_when_it_is_reported() {
        let path = get_test_path("complete.wav");
        let (tx, rx) = mpsc::channel();
        let file = path.clone();
        let recorder = AudioRecorder::start_file(
            move || create(&file),
            48000,
            RecordingFormat::Wav,
            move |result| tx.send(result).unwrap(),
        );
        assert!(recorder.push(&[0.5; 960]));
        drop(recorder);
        assert_eq!(rx.recv().unwrap().unwrap(), Some(path.clone()));
        assert_eq!(hound::WavReader::open(&path).unwrap().duration(), 480);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn without_sound_there_is_no_file() {
        for format in FORMATS {
            let path = get_test_path(format.extension());
            assert_eq!(record(&path, 48000, format, []).unwrap(), None);
            assert!(!path.exists());
        }
    }

    #[test]
    fn a_failure_is_reported_while_the_recording_runs() {
        for format in FORMATS {
            let (tx, rx) = mpsc::channel();
            let recorder = AudioRecorder::start_file(
                || create(&get_test_path("missing").join("a")),
                48000,
                format,
                move |result| tx.send(result).unwrap(),
            );
            assert!(rx.recv().unwrap().is_err());
            assert!(!recorder.push(&[0.5; 960]));
        }
    }

    #[test]
    fn flac_keeps_the_sound_and_cuts_off_what_is_too_loud() {
        let path = get_test_path("sound.flac");
        // Not a whole number of FLAC blocks, in buffers that don't fit them either
        let sound: Vec<f32> = (0..20_000).map(|i| (i as f32 * 0.05).sin() * 1.5).collect();
        record(&path, 44100, RecordingFormat::Flac, sound.chunks(512)).unwrap();

        let info = metadata::info(&path).unwrap();
        assert_eq!((info.sample_rate, info.channels.get()), (44100, 2));
        assert_eq!(info.total_samples.unwrap().get(), 10_000);
        let mut samples = Vec::new();
        let mut reader = FlacSampleReader::open(&path).unwrap();
        reader.read_to_end(&mut samples).unwrap();
        assert_eq!(samples.len(), sound.len());
        for (sample, original) in samples.iter().zip(&sound) {
            let decoded = *sample as f32 / 8_388_607.0;
            assert!((decoded - original.clamp(-1.0, 1.0)).abs() < 1e-6);
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn ogg_sounds_the_same_and_has_the_same_length() {
        let path = get_test_path("sound.ogg");
        // Another tone on each side
        let tone = |i: usize, hz: f32| (i as f32 / 48000.0 * hz * std::f32::consts::TAU).sin();
        let sound: Vec<f32> = (0..150_000)
            .flat_map(|i| [tone(i, 440.0) * 0.5, tone(i, 660.0) * 0.25])
            .collect();
        record(&path, 48000, RecordingFormat::Ogg, sound.chunks(512)).unwrap();

        let mut decoder = vorbis_rs::VorbisDecoder::new(File::open(&path).unwrap()).unwrap();
        assert_eq!(decoder.sampling_frequency().get(), 48000);
        let mut decoded = Vec::new();
        while let Some(block) = decoder.decode_audio_block().unwrap() {
            let sides = block.samples();
            decoded.extend(sides[0].iter().zip(sides[1]).flat_map(|(l, r)| [*l, *r]));
        }
        assert_eq!(decoded.len(), sound.len());
        let differences = decoded.iter().zip(&sound).map(|(a, b)| (a - b).powi(2));
        let difference = (differences.sum::<f32>() / sound.len() as f32).sqrt();
        assert!(difference < 0.01, "{difference}");
        assert!(std::fs::metadata(&path).unwrap().len() < sound.len() as u64 / 2);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn players_can_jump_in_long_flac_recordings() {
        let path = get_test_path("long.flac");
        let minute = vec![0.0; 2 * 1000 * 60];
        let minutes = std::iter::repeat_n(minute.as_slice(), 60);
        record(&path, 1000, RecordingFormat::Flac, minutes).unwrap();
        let table: Option<metadata::SeekTable> =
            metadata::read_block(File::open(&path).unwrap()).unwrap();
        assert!(table.unwrap().points.len() >= 350);
        std::fs::remove_file(&path).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_reported() {
        let noise: Vec<f32> = (0..200_000).map(|n| ((n % 977 * n) as f32).sin()).collect();
        for format in FORMATS {
            assert!(record(Path::new("/dev/full"), 48000, format, noise.chunks(960)).is_err());
        }
    }
}
