//! Keeps the samples of an organ in RAM as FLAC, which needs about a third of the space of
//! 24-bit WAV files and restores the exact same samples.

use anyhow::{Context, Result, anyhow};
use byteorder::{LittleEndian, ReadBytesExt};
use flac_codec::encode::{FlacSampleWriter, Options};
use rayon::prelude::*;
use rust_i18n::t;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::UNIX_EPOCH;
use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::packet::PacketRef;
use symphonia::core::units::{Duration as FrameCount, Timestamp};
use symphonia::default::codecs::FlacDecoder;
use symphonia::default::formats::FlacReader;

use crate::organ::PreloadedSample;
use crate::wav::{IsWavPackError, WavSampleReader, find_loop_info, parse_wav_metadata};
use crate::wav_converter;

/// Frames per FLAC block. Only the last block of a sample is shorter.
const BLOCK_FRAMES: u16 = 4096;
/// Frames at the start of each sample that stay uncompressed, so that a note can start
/// before a loader thread has decoded anything. Ends at the start of a block.
const HEAD_FRAMES: usize = 2 * BLOCK_FRAMES as usize;

const CACHE_MAGIC: &[u8; 4] = b"RPF2";

/// A whole sample, compressed without loss.
pub struct FlacSample {
    flac: Box<[u8]>,
    /// Where each block starts in `flac`, followed by the end of the last one. Symphonia can
    /// also search for blocks, but doesn't always find the first and last ones.
    block_offsets: Box<[u32]>,
    codec_params: AudioCodecParameters,
    total_frames: usize,
}

impl FlacSample {
    fn new(flac: Vec<u8>, block_offsets: Vec<u32>) -> Result<Self> {
        // The part up to the end of the first block is enough to read the parameters
        let start = block_offsets
            .get(1)
            .and_then(|end| flac.get(..*end as usize))
            .ok_or_else(|| anyhow!("Invalid FLAC blocks"))?;
        let reader = open_flac(start)?;
        let track = &reader.tracks()[0];
        let Some(CodecParameters::Audio(codec_params)) = track.codec_params.clone() else {
            return Err(anyhow!("No FLAC audio parameters"));
        };
        let total_frames = track.num_frames.unwrap_or(0) as usize;
        let is_valid = total_frames > 0
            && block_offsets.len() == total_frames.div_ceil(BLOCK_FRAMES as usize) + 1
            && block_offsets.is_sorted()
            && block_offsets.last().map(|end| *end as usize) == Some(flac.len());
        if !is_valid {
            return Err(anyhow!("Invalid FLAC blocks"));
        }
        Ok(Self {
            flac: flac.into_boxed_slice(),
            block_offsets: block_offsets.into_boxed_slice(),
            codec_params,
            total_frames,
        })
    }

    /// Finds the blocks of a newly compressed sample.
    fn index(flac: Vec<u8>) -> Result<Self> {
        let mut reader = open_flac(&flac)?;
        let mut sizes = Vec::new();
        while let Ok(Some(packet)) = reader.next_packet() {
            sizes.push(packet.data.len());
        }
        // The blocks are at the end, without gaps
        let mut offset = flac
            .len()
            .checked_sub(sizes.iter().sum())
            .ok_or_else(|| anyhow!("Invalid FLAC blocks"))?;
        let mut block_offsets = vec![u32::try_from(offset)?];
        for size in sizes {
            offset += size;
            block_offsets.push(u32::try_from(offset)?);
        }
        Self::new(flac, block_offsets)
    }

    /// Size in bytes
    pub fn size_in_memory(&self) -> usize {
        self.flac.len() + size_of_val(&*self.block_offsets)
    }
}

fn open_flac(flac: &[u8]) -> Result<FlacReader<'static>> {
    let source = MediaSourceStream::new(Box::new(Cursor::new(flac.to_vec())), Default::default());
    let reader = FlacReader::try_new(source, FormatOptions::default())?;
    if reader.tracks().is_empty() {
        return Err(anyhow!("No FLAC track"));
    }
    Ok(reader)
}

struct CompressedSample {
    flac: Arc<FlacSample>,
    loop_info: Option<(u32, u32)>,
}

/// Size and modification time of a sample file, to notice when it was replaced.
#[derive(Clone, Copy, PartialEq)]
struct FileStamp {
    size: u64,
    modified_ns: u64,
}

impl FileStamp {
    fn of(path: &Path) -> Result<Self> {
        let metadata = fs::metadata(path)?;
        let modified = metadata.modified()?.duration_since(UNIX_EPOCH)?;
        Ok(Self {
            size: metadata.len(),
            modified_ns: modified.as_nanos() as u64,
        })
    }
}

