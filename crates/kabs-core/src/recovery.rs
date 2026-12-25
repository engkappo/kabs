//! Reed-Solomon recovery record, appended after an archive.
//!
//! The archive is cut into shards which are dealt round-robin into groups, so
//! a long run of damage is spread thinly over many groups.

use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use reed_solomon_simd::{ReedSolomonDecoder, ReedSolomonEncoder};
use serde::{Deserialize, Serialize};

use crate::io_util::{volumes, OutputFile, Volumes};
use crate::job::Report;
use crate::{Error, Progress, Result};

const HEAD_MAGIC: &[u8; 8] = b"KABSRR1\0";
const FOOT_MAGIC: &[u8; 8] = b"KABSRRF1";
const GROUP_DATA: u64 = 128;
const MAX_HEADER: usize = 1 << 28;

type Digest = [u8; 16];

#[derive(Serialize, Deserialize)]
struct Head {
    protected: u64,
    shard: u32,
    groups: u64,
    /// Data and parity shards per group.
    k: u32,
    p: u32,
    data_hashes: Vec<Digest>,
    parity_hashes: Vec<Digest>,
    /// The size the user asked for. Written after the fields above, so records
    /// without it (from version 0.1.0) still load.
    #[serde(skip)]
    percent: u8,
}

fn digest(data: &[u8]) -> Digest {
    let mut d = [0; 16];
    d.copy_from_slice(&blake3::hash(data).as_bytes()[..16]);
    d
}

impl Head {
    fn data_shards(&self) -> u64 {
        self.protected.div_ceil(u64::from(self.shard))
    }

    fn block(&self) -> Result<Vec<u8>> {
        let mut body = postcard::to_stdvec(self).map_err(Error::other)?;
        if self.percent > 0 {
            body.push(self.percent);
        }
        let mut out = HEAD_MAGIC.to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(blake3::hash(&body).as_bytes());
        Ok(out)
    }

    fn parse(src: &mut Volumes, at: u64) -> Option<(Head, u64)> {
        let start = src.read_at(at, 12).ok()?;
        if &start[..8] != HEAD_MAGIC {
            return None;
        }
        let len = u32::from_le_bytes(start[8..12].try_into().ok()?) as usize;
        if len > MAX_HEADER {
            return None;
        }
        let rest = src.read_at(at + 12, len + 32).ok()?;
        let (body, hash) = rest.split_at(len);
        if blake3::hash(body).as_bytes() != hash {
            return None;
        }
        let (mut head, rest): (Head, &[u8]) = postcard::take_from_bytes(body).ok()?;
        head.percent = rest.first().copied().unwrap_or(0);
        head.sane().then_some((head, (12 + len + 32) as u64))
    }

    fn sane(&self) -> bool {
        let n = || self.data_shards();
        self.protected > 0
            && self.shard >= 64
            && self.shard <= 1 << 22
            && self.shard % 64 == 0
            && self.k >= 1
            && u64::from(self.k) <= GROUP_DATA
            && self.p >= 1
            && self.p <= 1024
            && self.groups >= 1
            && self.groups == n().div_ceil(GROUP_DATA)
            && u64::from(self.k) == n().div_ceil(self.groups)
            && self.data_hashes.len() as u64 == n()
            && self.parity_hashes.len() as u64 == self.groups * u64::from(self.p)
    }

    /// The recovery size to use when the record is made again.
    fn requested_percent(&self) -> u8 {
        if self.percent > 0 {
            return self.percent.min(100);
        }
        // Small archives round up to far more parity than was asked for.
        let actual = (u64::from(self.p) * 100 / u64::from(self.k)).clamp(1, 100) as u8;
        if self.k >= 32 {
            actual
        } else {
            actual.min(10)
        }
    }

    /// Read data shard `number`, padded to full size.
    fn read_data(&self, src: &mut Volumes, number: u64) -> Result<Vec<u8>> {
        let size = u64::from(self.shard);
        let at = number * size;
        let mut buf = vec![0; self.shard as usize];
        let end = self.protected.min(src.len());
        if at < end {
            let want = size.min(end - at) as usize;
            src.seek(SeekFrom::Start(at))?;
            src.read_exact(&mut buf[..want])?;
        }
        Ok(buf)
    }
}

