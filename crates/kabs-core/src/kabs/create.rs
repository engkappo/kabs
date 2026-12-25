//! Build an archive: chunk, deduplicate, group into solid blocks, then
//! compress and encrypt the blocks on several threads.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Mutex;

use fastcdc::v2020::StreamCDC;

use super::{block_aad, index_aad, Block, Chunk, Entry, Header, Index, END_MAGIC};
use crate::codec::{encode_block, group_of, preset, Group, Preset};
use crate::crypto::{random, Cipher, KdfParams};
use crate::io_util::{with_suffix, OutputFile};
use crate::job::{CompressOptions, Report};
use crate::paths::{collect, now, Input};
use crate::{Codec, Error, Progress, Result};

/// A block of raw data waiting to be compressed.
struct Raw {
    number: u32,
    group: Group,
    data: Vec<u8>,
}

struct Packed {
    number: u32,
    block: Block,
    stored: Vec<u8>,
}

/// Collects chunks into the current solid block.
struct Packer<'a> {
    dedup: Option<HashMap<[u8; 32], u32>>,
    chunks: Vec<Chunk>,
    buffer: Vec<u8>,
    group: Group,
    number: u32,
    block_size: usize,
    out: SyncSender<Raw>,
    progress: &'a Progress,
    saved: u64,
}

impl Packer<'_> {
    fn flush(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.buffer);
        // A closed channel means a worker failed; its error is reported instead.
        self.out
            .send(Raw {
                number: self.number,
                group: self.group,
                data,
            })
            .map_err(|_| Error::Cancelled)?;
        self.number += 1;
        Ok(())
    }

    fn add(&mut self, data: &[u8]) -> Result<u32> {
        self.progress.check()?;
        let hash = self.dedup.as_ref().map(|_| *blake3::hash(data).as_bytes());
        if let (Some(map), Some(hash)) = (&self.dedup, &hash) {
            if let Some(&id) = map.get(hash) {
                self.saved += data.len() as u64;
                self.progress.add(data.len() as u64);
                return Ok(id);
            }
        }
        if !self.buffer.is_empty() && self.buffer.len() + data.len() > self.block_size {
            self.flush()?;
        }
        let id = u32::try_from(self.chunks.len()).map_err(Error::other)?;
        self.chunks.push(Chunk {
            block: self.number,
            offset: self.buffer.len() as u32,
            len: data.len() as u32,
        });
        self.buffer.extend_from_slice(data);
        if let (Some(map), Some(hash)) = (&mut self.dedup, hash) {
            map.insert(hash, id);
        }
        Ok(id)
    }

    fn add_file(&mut self, input: &Input) -> Result<(u64, Vec<u32>)> {
        let file = File::open(&input.disk)
            .map_err(|e| Error::other(format!("{}: {e}", input.disk.display())))?;
        let mut size = 0;
        let mut ids = Vec::new();
        if input.size <= 16 * 1024 {
            let mut data = Vec::new();
            file.take(1 << 20).read_to_end(&mut data)?;
            if !data.is_empty() {
                size = data.len() as u64;
                ids.push(self.add(&data)?);
            }
        } else {
            // Content-defined boundaries find repeats even after insertions.
            for chunk in StreamCDC::new(file, 16 * 1024, 64 * 1024, 256 * 1024) {
                let chunk = chunk.map_err(Error::other)?;
                size += chunk.data.len() as u64;
                ids.push(self.add(&chunk.data)?);
            }
        }
        Ok((size, ids))
    }
}

struct Settings<'a> {
    codec: Codec,
    preset: Preset,
    cipher: Option<&'a Cipher>,
    id: [u8; 16],
}

fn compress_worker(
    input: &Mutex<Receiver<Raw>>,
    output: SyncSender<Result<Packed>>,
    settings: &Settings<'_>,
    progress: &Progress,
) {
    loop {
        // Hold the lock only while taking the next block.
        let next = match input.lock() {
            Ok(rx) => rx.recv(),
            Err(_) => return,
        };
        let Ok(raw) = next else { return };
        let packed = progress.check().and_then(|()| {
            let hash = *blake3::hash(&raw.data).as_bytes();
            let (codec, mut stored) =
                encode_block(settings.codec, &raw.data, &settings.preset, raw.group)?;
            if let Some(cipher) = settings.cipher {
                stored = cipher.seal(&stored, &block_aad(&settings.id, raw.number))?;
            }
            progress.add(raw.data.len() as u64);
            Ok(Packed {
                number: raw.number,
                block: Block {
                    offset: 0,
                    stored_len: stored.len() as u64,
                    raw_len: raw.data.len() as u32,
                    codec: codec.id(),
                    hash,
                },
                stored,
            })
        });
        if output.send(packed).is_err() {
            return;
        }
    }
}

fn thread_count(requested: usize, preset: &Preset) -> usize {
    let available = std::thread::available_parallelism().map_or(1, |n| n.get());
    let wanted = if requested == 0 {
        available
    } else {
        requested.min(64)
    };
    // LZMA2 needs about eleven times the block size per thread.
    let budget: usize = if cfg!(target_os = "android") {
        384 << 20
    } else {
        3 << 30
    };
    let per_thread = match preset.codec {
        Codec::Lzma2 => preset.block_size * 13,
        _ => preset.block_size * 4,
    };
    wanted.min(budget / per_thread.max(1)).max(1)
}