/// Decodes a compressed sample to stereo frames.
pub struct FlacFrameReader {
    sample: Arc<FlacSample>,
    decoder: FlacDecoder,
    /// The decoded block and its number
    block: Vec<[f32; 2]>,
    /// Interleaved samples of the block, as the decoder returns them
    interleaved: Vec<i32>,
    block_index: usize,
    /// Next frame to return from the block
    index: usize,
}

impl FlacFrameReader {
    /// Starts at the given frame.
    pub fn new(sample: Arc<FlacSample>, start_frame: usize) -> Result<Self> {
        let decoder = FlacDecoder::try_new(&sample.codec_params, &AudioDecoderOptions::default())?;
        let mut reader = Self {
            sample,
            decoder,
            block: Vec::with_capacity(BLOCK_FRAMES as usize),
            interleaved: Vec::with_capacity(BLOCK_FRAMES as usize * 2),
            block_index: 0,
            index: 0,
        };
        reader.seek_to_frame(start_frame)?;
        Ok(reader)
    }

    /// Continues reading at the given frame. Keeps the decoded block if the frame is in it,
    /// which makes short loops cheap.
    pub fn seek_to_frame(&mut self, frame: usize) -> Result<()> {
        let block_index = frame / BLOCK_FRAMES as usize;
        if block_index != self.block_index || self.block.is_empty() {
            self.decode_block(block_index)?;
        }
        self.index = frame % BLOCK_FRAMES as usize;
        Ok(())
    }

    /// Returns the next frame, or None at the end of the sample.
    pub fn next_frame(&mut self) -> Option<[f32; 2]> {
        if self.index >= self.block.len() {
            let next_block = self.block_index + 1;
            if next_block + 1 >= self.sample.block_offsets.len() {
                return None;
            }
            if let Err(e) = self.decode_block(next_block) {
                log::error!("Failed to decode compressed sample: {}", e);
                return None;
            }
            self.index = 0;
        }
        let frame = self.block.get(self.index).copied();
        self.index += 1;
        frame
    }

    fn decode_block(&mut self, block_index: usize) -> Result<()> {
        self.block.clear();
        let sample = &self.sample;
        let Some(&[start, end]) = sample.block_offsets.get(block_index..block_index + 2) else {
            return Err(anyhow!("No FLAC block {}", block_index));
        };
        let start_frame = block_index * BLOCK_FRAMES as usize;
        let frames = (sample.total_frames - start_frame).min(BLOCK_FRAMES as usize);
        let packet = PacketRef::new(
            0,
            Timestamp::new(start_frame as i64),
            FrameCount::new(frames as u64),
            &sample.flac[start as usize..end as usize],
        );

        // The decoder scales all bit depths to 32 bits
        let decoded = self.decoder.decode_ref(&packet)?;
        if !matches!(decoded, GenericAudioBufferRef::S32(_)) {
            return Err(anyhow!("Unexpected FLAC sample format"));
        }
        if decoded.frames() != frames {
            return Err(anyhow!("Unexpected length of FLAC block {}", block_index));
        }
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved::<i32>(&mut self.interleaved);
        let to_f32 = |sample: i32| sample as f32 / 2147483648.0;
        self.block.extend(
            self.interleaved
                .chunks_exact(channels)
                .map(|frame| [to_f32(frame[0]), to_f32(frame[1.min(channels - 1)])]),
        );
        self.block_index = block_index;
        Ok(())
    }
}

fn encode(
    samples: &[i32],
    sample_rate: u32,
    bits_per_sample: u16,
    channels: usize,
) -> Result<FlacSample> {
    let options = Options::default()
        .block_size(BLOCK_FRAMES)?
        .no_padding()
        .no_seektable();
    let mut flac = Cursor::new(Vec::new());
    let mut writer = FlacSampleWriter::new(
        &mut flac,
        options,
        sample_rate,
        bits_per_sample as u32,
        channels as u8,
        Some(samples.len() as u64),
    )?;
    writer.write(samples)?;
    writer.finalize()?;
    FlacSample::index(flac.into_inner())
}

