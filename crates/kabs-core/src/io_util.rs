//! Readers and writers that hide split volumes and self-extracting wrappers.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::{Error, Result};

pub(crate) const SFX_MAGIC: &[u8; 8] = b"KABSSFX1";

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn volume_path(base: &Path, n: u32) -> PathBuf {
    with_suffix(base, &format!(".{n:03}"))
}

/// The files that make up an archive, in order.
pub(crate) fn volumes(path: &Path) -> Result<Vec<PathBuf>> {
    let base = if path.extension().is_some_and(|e| e == "001") {
        path.with_extension("")
    } else if !path.exists() && volume_path(path, 1).exists() {
        path.to_path_buf()
    } else {
        return Ok(vec![path.to_path_buf()]);
    };
    let found: Vec<PathBuf> = (1..)
        .map(|n| volume_path(&base, n))
        .take_while(|p| p.exists())
        .collect();
    if found.is_empty() {
        return Err(Error::other(format!("{} was not found", path.display())));
    }
    Ok(found)
}

/// For a self-extracting executable, the (start, length) of the archive inside.
pub(crate) fn sfx_window(path: &Path) -> Result<Option<(u64, u64)>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len < 16 {
        return Ok(None);
    }
    let mut tail = [0u8; 16];
    file.seek(SeekFrom::Start(len - 16))?;
    file.read_exact(&mut tail)?;
    if &tail[8..] != SFX_MAGIC {
        return Ok(None);
    }
    let mut size = [0u8; 8];
    size.copy_from_slice(&tail[..8]);
    let size = u64::from_le_bytes(size);
    Ok((size <= len - 16).then(|| (len - 16 - size, size)))
}

/// Several files read as one continuous, seekable stream.
pub(crate) struct Volumes {
    parts: Vec<(File, u64)>,
    start: u64,
    len: u64,
    pos: u64,
}

impl Volumes {
    pub fn open(path: &Path) -> Result<Self> {
        let mut parts = Vec::new();
        let mut total = 0;
        for p in volumes(path)? {
            let file = File::open(&p)?;
            let len = file.metadata()?.len();
            total += len;
            parts.push((file, len));
        }
        let (start, len) = match parts.len() {
            1 => sfx_window(path)?.unwrap_or((0, total)),
            _ => (0, total),
        };
        Ok(Self {
            parts,
            start,
            len,
            pos: 0,
        })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        if offset
            .checked_add(len as u64)
            .is_none_or(|end| end > self.len)
        {
            return Err(Error::corrupt("data is cut off"));
        }
        let mut buf = vec![0; len];
        self.seek(SeekFrom::Start(offset))?;
        self.read_exact(&mut buf)?;
        Ok(buf)
    }
}

impl Read for Volumes {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let mut offset = self.start + self.pos;
        let remaining = self.len - self.pos;
        for (file, len) in &mut self.parts {
            if offset >= *len {
                offset -= *len;
                continue;
            }
            let n = (buf.len() as u64).min(*len - offset).min(remaining) as usize;
            file.seek(SeekFrom::Start(offset))?;
            let got = file.read(&mut buf[..n])?;
            self.pos += got as u64;
            return Ok(got);
        }
        Ok(0)
    }
}

impl Seek for Volumes {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = target.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

/// Writes to `.part` files and only gives them their real names on success.
pub(crate) struct OutputFile {
    base: PathBuf,
    volume_size: Option<u64>,
    file: Option<File>,
    in_volume: u64,
    written: u64,
    parts: Vec<(PathBuf, PathBuf)>,
}

impl OutputFile {
    pub fn create(base: &Path, volume_size: Option<u64>) -> Result<Self> {
        if let Some(parent) = base.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut out = Self {
            base: base.to_path_buf(),
            volume_size: volume_size.filter(|&v| v > 0),
            file: None,
            in_volume: 0,
            written: 0,
            parts: Vec::new(),
        };
        out.next_volume()?;
        Ok(out)
    }

    fn next_volume(&mut self) -> io::Result<()> {
        let n = self.parts.len() as u32 + 1;
        if n > 999 {
            return Err(io::Error::other(
                "more than 999 volumes; use a larger volume size",
            ));
        }
        let name = match self.volume_size {
            Some(_) => volume_path(&self.base, n),
            None => self.base.clone(),
        };
        let part = with_suffix(&name, ".part");
        self.file = Some(File::create(&part)?);
        self.parts.push((part, name));
        self.in_volume = 0;
        Ok(())
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    /// Give the finished files their final names and return the first one.
    pub fn commit(mut self) -> Result<PathBuf> {
        if let Some(mut f) = self.file.take() {
            f.flush()?;
        }
        let first = self.parts[0].1.clone();
        let parts = std::mem::take(&mut self.parts);
        let count = parts.len() as u32;
        for (part, name) in parts {
            // Renaming over an existing file replaces it in one step, so an
            // edited archive is never missing.
            fs::rename(part, name)?;
        }
        // A shorter rewrite must not leave old volumes that would be read back.
        if self.volume_size.is_some() {
            let mut n = count + 1;
            while volume_path(&self.base, n).exists() {
                fs::remove_file(volume_path(&self.base, n))?;
                n += 1;
            }
        }
        Ok(first)
    }
}

impl Write for OutputFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.volume_size.is_some_and(|v| self.in_volume >= v) {
            self.next_volume()?;
        }
        let room = self.volume_size.map_or(u64::MAX, |v| v - self.in_volume);
        let n = (buf.len() as u64).min(room) as usize;
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("output is closed"))?;
        file.write_all(&buf[..n])?;
        self.in_volume += n as u64;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), Write::flush)
    }
}

impl Drop for OutputFile {
    fn drop(&mut self) {
        // Anything still listed was never committed.
        self.file = None;
        for (part, _) in &self.parts {
            let _ = fs::remove_file(part);
        }
    }
}
