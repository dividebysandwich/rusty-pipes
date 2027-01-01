use anyhow::{Context, Result, anyhow};
use fft_convolver::FFTConvolver;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;

use crate::wav::{WavSampleReader, parse_wav_metadata};
use crate::wav_converter::open_symphonia_reader;

/// How much of a FLAC or MP3 file is read as an impulse response.
const MAX_COMPRESSED_SECONDS: usize = 60;

/// Simple Linear Interpolation Resampler.
pub fn resample_interleaved(
    input: &[f32],
    channels: usize,
    from_rate: u32,
    to_rate: u32,
) -> Vec<f32> {
    if from_rate == to_rate || input.is_empty() {
        return input.to_vec();
    }

    let ratio = from_rate as f64 / to_rate as f64;
    let input_frames = input.len() / channels;
    let output_frames = (input_frames as f64 / ratio).ceil() as usize;
    let mut output = Vec::with_capacity(output_frames * channels);

    for i in 0..output_frames {
        let src_idx_float = i as f64 * ratio;
        let index0 = src_idx_float.floor() as usize;
        let index1 = (index0 + 1).min(input_frames - 1);
        let frac = (src_idx_float - index0 as f64) as f32;

        for c in 0..channels {
            let s0 = input[index0 * channels + c];
            let s1 = input[index1 * channels + c];
            let interpolated = s0 + (s1 - s0) * frac;
            output.push(interpolated);
        }
    }

    log::info!(
        "[Resampler] Resampled IR from {}Hz to {}Hz. ({} -> {} frames)",
        from_rate,
        to_rate,
        input_frames,
        output_frames
    );

    output
}

struct ImpulseResponse {
    /// Interleaved
    samples: Vec<f32>,
    channels: usize,
    sample_rate: u32,
}

fn read_impulse_response(path: &Path) -> Result<ImpulseResponse> {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    match extension.to_lowercase().as_str() {
        "flac" | "mp3" => read_compressed(path),
        _ => read_wav(path),
    }
}

fn read_wav(path: &Path) -> Result<ImpulseResponse> {
    let mut reader = BufReader::new(File::open(path)?);
    let (fmt, _chunks, data_start, data_size) = parse_wav_metadata(&mut reader, path)?;
    let decoder = WavSampleReader::new(reader, fmt, data_start, data_size)?;
    Ok(ImpulseResponse {
        samples: decoder.collect(),
        channels: fmt.num_channels as usize,
        sample_rate: fmt.sample_rate,
    })
}

/// Takes what can be decoded, like the WAV reader: a damaged end only makes the reverb shorter.
fn read_compressed(path: &Path) -> Result<ImpulseResponse> {
    let (mut format, track_id, params) = open_symphonia_reader(path)?;
    // Without this tag, the length of an MP3 is a guess from its first frames. Trimming to it
    // would cut off the reverb.
    let mut tracks = format.tracks().iter();
    let has_exact_length = tracks.any(|track| track.id == track_id && track.delay.is_some());
    let options = AudioDecoderOptions::default().gapless(has_exact_length);
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &options)?;

    let mut ir = ImpulseResponse {
        samples: Vec::new(),
        channels: 0,
        sample_rate: 0,
    };
    let mut packet_samples: Vec<f32> = Vec::new();
    let mut skipped_packets = 0;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) if !ir.samples.is_empty() => {
                log::warn!("[Convolver] {:?} ends early: {}", path, e);
                break;
            }
            Err(e) => return Err(e.into()),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(Error::DecodeError(_) | Error::IoError(_)) => {
                skipped_packets += 1;
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let (channels, sample_rate) = (decoded.spec().channels().count(), decoded.spec().rate());
        if ir.channels == 0 {
            (ir.channels, ir.sample_rate) = (channels, sample_rate);
        } else if (ir.channels, ir.sample_rate) != (channels, sample_rate) {
            // Other data after the sound can look like a packet
            skipped_packets += 1;
            continue;
        }
        decoded.copy_to_vec_interleaved(&mut packet_samples);
        ir.samples.extend_from_slice(&packet_samples);
        // No room rings this long. A piece of music that ended up among the
        // reverbs would take a lot of memory.
        let seconds = ir.samples.len() / (channels * sample_rate as usize).max(1);
        if seconds >= MAX_COMPRESSED_SECONDS {
            log::warn!(
                "[Convolver] Only the first {} seconds of {:?} are used",
                MAX_COMPRESSED_SECONDS,
                path
            );
            break;
        }
    }
    if skipped_packets > 0 {
        log::warn!(
            "[Convolver] Skipped {} damaged packets of {:?}",
            skipped_packets,
            path
        );
    }
    Ok(ir)
}

/// A stereo FFT convolver for reverb processing.
pub struct StereoConvolver {
    convolver_l: FFTConvolver<f32>,
    convolver_r: FFTConvolver<f32>,
    pub is_loaded: bool,
    block_size: usize,
}

/// A reverb that is ready to use, or the file that can't be used with the reason.
pub type LoadedReverb = Result<StereoConvolver, (PathBuf, String)>;

impl StereoConvolver {
    pub fn new(block_size: usize) -> Self {
        Self {
            convolver_l: FFTConvolver::<f32>::default(),
            convolver_r: FFTConvolver::<f32>::default(),
            is_loaded: false,
            block_size,
        }
    }

