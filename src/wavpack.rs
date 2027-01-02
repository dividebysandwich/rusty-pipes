//! Reads samples that are packed with WavPack. Sample sets for GrandOrgue often come this way,
//! with the files still named `.wav`.
//!
//! WavPack keeps the parts of the original WAV file that surround the samples, so the loop
//! points and cue markers of a pipe are still there. Unpacking gives the original file back.

use anyhow::{Result, anyhow, bail};
use byteorder::{LittleEndian, WriteBytesExt};
use std::io::{Cursor, ErrorKind, Read, Seek, Write};
use std::path::Path;

use crate::wav::{OtherChunk, WavFmt, parse_wav_metadata};

const BLOCK_HEADER_LEN: u64 = 32;
/// The start of the original file, up to the samples.
const ID_RIFF_HEADER: u8 = 0x21;
/// What followed the samples in the original file.
const ID_RIFF_TRAILER: u8 = 0x22;
const ID_MASK: u8 = 0x3f;
const ID_ODD_SIZE: u8 = 0x40;
const ID_LARGE: u8 = 0x80;

const FLAG_MONO: u32 = 1 << 2;
const FLAG_FLOAT: u32 = 1 << 7;
const SAMPLE_RATES: [u32; 15] = [
    6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000,
    192000,
];

/// What a WavPack file holds besides the packed samples.
struct Wrapper {
    riff_header: Vec<u8>,
    riff_trailer: Vec<u8>,
    /// The flags of the first block, which describe the sample format.
    flags: u32,
    /// Where the last block ends. Tags may follow.
    blocks_end: u64,
}

/// Collects the parts of the original WAV file without unpacking any samples.
fn read_wrapper<R: Read + Seek>(reader: &mut R) -> Result<Wrapper> {
    let mut wrapper = Wrapper {
        riff_header: Vec::new(),
        riff_trailer: Vec::new(),
        flags: 0,
        blocks_end: 0,
    };
    let mut is_first = true;
    loop {
        let mut header = [0u8; BLOCK_HEADER_LEN as usize];
        match reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        }
        if &header[..4] != b"wvpk" {
            break;
        }
        let block_len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as u64 + 8;
        if block_len < BLOCK_HEADER_LEN {
            bail!("Damaged WavPack block");
        }
        if is_first {
            wrapper.flags = u32::from_le_bytes(header[24..28].try_into().unwrap());
            is_first = false;
        }

        let mut left = block_len - BLOCK_HEADER_LEN;
        while left >= 2 {
            let mut start = [0u8; 2];
            reader.read_exact(&mut start)?;
            left -= 2;
            let id = start[0];
            let mut words = start[1] as u64;
            if id & ID_LARGE != 0 {
                if left < 2 {
                    bail!("Damaged WavPack block");
                }
                let mut more = [0u8; 2];
                reader.read_exact(&mut more)?;
                left -= 2;
                words |= (more[0] as u64) << 8 | (more[1] as u64) << 16;
            }
            let stored = words * 2;
            let padding = (id & ID_ODD_SIZE != 0) as u64;
            if stored > left || stored < padding {
                bail!("Damaged WavPack block");
            }
            let part = match id & ID_MASK {
                ID_RIFF_HEADER => Some(&mut wrapper.riff_header),
                ID_RIFF_TRAILER => Some(&mut wrapper.riff_trailer),
                _ => None,
            };
            match part {
                Some(part) => {
                    reader.by_ref().take(stored - padding).read_to_end(part)?;
                    reader.seek_relative(padding as i64)?;
                }
                None => reader.seek_relative(stored as i64)?,
            }
            left -= stored;
        }
        reader.seek_relative(left as i64)?;
        wrapper.blocks_end += block_len;
    }
    if is_first {
        bail!("Not a WavPack file");
    }
    Ok(wrapper)
}

impl Wrapper {
    /// The sample format from the first block, for files that were not made from a WAV file.
    fn format_from_flags(&self) -> Result<WavFmt> {
        let rate_index = (self.flags >> 23) as usize & 0xf;
        let Some(&sample_rate) = SAMPLE_RATES.get(rate_index) else {
            bail!("Unusual sample rate");
        };
        let is_float = self.flags & FLAG_FLOAT != 0;
        Ok(WavFmt {
            audio_format: if is_float { 3 } else { 1 },
            num_channels: if self.flags & FLAG_MONO != 0 { 1 } else { 2 },
            sample_rate,
            bits_per_sample: ((self.flags & 3) as u16 + 1) * 8,
        })
    }
}

/// Reads the chunks that follow the samples of a WAV file.
fn parse_trailing_chunks(mut data: &[u8]) -> Vec<OtherChunk> {
    let mut chunks = Vec::new();
    while data.len() >= 8 {
        let id: [u8; 4] = data[..4].try_into().unwrap();
        let size = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let Some(content) = data.get(8..8 + size) else {
            break;
        };
        chunks.push(OtherChunk {
            id,
            data: content.to_vec(),
        });
        data = data.get(8 + size + size % 2..).unwrap_or_default();
    }
    chunks
}

/// The sample format and the chunks (loop points, cue markers) of the WAV file that a WavPack
/// file was made from. No samples are unpacked for this.
pub fn read_metadata<R: Read + Seek>(
    reader: &mut R,
    path: &Path,
) -> Result<(WavFmt, Vec<OtherChunk>)> {
    let wrapper = read_wrapper(reader)
        .map_err(|e| anyhow!("Failed to read WavPack file {:?}: {}", path, e))?;
    if wrapper.riff_header.is_empty() {
        let format = wrapper
            .format_from_flags()
            .map_err(|e| anyhow!("Failed to read WavPack file {:?}: {}", path, e))?;
        return Ok((format, Vec::new()));
    }
    let (format, mut chunks, _, _) =
        parse_wav_metadata(&mut Cursor::new(&wrapper.riff_header), path)?;
    chunks.extend(parse_trailing_chunks(&wrapper.riff_trailer));
    Ok((format, chunks))
}