pub(crate) fn create(
    inputs: &[PathBuf],
    output: &Path,
    options: &CompressOptions,
    progress: &Progress,
) -> Result<Report> {
    let mut warnings = Vec::new();
    let skip = [output.to_path_buf(), with_suffix(output, ".part")];
    let mut files = collect(inputs, &options.exclude, &skip, &mut warnings)?;
    if files.is_empty() {
        return Err(Error::other("there is nothing to compress"));
    }
    // Similar files next to each other compress much better in solid blocks.
    files.sort_by_cached_key(|f| {
        let path = Path::new(&f.name);
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let stem = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
        (!f.is_dir, group_of(&ext), ext, stem, f.name.clone())
    });
    let total: u64 = files.iter().map(|f| f.size).sum();
    progress.set_total(total.saturating_mul(2));

    let level = options.level.min(5);
    let mut settings_preset = preset(level);
    if cfg!(target_os = "android") {
        settings_preset.block_size = settings_preset.block_size.min(16 << 20);
    }
    let kdf = match options.password.as_deref().filter(|p| !p.is_empty()) {
        Some(_) => Some(KdfParams::fresh()?),
        None => None,
    };
    let header = Header { id: random()?, kdf };
    let cipher = match (&header.kdf, &options.password) {
        (Some(k), Some(p)) => Some(Cipher::derive(p, k)?),
        _ => None,
    };
    let settings = Settings {
        codec: options.codec,
        preset: settings_preset,
        cipher: cipher.as_ref(),
        id: header.id,
    };
    let threads = thread_count(options.threads, &settings.preset);

    let mut out = OutputFile::create(output, options.volume_size)?;
    out.write_all(&header.to_bytes())?;

    let (raw_tx, raw_rx) = sync_channel::<Raw>(threads);
    let (packed_tx, packed_rx) = sync_channel::<Result<Packed>>(threads);
    let raw_rx = Mutex::new(raw_rx);
    let mut entries = Vec::with_capacity(files.len());

    let (chunks, blocks, saved) = std::thread::scope(|scope| {
        let settings = &settings;
        let raw_rx = &raw_rx;
        for _ in 0..threads {
            let tx = packed_tx.clone();
            scope.spawn(move || compress_worker(raw_rx, tx, settings, progress));
        }
        drop(packed_tx);

        let out = &mut out;
        let writer = scope.spawn(move || -> Result<Vec<Block>> {
            let mut blocks: Vec<Block> = Vec::new();
            let mut failure = None;
            // Keep draining after an error so that no worker stays blocked.
            for packed in packed_rx {
                if failure.is_some() {
                    continue;
                }
                let written = packed.and_then(|mut p| {
                    p.block.offset = out.written();
                    out.write_all(&p.stored)?;
                    let n = p.number as usize;
                    if blocks.len() <= n {
                        blocks.resize(n + 1, Block::default());
                    }
                    blocks[n] = p.block;
                    Ok(())
                });
                if let Err(e) = written {
                    failure = Some(e);
                    progress.cancel();
                }
            }
            failure.map_or(Ok(blocks), Err)
        });

        let mut packer = Packer {
            dedup: options.dedup.then(HashMap::new),
            chunks: Vec::new(),
            buffer: Vec::new(),
            group: Group::Normal,
            number: 0,
            block_size: settings.preset.block_size,
            out: raw_tx,
            progress,
            saved: 0,
        };
        let packed = (|| -> Result<()> {
            for input in &files {
                progress.check()?;
                let mut entry = Entry {
                    path: input.name.clone(),
                    is_dir: input.is_dir,
                    size: 0,
                    mtime: input.mtime,
                    mode: input.mode,
                    chunks: Vec::new(),
                };
                if !input.is_dir {
                    progress.set_current(&input.name);
                    let ext = Path::new(&input.name)
                        .extension()
                        .map(|e| e.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    let group = group_of(&ext);
                    if group != packer.group || !options.solid {
                        packer.flush()?;
                        packer.group = group;
                    }
                    (entry.size, entry.chunks) = packer.add_file(input)?;
                }
                entries.push(entry);
            }
            packer.flush()
        })();
        let Packer {
            chunks,
            out: sender,
            saved,
            ..
        } = packer;
        // Closing the channel lets the workers, then the writer, finish.
        drop(sender);
        let blocks = writer
            .join()
            .map_err(|_| Error::other("the writer thread crashed"))?;
        // A real write or compression error explains more than "cancelled".
        match (packed, blocks) {
            (_, Err(e)) => Err(e),
            (Err(e), _) => Err(e),
            (Ok(()), Ok(blocks)) => Ok((chunks, blocks, saved)),
        }
    })?;
    progress.check()?;

    let count = entries.iter().filter(|e| !e.is_dir).count() as u64;
    let index = Index {
        entries,
        chunks,
        blocks,
        created: now(),
        comment: options.comment.clone(),
    };
    let raw = postcard::to_stdvec(&index).map_err(Error::other)?;
    let mut stored = zstd::bulk::compress(&raw, 19)?;
    if let Some(cipher) = &cipher {
        stored = cipher.seal(&stored, &index_aad(&header))?;
    }
    let offset = out.written();
    out.write_all(&stored)?;
    out.write_all(&offset.to_le_bytes())?;
    out.write_all(&(stored.len() as u64).to_le_bytes())?;
    out.write_all(&(raw.len() as u64).to_le_bytes())?;
    out.write_all(blake3::hash(&stored).as_bytes())?;
    out.write_all(END_MAGIC)?;
    let size = out.written();
    let first = out.commit()?;

    let mut message = format!("Created {} ({count} files)", first.display());
    if saved > 0 {
        message.push_str(&format!(", {saved} duplicate bytes stored once"));
    }
    Ok(Report {
        message,
        files: count,
        bytes_in: total,
        bytes_out: size,
        warnings,
        output: Some(first),
    })
}
