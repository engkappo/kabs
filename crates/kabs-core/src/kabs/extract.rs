//! Extract and test. Each solid block is decompressed exactly once, on
//! whichever thread is free, and its pieces are written into their files.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::Archive;
use crate::io_util::{with_suffix, Volumes};
use crate::job::Report;
use crate::paths::{safe_join, unused_name};
use crate::{Progress, Result};

fn system_time(seconds: i64) -> SystemTime {
    let offset = Duration::from_secs(seconds.unsigned_abs());
    let time = if seconds < 0 {
        UNIX_EPOCH.checked_sub(offset)
    } else {
        UNIX_EPOCH.checked_add(offset)
    };
    time.unwrap_or(UNIX_EPOCH)
}

/// What to do when a file already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Overwrite {
    #[default]
    Rename,
    Replace,
    Skip,
}

/// Is `name` one of the selected entries, or inside a selected folder?
pub(crate) fn selected(name: &str, selection: &[String]) -> bool {
    selection.is_empty()
        || selection.iter().any(|s| {
            let s = s.trim_end_matches('/');
            name == s
                || name
                    .strip_prefix(s)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
}

/// Decides where each extracted file goes, according to the overwrite rule.
pub(crate) struct Targets {
    overwrite: Overwrite,
    used: HashSet<String>,
}

impl Targets {
    pub fn new(overwrite: Overwrite) -> Self {
        Self {
            overwrite,
            used: HashSet::new(),
        }
    }

    /// `None` means the file is to be left alone.
    pub fn file(&mut self, mut path: PathBuf) -> Option<PathBuf> {
        // Windows and Android storage ignore case, so compare that way.
        let key = |p: &Path| p.to_string_lossy().to_lowercase();
        let clash = self.used.contains(&key(&path));
        if clash || path.exists() {
            match self.overwrite {
                Overwrite::Skip => return None,
                Overwrite::Replace if !clash && !path.is_dir() => {}
                _ => {
                    path = unused_name(&path, &|p| p.exists() || self.used.contains(&key(p)));
                }
            }
        }
        self.used.insert(key(&path));
        Some(path)
    }
}

struct OutFile {
    temp: PathBuf,
    target: PathBuf,
    mtime: i64,
    #[cfg_attr(not(unix), allow(dead_code))]
    mode: u32,
}

/// Part of a block that belongs at some position in one output file.
struct Piece {
    file: usize,
    at: u64,
    start: u32,
    len: u32,
}

/// Decompress the listed blocks on all cores, handing each to `use_block`.
fn for_each_block(
    archive: &Archive,
    path: &Path,
    blocks: &[u32],
    progress: &Progress,
    use_block: &(dyn Fn(u32, &[u8]) -> Result<()> + Sync),
) -> Result<()> {
    let limit = if cfg!(target_os = "android") { 2 } else { 8 };
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(limit)
        .min(blocks.len().max(1));
    let next = AtomicUsize::new(0);
    let failure = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let run = || -> Result<()> {
                    let mut src = Volumes::open(path)?;
                    while let Some(&number) = blocks.get(next.fetch_add(1, Ordering::Relaxed)) {
                        progress.check()?;
                        if failure.lock().is_ok_and(|f| f.is_some()) {
                            break;
                        }
                        let data = archive.read_block(&mut src, number)?;
                        use_block(number, &data)?;
                    }
                    Ok(())
                };
                if let Err(e) = run() {
                    if let Ok(mut f) = failure.lock() {
                        f.get_or_insert(e);
                    }
                }
            });
        }
    });
    match failure.into_inner() {
        Ok(Some(e)) => Err(e),
        _ => Ok(()),
    }
}

pub(crate) fn extract(
    path: &Path,
    dest: &Path,
    selection: &[String],
    password: Option<&str>,
    overwrite: Overwrite,
    progress: &Progress,
) -> Result<Report> {
    let archive = Archive::open(path, password)?;
    let index = &archive.index;
    fs::create_dir_all(dest)?;

    let mut targets = Targets::new(overwrite);
    let mut files: Vec<OutFile> = Vec::new();
    let mut plan: BTreeMap<u32, Vec<Piece>> = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut total = 0;

    let result = (|| -> Result<()> {
        for entry in index
            .entries
            .iter()
            .filter(|e| selected(&e.path, selection))
        {
            progress.check()?;
            let target = safe_join(dest, &entry.path)?;
            if entry.is_dir {
                fs::create_dir_all(&target)?;
                continue;
            }
            let Some(target) = targets.file(target) else {
                warnings.push(format!("kept existing file: {}", entry.path));
                continue;
            };
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            // Write beside the target so a failure never damages what exists.
            let temp = with_suffix(&target, ".kabs-part");
            File::create(&temp)?;
            let number = files.len();
            files.push(OutFile {
                temp,
                target,
                mtime: entry.mtime,
                mode: entry.mode,
            });
            let mut at = 0;
            for &id in &entry.chunks {
                let c = index.chunks[id as usize];
                plan.entry(c.block).or_default().push(Piece {
                    file: number,
                    at,
                    start: c.offset,
                    len: c.len,
                });
                at += u64::from(c.len);
            }
            total += entry.size;
        }
        progress.set_total(total);

        let blocks: Vec<u32> = plan.keys().copied().collect();
        for_each_block(&archive, path, &blocks, progress, &|number, data| {
            let mut open: Option<(usize, File)> = None;
            for piece in &plan[&number] {
                if open.as_ref().is_none_or(|(f, _)| *f != piece.file) {
                    let temp = &files[piece.file].temp;
                    progress.set_current(&files[piece.file].target.to_string_lossy());
                    open = Some((piece.file, OpenOptions::new().write(true).open(temp)?));
                }
                if let Some((_, out)) = &mut open {
                    out.seek(SeekFrom::Start(piece.at))?;
                    out.write_all(&data[piece.start as usize..(piece.start + piece.len) as usize])?;
                }
                progress.add(u64::from(piece.len));
            }
            Ok(())
        })?;

        for f in &files {
            let out = OpenOptions::new().write(true).open(&f.temp)?;
            let _ = out.set_modified(system_time(f.mtime));
            drop(out);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&f.temp, fs::Permissions::from_mode(f.mode & 0o777));
            }
            if f.target.is_file() {
                fs::remove_file(&f.target)?;
            }
            fs::rename(&f.temp, &f.target)?;
        }
        Ok(())
    })();

    if result.is_err() {
        for f in &files {
            let _ = fs::remove_file(&f.temp);
        }
    }
    result?;
    Ok(Report {
        message: format!("Extracted {} files to {}", files.len(), dest.display()),
        files: files.len() as u64,
        bytes_in: 0,
        bytes_out: total,
        warnings,
        output: Some(dest.to_path_buf()),
    })
}

/// Read every block and check it against its checksum, writing nothing.
pub(crate) fn test(path: &Path, password: Option<&str>, progress: &Progress) -> Result<Report> {
    let archive = Archive::open(path, password)?;
    let index = &archive.index;
    let total: u64 = index.blocks.iter().map(|b| u64::from(b.raw_len)).sum();
    progress.set_total(total);
    let blocks: Vec<u32> = (0..index.blocks.len() as u32).collect();
    for_each_block(&archive, path, &blocks, progress, &|_, data| {
        progress.add(data.len() as u64);
        Ok(())
    })?;
    let files = index.entries.iter().filter(|e| !e.is_dir).count() as u64;
    Ok(Report {
        message: format!(
            "No errors: {files} files in {} blocks are intact",
            blocks.len()
        ),
        files,
        bytes_in: total,
        ..Report::default()
    })
}
