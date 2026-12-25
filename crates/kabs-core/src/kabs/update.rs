//! Add and delete files inside an existing archive.
//!
//! Blocks whose contents all survive are carried over as they are. Only blocks
//! that lose some of their data, and the new files, are compressed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::create::{group_of_name, sort_for_solid, write_archive, Plan};
use super::extract::selected;
use super::{Archive, Chunk, Entry};
use crate::io_util::{sfx_window, volumes, with_suffix, Volumes};
use crate::job::Report;
use crate::paths::{collect, Input};
use crate::{recovery, Codec, Error, Progress, Result};

/// The folder inside an archive that new files go into, without slashes.
pub(crate) fn folder_in_archive(into: &str) -> Result<String> {
    let parts: Vec<&str> = into
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(Error::other("the folder inside the archive is not valid"));
    }
    Ok(parts.join("/"))
}

/// Gather the files to add and name them as they will appear in the archive.
pub(crate) fn inputs_for(
    add: &[PathBuf],
    into: &str,
    archive: &Path,
    warnings: &mut Vec<String>,
) -> Result<Vec<Input>> {
    let into = folder_in_archive(into)?;
    let mut skip = volumes(archive)?;
    skip.push(archive.to_path_buf());
    skip.push(with_suffix(archive, ".part"));
    let mut files = collect(add, &[], &skip, warnings)?;
    if !into.is_empty() {
        for file in &mut files {
            file.name = format!("{into}/{}", file.name);
        }
    }
    Ok(files)
}

/// Which old entries stay: not deleted, and not replaced by a new one.
pub(crate) fn survivors<'a>(
    old: impl Iterator<Item = (&'a str, bool)>,
    new: &[Input],
    remove: &[String],
) -> Result<Vec<bool>> {
    let added: HashMap<&str, bool> = new.iter().map(|f| (f.name.as_str(), f.is_dir)).collect();
    // Every folder that the new names pass through.
    let parents: HashSet<&str> = new
        .iter()
        .flat_map(|f| f.name.match_indices('/').map(|(i, _)| &f.name[..i]))
        .collect();
    old.map(|(path, is_dir)| {
        if !remove.is_empty() && selected(path, remove) {
            return Ok(false);
        }
        let clash = || {
            Error::other(format!(
                "cannot add: \"{path}\" is a file in one place and a folder in the other"
            ))
        };
        let below_a_new_file = path
            .match_indices('/')
            .any(|(i, _)| added.get(&path[..i]) == Some(&false));
        if below_a_new_file || (!is_dir && parents.contains(path)) {
            return Err(clash());
        }
        match added.get(path) {
            Some(&new_is_dir) if new_is_dir != is_dir => Err(clash()),
            Some(_) => Ok(false),
            None => Ok(true),
        }
    })
    .collect()
}

pub(crate) struct Changes<'a> {
    pub add: &'a [PathBuf],
    /// Folder inside the archive for the new files.
    pub into: &'a str,
    /// Entry names to delete; a folder takes its contents with it.
    pub remove: &'a [String],
    pub password: Option<&'a str>,
    pub level: u8,
}

