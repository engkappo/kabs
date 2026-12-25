//! Block compressors and the logic that picks between them.

use std::io::{Read, Write};
use std::time::Instant;

use liblzma::stream::{Check, Filters, LzmaOptions, Stream, PRESET_EXTREME};
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    /// Pick per block from the compression level, storing incompressible data.
    #[default]
    Auto,
    Store,
    Zstd,
    Lzma2,
    Brotli,
    /// Try several codecs on every block and keep the smallest.
    Best,
}

impl Codec {
    pub(crate) fn id(self) -> u8 {
        match self {
            Codec::Store => 0,
            Codec::Zstd => 1,
            Codec::Lzma2 => 2,
            Codec::Brotli => 3,
            // Never written to an archive: resolved before a block is stored.
            Codec::Auto | Codec::Best => 255,
        }
    }

    pub(crate) fn from_id(id: u8) -> Result<Self> {
        Ok(match id {
            0 => Codec::Store,
            1 => Codec::Zstd,
            2 => Codec::Lzma2,
            3 => Codec::Brotli,
            other => return Err(Error::corrupt(format!("unknown codec {other}"))),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Codec::Auto => "auto",
            Codec::Store => "store",
            Codec::Zstd => "zstd",
            Codec::Lzma2 => "lzma2",
            Codec::Brotli => "brotli",
            Codec::Best => "best",
        }
    }
}

/// What kind of data a solid block mostly holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    Normal,
    /// x86/x64 programs: LZMA2 gets a branch filter.
    Executable,
    /// Formats that are already compressed.
    Packed,
}

pub(crate) fn group_of(extension: &str) -> Group {
    match extension {
        "exe" | "dll" | "sys" | "ocx" | "scr" | "cpl" => Group::Executable,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "avif" | "mp3" | "aac" | "m4a"
        | "ogg" | "opus" | "flac" | "mp4" | "m4v" | "mkv" | "mov" | "avi" | "webm" | "zip"
        | "7z" | "rar" | "gz" | "bz2" | "xz" | "zst" | "kabs" | "apk" | "jar" | "docx" | "xlsx"
        | "pptx" => Group::Packed,
        _ => Group::Normal,
    }
}

/// Compression settings derived from the user's level (1..=5).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Preset {
    pub codec: Codec,
    pub zstd_level: i32,
    pub lzma_preset: u32,
    pub brotli_quality: u32,
    pub block_size: usize,
}

pub(crate) fn preset(level: u8) -> Preset {
    const MB: usize = 1 << 20;
    let (codec, zstd_level, lzma_preset, brotli_quality, block_size) = match level {
        0 => (Codec::Store, 1, 0, 1, 4 * MB),
        1 => (Codec::Zstd, 1, 1, 2, 4 * MB),
        2 => (Codec::Zstd, 5, 3, 4, 8 * MB),
        3 => (Codec::Zstd, 12, 5, 7, 16 * MB),
        4 => (Codec::Lzma2, 19, 7, 10, 32 * MB),
        _ => (Codec::Lzma2, 22, 9 | PRESET_EXTREME, 11, 64 * MB),
    };
    Preset {
        codec,
        zstd_level,
        lzma_preset,
        brotli_quality,
        block_size,
    }
}

/// Cheap test for data that will not shrink: compress a few slices quickly.
fn looks_incompressible(data: &[u8]) -> bool {
    const SLICE: usize = 16 * 1024;
    if data.len() < SLICE * 8 {
        return false;
    }
    let mut sample = Vec::with_capacity(SLICE * 4);
    for i in 0..4 {
        let start = (data.len() - SLICE) / 3 * i;
        sample.extend_from_slice(&data[start..start + SLICE]);
    }
    match zstd::bulk::compress(&sample, 1) {
        Ok(out) => out.len() * 100 > sample.len() * 97,
        Err(_) => false,
    }
}

fn lzma2(data: &[u8], preset: u32, x86: bool) -> Result<Vec<u8>> {
    let mut options = LzmaOptions::new_preset(preset).map_err(Error::other)?;
    // A dictionary larger than the block only wastes memory.
    let dict = (data.len() as u64)
        .next_power_of_two()
        .clamp(1 << 16, 1 << 26);
    options.dict_size(dict as u32);
    let mut filters = Filters::new();
    if x86 {
        filters.x86();
    }
    filters.lzma2(&options);
    let stream = Stream::new_stream_encoder(&filters, Check::None).map_err(Error::other)?;
    let mut encoder = liblzma::write::XzEncoder::new_stream(Vec::new(), stream);
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

fn brotli_compress(data: &[u8], quality: u32) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut writer = brotli::CompressorWriter::new(&mut out, 1 << 16, quality, 22);
        writer.write_all(data)?;
        writer.flush()?;
    }
    Ok(out)
}