/// Compresses a WAV file. Returns None if FLAC can't store its samples exactly.
fn compress_sample(path: &Path, sample_rate: u32) -> Result<Option<CompressedSample>> {
    let mut reader = BufReader::with_capacity(256 * 1024, File::open(path)?);
    let (fmt, chunks, data_start, data_size) = match parse_wav_metadata(&mut reader, path) {
        Err(e) if e.is::<IsWavPackError>() => return Ok(None),
        result => result?,
    };
    if fmt.sample_rate != sample_rate {
        return Err(anyhow!(
            "Sample rate mismatch: {} != {}",
            fmt.sample_rate,
            sample_rate
        ));
    }
    let bits = fmt.bits_per_sample;
    if !matches!(bits, 16 | 24) || fmt.frame_count(data_size) == 0 {
        return Ok(None);
    }

    // Only the first two channels are used
    let source_channels = fmt.num_channels as usize;
    let channels = source_channels.min(2);
    // An f32 holds 24-bit samples exactly, so this restores the integers from the file
    let scale = (1i32 << (bits - 1)) as f32;
    let mut samples: Vec<i32> = WavSampleReader::new(reader, fmt, data_start, data_size)?
        .enumerate()
        .filter(|(i, _)| i % source_channels < channels)
        .map(|(_, sample)| (sample * scale) as i32)
        .collect();
    samples.truncate(samples.len() - samples.len() % channels);

    let flac = Arc::new(encode(&samples, sample_rate, bits, channels)?);

    // Make sure that nothing was lost, as the original isn't used for playback anymore
    let mut decoded = FlacFrameReader::new(Arc::clone(&flac), 0)?;
    let is_exact = samples.chunks_exact(channels).all(|frame| {
        let expected = [frame[0], frame[channels - 1]].map(|sample| sample as f32 / scale);
        decoded.next_frame() == Some(expected)
    }) && decoded.next_frame().is_none();
    if !is_exact {
        return Err(anyhow!("Compressed sample differs from the original"));
    }

    Ok(Some(CompressedSample {
        flac,
        loop_info: find_loop_info(&chunks),
    }))
}

/// Decodes the start of a compressed sample, so that it can be played.
fn prepare_sample(sample: &CompressedSample) -> Result<PreloadedSample> {
    let mut reader = FlacFrameReader::new(Arc::clone(&sample.flac), 0)?;
    let total_frames = sample.flac.total_frames;
    let head_frames = HEAD_FRAMES.min(total_frames);
    let mut head = Vec::with_capacity(head_frames * 2);
    for _ in 0..head_frames {
        let frame = reader
            .next_frame()
            .ok_or_else(|| anyhow!("Compressed sample is incomplete"))?;
        head.extend(frame);
    }
    Ok(PreloadedSample::new_compressed(
        head,
        Arc::clone(&sample.flac),
        total_frames,
        sample.loop_info,
    ))
}

fn load_uncompressed(path: &Path, sample_rate: u32) -> Result<PreloadedSample> {
    let (samples, metadata) = wav_converter::load_sample_as_f32(path, sample_rate)?;
    let channels = metadata.channel_count.max(1) as usize;
    let total_frames = samples.len() / channels;
    Ok(PreloadedSample::new(
        Arc::new(samples),
        channels,
        total_frames,
        metadata.loop_info,
    ))
}

/// Loads samples completely into RAM, compressed where possible. The compressed samples are
/// saved to `cache_path`, because compressing a whole organ takes a while.
pub fn load_samples(
    paths: &[PathBuf],
    sample_rate: u32,
    cache_path: Option<&Path>,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
) -> HashMap<PathBuf, Arc<PreloadedSample>> {
    let stamps: HashMap<PathBuf, FileStamp> = paths
        .par_iter()
        .filter_map(|path| Some((path.clone(), FileStamp::of(path).ok()?)))
        .collect();

    let mut compressed = HashMap::new();
    if let Some(cache_path) = cache_path.filter(|path| path.exists()) {
        if let Err(e) = read_cache(cache_path, &stamps, &mut compressed, progress_tx) {
            log::warn!("[Cache] Can't read all of {:?}: {}", cache_path, e);
        }
        log::info!(
            "[Cache] Loaded {} compressed samples from {:?}",
            compressed.len(),
            cache_path
        );
    }

    let missing: Vec<&PathBuf> = paths
        .iter()
        .filter(|path| !compressed.contains_key(*path))
        .collect();
    let done = AtomicUsize::new(0);
    let new_samples: Vec<(PathBuf, CompressedSample)> = missing
        .par_iter()
        .filter_map(|path| {
            let result = compress_sample(path, sample_rate);
            let count = done.fetch_add(1, Ordering::Relaxed) + 1;
            if count % 10 == 0 || count == missing.len() {
                send_progress(progress_tx, count, missing.len(), "gui.progress_compress");
            }
            match result {
                Ok(sample) => Some(((*path).clone(), sample?)),
                Err(e) => {
                    log::warn!("[Cache] Can't compress {:?}: {}", path, e);
                    None
                }
            }
        })
        .collect();

    if !new_samples.is_empty() {
        log::info!("[Cache] Compressed {} samples", new_samples.len());
        compressed.extend(new_samples);
        if let Some(cache_path) = cache_path {
            if let Err(e) = write_cache(cache_path, &stamps, &compressed, progress_tx) {
                log::error!("[Cache] Failed to save compressed samples: {}", e);
            }
        }
    }

    let samples: HashMap<PathBuf, Arc<PreloadedSample>> = paths
        .par_iter()
        .filter_map(|path| {
            let sample = compressed
                .get(path)
                .and_then(|sample| {
                    prepare_sample(sample)
                        .inspect_err(|e| log::warn!("[Cache] Can't decode {:?}: {}", path, e))
                        .ok()
                })
                .map_or_else(|| load_uncompressed(path, sample_rate), Ok);
            match sample {
                Ok(sample) => Some((path.clone(), Arc::new(sample))),
                Err(e) => {
                    log::warn!("[Cache] Failed to load {:?}: {}", path, e);
                    None
                }
            }
        })
        .collect();

    let ram_bytes: usize = samples.values().map(|sample| sample.size_in_memory()).sum();
    log::info!(
        "[Cache] {} of {} samples are compressed, using {} MB of RAM in total.",
        compressed.len(),
        paths.len(),
        ram_bytes / (1024 * 1024)
    );
    samples
}