pub(crate) fn update(path: &Path, changes: Changes<'_>, progress: &Progress) -> Result<Report> {
    if sfx_window(path).ok().flatten().is_some() {
        return Err(Error::other(
            "a self-extracting program cannot be edited; edit the .kabs archive instead",
        ));
    }
    // The first volume tells the split size; `name.kabs` is what to rewrite.
    let parts = volumes(path)?;
    let split = parts[0].extension().is_some_and(|e| e == "001");
    let base = if split {
        parts[0].with_extension("")
    } else {
        path.to_path_buf()
    };
    // A split archive with a single volume never reached its size limit, which
    // is not recorded, so it stays in one numbered file.
    let volume_size = match (split, parts.len()) {
        (false, _) => None,
        (true, 1) => Some(u64::MAX),
        (true, _) => Some(parts[0].metadata()?.len()),
    };

    let archive = Archive::open(path, changes.password)?;
    let index = &archive.index;
    let percent = recovery::percent_of(path)?;

    let mut warnings = Vec::new();
    let mut new = if changes.add.is_empty() {
        Vec::new()
    } else {
        inputs_for(changes.add, changes.into, path, &mut warnings)?
    };
    sort_for_solid(&mut new);
    let keep = survivors(
        index.entries.iter().map(|e| (e.path.as_str(), e.is_dir)),
        &new,
        changes.remove,
    )?;
    let kept: Vec<&Entry> = index
        .entries
        .iter()
        .zip(&keep)
        .filter_map(|(e, &k)| k.then_some(e))
        .collect();
    let removed = index.entries.iter().filter(|e| !e.is_dir).count()
        - kept.iter().filter(|e| !e.is_dir).count();
    if new.is_empty() && kept.len() == index.entries.len() {
        return Err(Error::other("there is nothing to change"));
    }

    // Which chunks are still wanted, and what kind of file each belongs to.
    let mut wanted = HashMap::new();
    for entry in &kept {
        for &id in &entry.chunks {
            wanted
                .entry(id)
                .or_insert_with(|| group_of_name(&entry.path));
        }
    }
    let mut in_block: Vec<Vec<u32>> = vec![Vec::new(); index.blocks.len()];
    for (id, chunk) in index.chunks.iter().enumerate() {
        in_block[chunk.block as usize].push(id as u32);
    }
    let (mut whole, mut partial) = (Vec::new(), Vec::new());
    for (number, ids) in in_block.iter().enumerate() {
        let used = ids.iter().filter(|id| wanted.contains_key(id)).count();
        if used == 0 {
            continue;
        }
        if used == ids.len() {
            whole.push(number as u32);
        } else {
            partial.push(number as u32);
        }
    }

    let new_bytes: u64 = new.iter().map(|f| f.size).sum();
    let raw_of = |blocks: &[u32]| -> u64 {
        blocks
            .iter()
            .map(|&b| u64::from(index.blocks[b as usize].raw_len))
            .sum()
    };
    progress.set_total(raw_of(&whole) + raw_of(&partial) * 2 + new_bytes * 2);

    let level = changes.level.min(5);
    let plan = Plan {
        output: &base,
        volume_size,
        header: &archive.header,
        cipher: archive.cipher.as_ref(),
        codec: Codec::Auto,
        level,
        threads: 0,
        dedup: true,
        comment: index.comment.clone(),
    };
    // Comparing new data with old needs the old blocks unpacked.
    let compare = new_bytes > 0;
    let written = write_archive(plan, progress, |packer| {
        // Dropped when this closure ends, before the old file is replaced.
        let mut src = Volumes::open(path)?;
        let mut moved: HashMap<u32, u32> = HashMap::new();

        for &number in &whole {
            progress.check()?;
            let data = if compare {
                Some(archive.read_block(&mut src, number)?)
            } else {
                None
            };
            let packed = archive.read_packed(&mut src, number)?;
            let block = packer.copy_block(index.blocks[number as usize], packed)?;
            for &id in &in_block[number as usize] {
                let old = index.chunks[id as usize];
                let bytes = data
                    .as_deref()
                    .map(|d| &d[old.offset as usize..(old.offset + old.len) as usize]);
                let new_id = packer.keep_chunk(Chunk { block, ..old }, bytes)?;
                moved.insert(id, new_id);
            }
        }
        for &number in &partial {
            progress.check()?;
            let data = archive.read_block(&mut src, number)?;
            progress.add(data.len() as u64);
            for &id in &in_block[number as usize] {
                let Some(&group) = wanted.get(&id) else {
                    continue;
                };
                let old = index.chunks[id as usize];
                packer.switch_to(group)?;
                let bytes = &data[old.offset as usize..(old.offset + old.len) as usize];
                let new_id = packer.add(bytes)?;
                moved.insert(id, new_id);
            }
        }

        let mut entries = Vec::with_capacity(kept.len() + new.len());
        for entry in &kept {
            let chunks = entry
                .chunks
                .iter()
                .map(|id| {
                    moved
                        .get(id)
                        .copied()
                        .ok_or_else(|| Error::corrupt("a chunk went missing"))
                })
                .collect::<Result<_>>()?;
            entries.push(Entry {
                path: entry.path.clone(),
                chunks,
                ..**entry
            });
        }
        for input in &new {
            entries.push(packer.add_input(input, true)?);
        }
        Ok(entries)
    })?;

    if let Some(percent) = percent {
        progress.set_current("adding recovery record");
        recovery::protect(&written.path, percent, progress)?;
    }
    let added = new.iter().filter(|f| !f.is_dir).count();
    let mut size = 0;
    for part in volumes(&written.path)? {
        size += part.metadata()?.len();
    }
    Ok(Report {
        message: format!(
            "Updated {}: {added} files added, {removed} removed or replaced",
            base.file_name().unwrap_or_default().to_string_lossy()
        ),
        files: written.files,
        bytes_in: new_bytes,
        bytes_out: size,
        warnings,
        output: Some(written.path),
    })
}
