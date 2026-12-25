//! Collecting input files, and turning archive names into safe disk paths.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use globset::{Glob, GlobSet, GlobSetBuilder};

use crate::{Error, Result};

pub(crate) struct Input {
    pub disk: PathBuf,
    /// Name inside the archive, with `/` separators.
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: i64,
    pub mode: u32,
}

pub(crate) fn mtime_of(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .map(|t| match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        })
        .unwrap_or(0)
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn mode_of(meta: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() {
            0o444
        } else {
            0o644
        }
    }
}

fn globs(patterns: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for p in patterns.iter().filter(|p| !p.trim().is_empty()) {
        set.add(Glob::new(p.trim()).map_err(Error::other)?);
    }
    set.build().map_err(Error::other)
}

/// Walk every input. Symbolic links are skipped and reported, never followed.
pub(crate) fn collect(
    inputs: &[PathBuf],
    exclude: &[String],
    skip: &[PathBuf],
    warnings: &mut Vec<String>,
) -> Result<Vec<Input>> {
    let exclude = globs(exclude)?;
    let skip: HashSet<PathBuf> = skip.iter().filter_map(|p| p.canonicalize().ok()).collect();
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for input in inputs {
        let input = input
            .canonicalize()
            .map_err(|e| Error::other(format!("{}: {e}", input.display())))?;
        let parent = input.parent().unwrap_or(&input).to_path_buf();
        let walker = walkdir::WalkDir::new(&input)
            .follow_links(false)
            .into_iter();
        let filtered =
            walker.filter_entry(|e| e.depth() == 0 || !exclude.is_match(Path::new(e.file_name())));
        for entry in filtered {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    warnings.push(format!("skipped: {e}"));
                    continue;
                }
            };
            if entry.path_is_symlink() {
                warnings.push(format!("skipped link: {}", entry.path().display()));
                continue;
            }
            if !skip.is_empty() && entry.path().canonicalize().is_ok_and(|p| skip.contains(&p)) {
                continue;
            }
            let meta = std::fs::symlink_metadata(entry.path())?;
            if !meta.is_dir() && !meta.is_file() {
                continue;
            }
            let relative = entry.path().strip_prefix(&parent).unwrap_or(entry.path());
            let name = relative
                .components()
                .filter_map(|c| match c {
                    std::path::Component::Normal(s) => Some(s.to_string_lossy()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            if name.is_empty() || !seen.insert(name.clone()) {
                if !name.is_empty() && meta.is_file() {
                    warnings.push(format!("skipped duplicate name: {name}"));
                }
                continue;
            }
            found.push(Input {
                disk: entry.path().to_path_buf(),
                name,
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
                mtime: mtime_of(&meta),
                mode: mode_of(&meta),
            });
        }
    }
    Ok(found)
}

fn safe_component(part: &str) -> String {
    let mut s: String = part
        .chars()
        .map(|c| {
            let bad_on_windows = cfg!(windows) && matches!(c, '<' | '>' | '"' | '|' | '?' | '*');
            if c.is_control() || c == ':' || bad_on_windows {
                '_'
            } else {
                c
            }
        })
        .collect();
    if cfg!(windows) {
        while s.ends_with('.') || s.ends_with(' ') {
            s.pop();
        }
        let stem = s
            .split('.')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.ends_with(|c: char| c.is_ascii_digit()));
        if reserved || s.is_empty() {
            s.insert(0, '_');
        }
    }
    s
}

/// Join an archive entry name onto `dest` without ever leaving `dest`.
pub(crate) fn safe_join(dest: &Path, name: &str) -> Result<PathBuf> {
    let mut path = dest.to_path_buf();
    let mut any = false;
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => {
                return Err(Error::corrupt(format!("unsafe path in archive: {name}")));
            }
            p => {
                path.push(safe_component(p));
                any = true;
            }
        }
    }
    if !any {
        return Err(Error::corrupt(format!("empty path in archive: {name:?}")));
    }
    Ok(path)
}

/// `name.txt` -> `name (2).txt`, for the first number that is free.
pub(crate) fn unused_name(path: &Path, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| !taken(p))
        .unwrap_or_else(|| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_leave_the_destination() {
        let dest = Path::new("out");
        assert!(safe_join(dest, "../evil").is_err());
        assert!(safe_join(dest, "a/..\\..\\evil").is_err());
        assert!(safe_join(dest, "").is_err());
        assert_eq!(
            safe_join(dest, "/etc/passwd").unwrap(),
            dest.join("etc").join("passwd")
        );
        assert!(safe_join(dest, "C:\\Windows\\x").unwrap().starts_with(dest));
    }
}
