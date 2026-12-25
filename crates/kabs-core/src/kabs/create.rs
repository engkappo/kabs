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

/// A block waiting for a worker thread.
enum Work {
    /// New data to compress.
    Compress {
        number: u32,
        group: Group,
        data: Vec<u8>,
    },
    /// An already compressed block carried over from the archive being edited.
    Ready {
        number: u32,
        block: Block,
        packed: Vec<u8>,
    },
}

struct Packed {
    number: u32,
    block: Block,
    stored: Vec<u8>,
}

/// Collects chunks into the current solid block.
pub(super) struct Packer<'a> {
    dedup: Option<HashMap<[u8; 32], u32>>,
    chunks: Vec<Chunk>,
    buffer: Vec<u8>,
    group: Group,
    number: u32,
    block_size: usize,
    out: SyncSender<Work>,
    progress: &'a Progress,
    saved: u64,
}

impl Packer<'_> {
    fn send(&mut self, work: Work) -> Result<()> {
        // A closed channel means a worker failed; its error is reported instead.
        self.out.send(work).map_err(|_| Error::Cancelled)?;
        self.number += 1;
        Ok(())
    }

    pub(super) fn flush(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.buffer);
        self.send(Work::Compress {
            number: self.number,
            group: self.group,
            data,
        })
    }

    /// Start a new block when the next data is of a different kind.
    pub(super) fn switch_to(&mut self, group: Group) -> Result<()> {
        if group != self.group {
            self.flush()?;
            self.group = group;
        }
        Ok(())
    }

    /// Carry a whole compressed block over, returning its new number.
    pub(super) fn copy_block(&mut self, block: Block, packed: Vec<u8>) -> Result<u32> {
        self.flush()?;
        let number = self.number;
        self.send(Work::Ready {
            number,
            block,
            packed,
        })?;
        Ok(number)
    }

    /// Record a chunk that lives inside a copied block. Giving its bytes lets
    /// later files with the same content reuse it.
    pub(super) fn keep_chunk(&mut self, chunk: Chunk, data: Option<&[u8]>) -> Result<u32> {
        let id = u32::try_from(self.chunks.len()).map_err(Error::other)?;
        self.chunks.push(chunk);
        if let (Some(map), Some(data)) = (&mut self.dedup, data) {
            map.entry(*blake3::hash(data).as_bytes()).or_insert(id);
        }
        Ok(id)
    }

    pub(super) fn add(&mut self, data: &[u8]) -> Result<u32> {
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

    /// Add one input file or folder and describe it as an entry.
    pub(super) fn add_input(&mut self, input: &Input, solid: bool) -> Result<Entry> {
        self.progress.check()?;
        let mut entry = Entry {
            path: input.name.clone(),
            is_dir: input.is_dir,
            size: 0,
            mtime: input.mtime,
            mode: input.mode,
            chunks: Vec::new(),
        };
        if !input.is_dir {
            self.progress.set_current(&input.name);
            if !solid {
                self.flush()?;
            }
            self.switch_to(group_of_name(&input.name))?;
            (entry.size, entry.chunks) = self.add_file(input)?;
        }
        Ok(entry)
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

pub(super) fn group_of_name(name: &str) -> Group {
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    group_of(&ext)
}

/// Similar files next to each other compress much better in solid blocks.
pub(super) fn sort_for_solid(files: &mut [Input]) {
    files.sort_by_cached_key(|f| {
        let path = Path::new(&f.name);
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let stem = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
        (!f.is_dir, group_of(&ext), ext, stem, f.name.clone())
    });
}

struct Settings<'a> {
    codec: Codec,
    preset: Preset,
    cipher: Option<&'a Cipher>,
    id: [u8; 16],
}

impl Settings<'_> {
    fn finish(&self, work: Work, progress: &Progress) -> Result<Packed> {
        let (number, mut block, mut stored) = match work {
            Work::Compress {
                number,
                group,
                data,
            } => {
                let hash = *blake3::hash(&data).as_bytes();
                let (codec, stored) = encode_block(self.codec, &data, &self.preset, group)?;
                let block = Block {
                    raw_len: data.len() as u32,
                    codec: codec.id(),
                    hash,
                    ..Block::default()
                };
                (number, block, stored)
            }
            Work::Ready {
                number,
                block,
                packed,
            } => (number, block, packed),
        };
        if let Some(cipher) = self.cipher {
            stored = cipher.seal(&stored, &block_aad(&self.id, number))?;
        }
        block.stored_len = stored.len() as u64;
        progress.add(u64::from(block.raw_len));
        Ok(Packed {
            number,
            block,
            stored,
        })
    }
}