fn send_progress(
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
    count: usize,
    total: usize,
    key: &str,
) {
    if let Some(tx) = progress_tx {
        let _ = tx.send((count as f32 / total.max(1) as f32, t!(key).to_string()));
    }
}

/// Reads all samples from the cache file that are still needed and unchanged.
fn read_cache(
    cache_path: &Path,
    stamps: &HashMap<PathBuf, FileStamp>,
    samples: &mut HashMap<PathBuf, CompressedSample>,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
) -> Result<()> {
    // Paths are stored as text, which may not be exact on all systems
    let paths: HashMap<String, &PathBuf> = stamps
        .keys()
        .map(|path| (path.to_string_lossy().into_owned(), path))
        .collect();

    let mut reader = BufReader::with_capacity(1024 * 1024, File::open(cache_path)?);
    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic)?;
    if &magic != CACHE_MAGIC {
        return Err(anyhow!("Unknown format"));
    }

    let mut numbers = [0u8; 8];
    reader.read_exact(&mut numbers)?;
    let count = u64::from_le_bytes(numbers) as usize;
    for i in 0..count {
        // Each entry is a header, the FLAC data and a checksum of both
        let mut lengths = [0u8; 16];
        reader.read_exact(&mut lengths)?;
        let header_length = u64::from_le_bytes(lengths[..8].try_into().unwrap());
        let flac_length = u64::from_le_bytes(lengths[8..].try_into().unwrap());
        let header = read_bytes(&mut reader, header_length)?;
        let entry = CacheEntry::parse(&header)?;

        match paths.get(&entry.path) {
            Some(path) if stamps.get(*path) == Some(&entry.stamp) => {
                let flac = read_bytes(&mut reader, flac_length)?;
                let mut checksum = [0u8; 4];
                reader.read_exact(&mut checksum)?;
                if u32::from_le_bytes(checksum) == checksum_of(&header, &flac) {
                    let sample = CompressedSample {
                        flac: Arc::new(FlacSample::new(flac, entry.block_offsets)?),
                        loop_info: entry.loop_info,
                    };
                    samples.insert((*path).clone(), sample);
                } else {
                    // It will be compressed again, like all missing samples
                    log::warn!("[Cache] Compressed data of {:?} is damaged", path);
                }
            }
            _ => reader.seek_relative(i64::try_from(flac_length)?.saturating_add(4))?,
        }
        if (i + 1) % 100 == 0 || i + 1 == count {
            send_progress(progress_tx, i + 1, count, "gui.progress_cache_read");
        }
    }
    Ok(())
}

/// Describes one sample in the cache file.
struct CacheEntry {
    path: String,
    stamp: FileStamp,
    loop_info: Option<(u32, u32)>,
    block_offsets: Vec<u32>,
}

impl CacheEntry {
    fn to_bytes(&self) -> Vec<u8> {
        let (loop_start, loop_end) = self.loop_info.unwrap_or((0, 0));
        let mut bytes = Vec::new();
        bytes.extend(self.stamp.size.to_le_bytes());
        bytes.extend(self.stamp.modified_ns.to_le_bytes());
        let numbers = [
            self.loop_info.is_some() as u32,
            loop_start,
            loop_end,
            self.block_offsets.len() as u32,
        ];
        for number in numbers.iter().chain(&self.block_offsets) {
            bytes.extend(number.to_le_bytes());
        }
        bytes.extend(self.path.as_bytes());
        bytes
    }