fn encode_with(codec: Codec, data: &[u8], p: &Preset, group: Group) -> Result<Vec<u8>> {
    Ok(match codec {
        Codec::Store => data.to_vec(),
        Codec::Zstd => zstd::bulk::compress(data, p.zstd_level)?,
        Codec::Lzma2 => lzma2(data, p.lzma_preset, group == Group::Executable)?,
        Codec::Brotli => brotli_compress(data, p.brotli_quality)?,
        Codec::Auto | Codec::Best => return Err(Error::other("codec was not resolved")),
    })
}

/// Compress one block, returning the codec actually used and the bytes.
pub(crate) fn encode_block(
    requested: Codec,
    data: &[u8],
    p: &Preset,
    group: Group,
) -> Result<(Codec, Vec<u8>)> {
    if requested == Codec::Store || p.codec == Codec::Store || looks_incompressible(data) {
        return Ok((Codec::Store, data.to_vec()));
    }
    let candidates: &[Codec] = match requested {
        Codec::Auto => std::slice::from_ref(&p.codec),
        Codec::Best => &[Codec::Lzma2, Codec::Brotli, Codec::Zstd],
        ref one => std::slice::from_ref(one),
    };
    let mut best: Option<(Codec, Vec<u8>)> = None;
    for &codec in candidates {
        let out = encode_with(codec, data, p, group)?;
        if best.as_ref().is_none_or(|(_, b)| out.len() < b.len()) {
            best = Some((codec, out));
        }
    }
    match best {
        Some((codec, out)) if out.len() < data.len() => Ok((codec, out)),
        _ => Ok((Codec::Store, data.to_vec())),
    }
}

/// Decompress a block that must expand to exactly `raw_len` bytes.
pub(crate) fn decode_block(codec: Codec, data: &[u8], raw_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(raw_len);
    // Never read more than one byte past the promised size.
    let limit = raw_len as u64 + 1;
    match codec {
        Codec::Store => out.extend_from_slice(data),
        Codec::Zstd => {
            zstd::stream::read::Decoder::new(data)?
                .take(limit)
                .read_to_end(&mut out)?;
        }
        Codec::Lzma2 => {
            let stream = Stream::new_stream_decoder(1 << 30, 0).map_err(Error::other)?;
            liblzma::read::XzDecoder::new_stream(data, stream)
                .take(limit)
                .read_to_end(&mut out)?;
        }
        Codec::Brotli => {
            brotli::Decompressor::new(data, 1 << 16)
                .take(limit)
                .read_to_end(&mut out)?;
        }
        Codec::Auto | Codec::Best => return Err(Error::corrupt("invalid codec")),
    }
    if out.len() != raw_len {
        return Err(Error::corrupt("a block has the wrong size"));
    }
    Ok(out)
}

/// One line of a benchmark: how a codec and level did on the sample.
#[derive(Debug, Clone, Serialize)]
pub struct BenchRow {
    pub codec: &'static str,
    pub level: u8,
    pub compressed: u64,
    /// Compressed size as a share of the original, in percent.
    pub ratio: f64,
    pub compress_mb_s: f64,
    pub decompress_mb_s: f64,
}

/// Measure every codec on `sample`.
pub fn benchmark(sample: &[u8], progress: &crate::Progress) -> Result<Vec<BenchRow>> {
    let runs = [
        (Codec::Zstd, 1),
        (Codec::Zstd, 3),
        (Codec::Zstd, 5),
        (Codec::Brotli, 3),
        (Codec::Lzma2, 4),
        (Codec::Lzma2, 5),
    ];
    progress.set_total(runs.len() as u64);
    let mut rows = Vec::new();
    for (codec, level) in runs {
        progress.check()?;
        progress.set_current(&format!("{} level {level}", codec.name()));
        let p = preset(level);
        let start = Instant::now();
        let packed = encode_with(codec, sample, &p, Group::Normal)?;
        let c_secs = start.elapsed().as_secs_f64().max(1e-9);
        let start = Instant::now();
        decode_block(codec, &packed, sample.len())?;
        let d_secs = start.elapsed().as_secs_f64().max(1e-9);
        let mb = sample.len() as f64 / 1_048_576.0;
        rows.push(BenchRow {
            codec: codec.name(),
            level,
            compressed: packed.len() as u64,
            ratio: packed.len() as f64 * 100.0 / sample.len().max(1) as f64,
            compress_mb_s: mb / c_secs,
            decompress_mb_s: mb / d_secs,
        });
        progress.add(1);
    }
    Ok(rows)
}