    pub fn from_file(path: &Path, sample_rate: u32, block_size: usize) -> Result<Self> {
        log::info!("[Convolver] Loading IR from {:?}", path);

        let ir = read_impulse_response(path)
            .with_context(|| format!("[Convolver] Failed to read IR {:?}", path))?;
        let mut ir_samples_interleaved = ir.samples;
        if ir_samples_interleaved.is_empty() {
            return Err(anyhow!(
                "[Convolver] IR file {:?} contains no samples.",
                path
            ));
        }

        if ir.sample_rate != sample_rate {
            log::warn!(
                "[Convolver] IR Rate Mismatch (File: {}, Engine: {}). Resampling...",
                ir.sample_rate,
                sample_rate
            );
            ir_samples_interleaved = resample_interleaved(
                &ir_samples_interleaved,
                ir.channels,
                ir.sample_rate,
                sample_rate,
            );
        }

        let mut ir_l: Vec<f32> = Vec::new();
        let mut ir_r: Vec<f32> = Vec::new();
        let ir_channels = ir.channels;

        if ir_channels == 1 {
            ir_l = ir_samples_interleaved;
            ir_r = ir_l.clone();
        } else {
            let num_frames = ir_samples_interleaved.len() / ir_channels;
            ir_l.reserve(num_frames);
            ir_r.reserve(num_frames);
            for i in 0..num_frames {
                ir_l.push(ir_samples_interleaved[i * ir_channels]);
                ir_r.push(ir_samples_interleaved[i * ir_channels + 1]);
            }
        }

        // Peak Normalization
        let max_l = ir_l.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
        let max_r = ir_r.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
        let global_peak = max_l.max(max_r);

        if global_peak > 0.0 {
            let target_peak = 0.015;
            let scale = target_peak / global_peak;

            log::debug!(
                "[Convolver] Normalizing IR. Input Peak: {:.4}, Scale Factor: {:.4}",
                global_peak,
                scale
            );

            for x in ir_l.iter_mut() {
                *x *= scale;
            }
            for x in ir_r.iter_mut() {
                *x *= scale;
            }
        } else {
            log::warn!("[Convolver] IR appears to be silent.");
        }

        let mut convolver_l = FFTConvolver::<f32>::default();
        let mut convolver_r = FFTConvolver::<f32>::default();

        let _ = convolver_l.init(block_size, &ir_l);
        let _ = convolver_r.init(block_size, &ir_r);

        log::info!("[Convolver] Successfully prepared IR.");

        Ok(Self {
            convolver_l,
            convolver_r,
            is_loaded: true,
            block_size,
        })
    }

    pub fn process(&mut self, dry_l: &[f32], dry_r: &[f32], wet_l: &mut [f32], wet_r: &mut [f32]) {
        if !self.is_loaded {
            wet_l.fill(0.0);
            wet_r.fill(0.0);
            return;
        }

        if dry_l.len() != self.block_size || dry_r.len() != self.block_size {
            log::error!("[Convolver] Block size mismatch!");
            wet_l.fill(0.0);
            wet_r.fill(0.0);
            return;
        }

        let _ = self.convolver_l.process(dry_l, wet_l);
        let _ = self.convolver_r.process(dry_r, wet_r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flac_codec::encode::FlacSampleWriter;

    #[test]
    fn reads_the_same_from_wav_and_flac() {
        let folder = std::env::temp_dir();
        let name = format!("rusty-pipes-reverb-{}", std::process::id());
        let (wav, flac) = (
            folder.join(format!("{}.wav", name)),
            folder.join(format!("{}.FLAC", name)),
        );
        let samples: Vec<i32> = (0..20_000).map(|i| (i * 7919) % 60_000 - 30_000).collect();

        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 24,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&wav, spec).unwrap();
        samples
            .iter()
            .for_each(|s| writer.write_sample(*s).unwrap());
        writer.finalize().unwrap();
        let file = File::create(&flac).unwrap();
        let options = flac_codec::encode::Options::default();
        let mut writer = FlacSampleWriter::new(file, options, 44_100, 24, 2, None).unwrap();
        writer.write(&samples).unwrap();
        writer.finalize().unwrap();

        let (a, b) = (
            read_impulse_response(&wav).unwrap(),
            read_impulse_response(&flac).unwrap(),
        );
        assert_eq!((a.channels, a.sample_rate), (2, 44_100));
        assert_eq!((b.channels, b.sample_rate), (2, 44_100));
        assert_eq!(a.samples.len(), b.samples.len());
        let pairs = a.samples.iter().zip(&b.samples);
        assert!(pairs.into_iter().all(|(a, b)| (a - b).abs() < 1e-6));
        assert!(
            StereoConvolver::from_file(&flac, 48_000, 256)
                .unwrap()
                .is_loaded
        );

        // A file that was cut off is a bit shorter
        let bytes = std::fs::read(&flac).unwrap();
        std::fs::write(&flac, &bytes[..bytes.len() * 3 / 4]).unwrap();
        let cut = read_impulse_response(&flac).unwrap().samples;
        assert!(!cut.is_empty() && cut.len() < b.samples.len());
        assert!(cut == b.samples[..cut.len()]);

        std::fs::write(&flac, "no sound").unwrap();
        assert!(StereoConvolver::from_file(&flac, 48_000, 256).is_err());
        std::fs::remove_file(wav).unwrap();
        std::fs::remove_file(flac).unwrap();
    }
}