    fn parse(mut bytes: &[u8]) -> Result<Self> {
        let stamp = FileStamp {
            size: bytes.read_u64::<LittleEndian>()?,
            modified_ns: bytes.read_u64::<LittleEndian>()?,
        };
        let has_loop = bytes.read_u32::<LittleEndian>()? != 0;
        let loop_start = bytes.read_u32::<LittleEndian>()?;
        let loop_end = bytes.read_u32::<LittleEndian>()?;
        let block_count = bytes.read_u32::<LittleEndian>()?;
        let block_offsets = (0..block_count)
            .map(|_| bytes.read_u32::<LittleEndian>())
            .collect::<std::io::Result<_>>()?;
        Ok(Self {
            path: String::from_utf8(bytes.to_vec())?,
            stamp,
            loop_info: has_loop.then_some((loop_start, loop_end)),
            block_offsets,
        })
    }
}

fn checksum_of(header: &[u8], flac: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(header);
    hasher.update(flac);
    hasher.finalize()
}

/// Doesn't trust the length, which would be random in a damaged file.
fn read_bytes(reader: &mut BufReader<File>, length: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(length.min(64 * 1024 * 1024) as usize);
    reader.take(length).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        return Err(anyhow!("File is truncated"));
    }
    Ok(bytes)
}

/// Writes to a temporary file first, so that an incomplete cache never replaces a good one.
fn write_cache(
    cache_path: &Path,
    stamps: &HashMap<PathBuf, FileStamp>,
    samples: &HashMap<PathBuf, CompressedSample>,
    progress_tx: &Option<mpsc::Sender<(f32, String)>>,
) -> Result<()> {
    let temp_path = cache_path.with_extension("tmp");
    let write = || -> Result<()> {
        let mut writer = BufWriter::with_capacity(1024 * 1024, File::create(&temp_path)?);
        writer.write_all(CACHE_MAGIC)?;
        let entries: Vec<_> = samples
            .iter()
            .filter_map(|(path, sample)| Some((path, sample, stamps.get(path)?)))
            .collect();
        writer.write_all(&(entries.len() as u64).to_le_bytes())?;
        for (i, (path, sample, stamp)) in entries.iter().enumerate() {
            let flac = &sample.flac.flac;
            let entry = CacheEntry {
                path: path.to_string_lossy().into_owned(),
                stamp: **stamp,
                loop_info: sample.loop_info,
                block_offsets: sample.flac.block_offsets.to_vec(),
            };
            let header = entry.to_bytes();
            writer.write_all(&(header.len() as u64).to_le_bytes())?;
            writer.write_all(&(flac.len() as u64).to_le_bytes())?;
            writer.write_all(&header)?;
            writer.write_all(flac)?;
            writer.write_all(&checksum_of(&header, flac).to_le_bytes())?;
            if (i + 1) % 100 == 0 || i + 1 == entries.len() {
                send_progress(
                    progress_tx,
                    i + 1,
                    entries.len(),
                    "gui.progress_cache_write",
                );
            }
        }
        writer.flush()?;
        Ok(())
    };
    let result = write().and_then(|_| {
        fs::rename(&temp_path, cache_path).context("Can't replace the old cache file")
    });
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_from_any_block() {
        // Noise makes large blocks, and the length of the last one matters for finding it
        let mut seed = 1u32;
        for total_frames in [1, 4095, 4096, 4097, 16_349, 16_384, 20_000] {
            let samples: Vec<i32> = (0..total_frames * 2)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    seed as i32 >> 8
                })
                .collect();
            let flac = Arc::new(encode(&samples, 48_000, 24, 2).unwrap());
            let mut reader = FlacFrameReader::new(Arc::clone(&flac), 0).unwrap();
            let blocks = (0..total_frames).step_by(BLOCK_FRAMES as usize);
            // Also jump back to the first block at the end
            for start in blocks.chain([total_frames - 1, 0]) {
                reader.seek_to_frame(start).unwrap();
                for frame in start..total_frames {
                    let expected = [samples[frame * 2], samples[frame * 2 + 1]];
                    let actual = reader.next_frame().unwrap();
                    assert_eq!(actual.map(|s| (s * 8_388_608.0) as i32), expected);
                }
                assert!(reader.next_frame().is_none());
            }
        }
    }
}