/// Where the protected archive ends, if the file carries a recovery record.
pub(crate) fn protected_length(src: &mut Volumes) -> Result<Option<u64>> {
    Ok(locate(src)?.map(|(head, _)| head.protected))
}

/// The recovery size of an archive, if it carries a record.
pub(crate) fn percent_of(path: &Path) -> Result<Option<u8>> {
    let mut src = Volumes::open(path)?;
    Ok(locate(&mut src)?.map(|(head, _)| head.requested_percent()))
}

/// Find a readable header: the front copy, the back copy, or by scanning.
fn locate(src: &mut Volumes) -> Result<Option<(Head, u64)>> {
    let len = src.len();
    if len >= 24 {
        let foot = src.read_at(len - 24, 24)?;
        if &foot[16..] == FOOT_MAGIC {
            let protected = u64::from_le_bytes(foot[..8].try_into().map_err(Error::other)?);
            let block = u64::from_le_bytes(foot[8..16].try_into().map_err(Error::other)?);
            if let Some(found) = Head::parse(src, protected) {
                return Ok(Some((found.0, protected)));
            }
            if let Some(at) = len.checked_sub(24).and_then(|v| v.checked_sub(block)) {
                if let Some(found) = Head::parse(src, at) {
                    let protected = found.0.protected;
                    return Ok(Some((found.0, protected)));
                }
            }
        }
    }
    const STEP: u64 = 1 << 20;
    let mut at = 0;
    while at + 8 <= len {
        let chunk = src.read_at(at, (STEP + 7).min(len - at) as usize)?;
        for (i, w) in chunk.windows(8).enumerate() {
            if w == HEAD_MAGIC {
                // The front header sits exactly where the protected data ends,
                // which rules out one belonging to an archive stored inside.
                if let Some((head, _)) = Head::parse(src, at + i as u64) {
                    let protected = head.protected;
                    if protected == at + i as u64 {
                        return Ok(Some((head, protected)));
                    }
                }
            }
        }
        at += STEP;
    }
    Ok(None)
}

/// Append a recovery record worth `percent` of the archive to its last file.
pub(crate) fn protect(path: &Path, percent: u8, progress: &Progress) -> Result<Report> {
    if !(1..=100).contains(&percent) {
        return Err(Error::other(
            "the recovery size must be between 1 and 100 percent",
        ));
    }
    let mut src = Volumes::open(path)?;
    if locate(&mut src)?.is_some() {
        return Err(Error::other("this archive already has a recovery record"));
    }
    let files = volumes(path)?;
    let last = files.last().ok_or_else(|| Error::other("no archive"))?;
    let disk_len: u64 = files
        .iter()
        .map(|f| f.metadata().map(|m| m.len()))
        .sum::<std::io::Result<_>>()?;
    let protected = src.len();
    if protected != disk_len || protected == 0 {
        return Err(Error::other(
            "a recovery record cannot be added to this file",
        ));
    }

    let shard = protected
        .div_ceil(8192)
        .next_multiple_of(64)
        .clamp(512, 1 << 18);
    let n = protected.div_ceil(shard);
    let groups = n.div_ceil(GROUP_DATA);
    let k = n.div_ceil(groups);
    let p = (k * u64::from(percent)).div_ceil(100).max(1);
    let mut head = Head {
        protected,
        shard: shard as u32,
        groups,
        k: k as u32,
        p: p as u32,
        data_hashes: vec![[0; 16]; n as usize],
        parity_hashes: Vec::new(),
        percent,
    };

    progress.set_total(protected);
    let mut parity = Vec::new();
    for g in 0..groups {
        progress.check()?;
        let mut encoder = ReedSolomonEncoder::new(k as usize, p as usize, shard as usize)
            .map_err(Error::other)?;
        for j in 0..k {
            let number = g + j * groups;
            let data = if number < n {
                let data = head.read_data(&mut src, number)?;
                head.data_hashes[number as usize] = digest(&data);
                progress.add(shard.min(protected - number * shard));
                data
            } else {
                vec![0; shard as usize]
            };
            encoder.add_original_shard(&data).map_err(Error::other)?;
        }
        let result = encoder.encode().map_err(Error::other)?;
        for shard_data in result.recovery_iter() {
            head.parity_hashes.push(digest(shard_data));
            parity.extend_from_slice(shard_data);
        }
    }
    drop(src);

    let block = head.block()?;
    let last_len = last.metadata()?.len();
    let mut file = OpenOptions::new().append(true).open(last)?;
    let written = (|| -> std::io::Result<()> {
        file.write_all(&block)?;
        file.write_all(&parity)?;
        file.write_all(&block)?;
        file.write_all(&protected.to_le_bytes())?;
        file.write_all(&(block.len() as u64).to_le_bytes())?;
        file.write_all(FOOT_MAGIC)?;
        file.flush()
    })();
    if let Err(e) = written {
        // Leave the archive as it was.
        let _ = file.set_len(last_len);
        return Err(e.into());
    }
    let added = (block.len() * 2 + parity.len() + 24) as u64;
    Ok(Report {
        message: format!("Added a {percent}% recovery record"),
        bytes_in: protected,
        bytes_out: protected + added,
        output: Some(path.to_path_buf()),
        ..Report::default()
    })
}