/// Unpacks a WavPack file into the WAV file that it was made from.
pub fn unpack(packed: &[u8], path: &Path) -> Result<Vec<u8>> {
    let fail = |e: String| anyhow!("Failed to unpack WavPack file {:?}: {}", path, e);
    let wrapper = read_wrapper(&mut Cursor::new(packed)).map_err(|e| fail(e.to_string()))?;
    let blocks = &packed[..wrapper.blocks_end as usize];
    let decoded = wavicle::decode_stream(blocks).map_err(|e| fail(e.to_string()))?;

    let bytes_per_sample = (decoded.bits_per_sample / 8) as usize;
    let data_len = decoded.samples.len() * bytes_per_sample;
    let mut wav = wrapper.riff_header;
    if wav.is_empty() {
        let channels = decoded.channels as u16;
        let block_align = channels * bytes_per_sample as u16;
        wav.write_all(b"RIFF")?;
        wav.write_u32::<LittleEndian>(36 + data_len as u32)?;
        wav.write_all(b"WAVEfmt ")?;
        wav.write_u32::<LittleEndian>(16)?;
        wav.write_u16::<LittleEndian>(if decoded.is_float { 3 } else { 1 })?;
        wav.write_u16::<LittleEndian>(channels)?;
        wav.write_u32::<LittleEndian>(decoded.sample_rate)?;
        wav.write_u32::<LittleEndian>(decoded.sample_rate * block_align as u32)?;
        wav.write_u16::<LittleEndian>(block_align)?;
        wav.write_u16::<LittleEndian>(decoded.bits_per_sample as u16)?;
        wav.write_all(b"data")?;
        wav.write_u32::<LittleEndian>(data_len as u32)?;
    }
    wav.reserve(data_len + wrapper.riff_trailer.len());
    for sample in &decoded.samples {
        wav.extend_from_slice(&sample.to_le_bytes()[..bytes_per_sample]);
    }
    wav.extend_from_slice(&wrapper.riff_trailer);
    Ok(wav)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{find_loop_info, parse_cue_chunk};

    const LOOPED_WAV: &[u8] = include_bytes!("../tests/wavpack/looped.wav");
    const LOOPED: &[u8] = include_bytes!("../tests/wavpack/looped.wv");
    const HEADERLESS: &[u8] = include_bytes!("../tests/wavpack/headerless.wv");
    const HEADERLESS_PCM: &[u8] = include_bytes!("../tests/wavpack/headerless.pcm");

    #[test]
    fn unpacking_restores_the_original_file() {
        let wav = unpack(LOOPED, Path::new("looped.wv")).unwrap();
        assert!(wav == LOOPED_WAV);
    }

    #[test]
    fn loop_points_and_cue_markers_are_found_without_unpacking() {
        let (fmt, chunks) =
            read_metadata(&mut Cursor::new(LOOPED), Path::new("looped.wv")).unwrap();
        assert_eq!(
            (
                fmt.audio_format,
                fmt.num_channels,
                fmt.sample_rate,
                fmt.bits_per_sample
            ),
            (1, 2, 48000, 24)
        );
        // The cue markers are stored before the samples and the loop points after them
        assert_eq!(find_loop_info(&chunks), Some((300, 899)));
        let cue = chunks.iter().find(|chunk| &chunk.id == b"cue ").unwrap();
        assert_eq!(parse_cue_chunk(&cue.data), [1000]);
    }

    #[test]
    fn tags_after_the_samples_are_ignored() {
        let mut tagged = LOOPED.to_vec();
        tagged.extend_from_slice(b"APETAGEX and whatever else a tag holds, which is no block");
        let wav = unpack(&tagged, Path::new("tagged.wv")).unwrap();
        assert!(wav == LOOPED_WAV);
    }

    #[test]
    fn file_without_the_original_header_becomes_a_wav_file() {
        let path = Path::new("headerless.wv");
        let (fmt, chunks) = read_metadata(&mut Cursor::new(HEADERLESS), path).unwrap();
        assert_eq!(
            (
                fmt.audio_format,
                fmt.num_channels,
                fmt.sample_rate,
                fmt.bits_per_sample
            ),
            (1, 1, 44100, 16)
        );
        assert!(chunks.is_empty());

        let wav = unpack(HEADERLESS, path).unwrap();
        let (fmt, _, data_start, data_size) =
            parse_wav_metadata(&mut Cursor::new(&wav), path).unwrap();
        assert_eq!(
            (
                fmt.audio_format,
                fmt.num_channels,
                fmt.sample_rate,
                fmt.bits_per_sample
            ),
            (1, 1, 44100, 16)
        );
        assert!(&wav[data_start as usize..][..data_size as usize] == HEADERLESS_PCM);
    }

    #[test]
    fn damaged_file_is_an_error() {
        let path = Path::new("damaged.wv");
        assert!(unpack(&LOOPED[..LOOPED.len() / 2], path).is_err());
        assert!(unpack(b"wvpk\x01\x00\x00\x00", path).is_err());
        assert!(read_metadata(&mut Cursor::new(b"RIFF"), path).is_err());
    }
}