fn compress_worker(
    input: &Mutex<Receiver<Work>>,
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
        let Ok(work) = next else { return };
        let packed = progress
            .check()
            .and_then(|()| settings.finish(work, progress));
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

/// Everything needed to write one archive file.
pub(super) struct Plan<'a> {
    pub output: &'a Path,
    pub volume_size: Option<u64>,
    pub header: &'a Header,
    pub cipher: Option<&'a Cipher>,
    pub codec: Codec,
    pub level: u8,
    pub threads: usize,
    pub dedup: bool,
    pub comment: String,
}

pub(super) struct Written {
    /// The archive, or its first volume.
    pub path: PathBuf,
    pub size: u64,
    /// Bytes not stored again because they were duplicates.
    pub saved: u64,
    pub files: u64,
}

/// Write an archive whose contents `fill` feeds to the packer. The output only
/// appears under its real name once everything has succeeded.
pub(super) fn write_archive(
    plan: Plan<'_>,
    progress: &Progress,
    fill: impl FnOnce(&mut Packer<'_>) -> Result<Vec<Entry>>,
) -> Result<Written> {
    let mut settings_preset = preset(plan.level.min(5));
    if cfg!(target_os = "android") {
        settings_preset.block_size = settings_preset.block_size.min(16 << 20);
    }
    let settings = Settings {
        codec: plan.codec,
        preset: settings_preset,
        cipher: plan.cipher,
        id: plan.header.id,
    };
    let threads = thread_count(plan.threads, &settings.preset);

    let mut out = OutputFile::create(plan.output, plan.volume_size)?;
    out.write_all(&plan.header.to_bytes())?;

    let (work_tx, work_rx) = sync_channel::<Work>(threads);
    let (packed_tx, packed_rx) = sync_channel::<Result<Packed>>(threads);
    let work_rx = Mutex::new(work_rx);

    let (entries, chunks, blocks, saved) = std::thread::scope(|scope| {
        let settings = &settings;
        let work_rx = &work_rx;
        for _ in 0..threads {
            let tx = packed_tx.clone();
            scope.spawn(move || compress_worker(work_rx, tx, settings, progress));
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
            dedup: plan.dedup.then(HashMap::new),
            chunks: Vec::new(),
            buffer: Vec::new(),
            group: Group::Normal,
            number: 0,
            block_size: settings.preset.block_size,
            out: work_tx,
            progress,
            saved: 0,
        };
        let entries = fill(&mut packer).and_then(|entries| {
            packer.flush()?;
            Ok(entries)
        });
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
        match (entries, blocks) {
            (_, Err(e)) => Err(e),
            (Err(e), _) => Err(e),
            (Ok(entries), Ok(blocks)) => Ok((entries, chunks, blocks, saved)),
        }
    })?;
    progress.check()?;

    let files = entries.iter().filter(|e| !e.is_dir).count() as u64;
    let index = Index {
        entries,
        chunks,
        blocks,
        created: now(),
        comment: plan.comment,
    };
    let raw = postcard::to_stdvec(&index).map_err(Error::other)?;
    let mut stored = zstd::bulk::compress(&raw, 19)?;
    if let Some(cipher) = plan.cipher {
        stored = cipher.seal(&stored, &index_aad(plan.header))?;
    }
    let offset = out.written();
    out.write_all(&stored)?;
    out.write_all(&offset.to_le_bytes())?;
    out.write_all(&(stored.len() as u64).to_le_bytes())?;
    out.write_all(&(raw.len() as u64).to_le_bytes())?;
    out.write_all(blake3::hash(&stored).as_bytes())?;
    out.write_all(END_MAGIC)?;
    let size = out.written();
    let path = out.commit()?;
    Ok(Written {
        path,
        size,
        saved,
        files,
    })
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
    sort_for_solid(&mut files);
    let total: u64 = files.iter().map(|f| f.size).sum();
    progress.set_total(total.saturating_mul(2));

    let kdf = match options.password.as_deref().filter(|p| !p.is_empty()) {
        Some(_) => Some(KdfParams::fresh()?),
        None => None,
    };
    let header = Header { id: random()?, kdf };
    let cipher = match (&header.kdf, &options.password) {
        (Some(k), Some(p)) => Some(Cipher::derive(p, k)?),
        _ => None,
    };
    let plan = Plan {
        output,
        volume_size: options.volume_size,
        header: &header,
        cipher: cipher.as_ref(),
        codec: options.codec,
        level: options.level,
        threads: options.threads,
        dedup: options.dedup,
        comment: options.comment.clone(),
    };
    let written = write_archive(plan, progress, |packer| {
        files
            .iter()
            .map(|input| packer.add_input(input, options.solid))
            .collect()
    })?;

    let mut message = format!(
        "Created {} ({} files)",
        written.path.display(),
        written.files
    );
    if written.saved > 0 {
        message.push_str(&format!(", {} duplicate bytes stored once", written.saved));
    }
    Ok(Report {
        message,
        files: written.files,
        bytes_in: total,
        bytes_out: written.size,
        warnings,
        output: Some(written.path),
    })
}