/// Rebuild a damaged archive into `output`.
pub(crate) fn repair(path: &Path, output: &Path, progress: &Progress) -> Result<Report> {
    if path == output {
        return Err(Error::other("write the repaired archive to a new file"));
    }
    let mut src = Volumes::open(path)?;
    let (head, at) =
        locate(&mut src)?.ok_or_else(|| Error::corrupt("there is no usable recovery record"))?;
    debug_assert_eq!(at, head.protected);
    let block_len = head.block()?.len() as u64;
    let shard = u64::from(head.shard);
    let (k, p) = (u64::from(head.k), u64::from(head.p));
    let n = head.data_shards();
    let parity_start = head.protected + block_len;

    let mut out = OutputFile::create(output, None)?;
    // Shards are rebuilt group by group, so they land out of order.
    let mut fixed: Vec<(u64, Vec<u8>)> = Vec::new();
    progress.set_total(head.protected * 2);
    let mut repaired = 0;
    for g in 0..head.groups {
        progress.check()?;
        let mut decoder = ReedSolomonDecoder::new(k as usize, p as usize, head.shard as usize)
            .map_err(Error::other)?;
        let mut missing = Vec::new();
        for j in 0..k {
            let number = g + j * head.groups;
            if number >= n {
                decoder
                    .add_original_shard(j as usize, vec![0; head.shard as usize])
                    .map_err(Error::other)?;
                continue;
            }
            let data = head.read_data(&mut src, number)?;
            if digest(&data) == head.data_hashes[number as usize] {
                decoder
                    .add_original_shard(j as usize, &data)
                    .map_err(Error::other)?;
            } else {
                missing.push(j);
            }
            progress.add(shard.min(head.protected - number * shard));
        }
        if missing.is_empty() {
            continue;
        }
        let mut available = 0;
        for i in 0..p {
            let number = g * p + i;
            let Ok(data) = src.read_at(parity_start + number * shard, head.shard as usize) else {
                continue;
            };
            if digest(&data) == head.parity_hashes[number as usize] {
                decoder
                    .add_recovery_shard(i as usize, &data)
                    .map_err(Error::other)?;
                available += 1;
            }
        }
        if available < missing.len() {
            return Err(Error::corrupt(
                "too much damage: the recovery record cannot rebuild this archive",
            ));
        }
        let result = decoder.decode().map_err(Error::other)?;
        for (j, data) in result.restored_original_iter() {
            let number = g + j as u64 * head.groups;
            if digest(data) != head.data_hashes[number as usize] {
                return Err(Error::corrupt("rebuilt data failed its checksum"));
            }
            fixed.push((number, data.to_vec()));
            repaired += 1;
        }
    }

    fixed.sort_unstable_by_key(|(number, _)| *number);
    let mut fixed = fixed.into_iter().peekable();
    for number in 0..n {
        progress.check()?;
        let len = shard.min(head.protected - number * shard);
        let data = match fixed.next_if(|(f, _)| *f == number) {
            Some((_, data)) => data,
            None => head.read_data(&mut src, number)?,
        };
        out.write_all(&data[..len as usize])?;
        progress.add(len);
    }
    out.commit()?;

    protect(output, head.requested_percent(), &Progress::new())?;
    Ok(Report {
        message: if repaired == 0 {
            "No damaged data was found; wrote a clean copy".to_string()
        } else {
            format!("Repaired {repaired} damaged pieces")
        },
        bytes_out: head.protected,
        output: Some(output.to_path_buf()),
        ..Report::default()
    })
}
