//! How archives and the folders made from them are named. The desktop app and
//! its right-click menu both use this, so the menu shows what will happen.

use std::path::{Path, PathBuf};

/// Whether `path` is a file Kabs can open, judging by its name.
pub fn is_archive(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    path.is_file()
        && [
            ".kabs",
            ".kabs.001",
            ".zip",
            ".7z",
            ".rar",
            ".tar",
            ".gz",
            ".tgz",
            ".xz",
            ".txz",
            ".zst",
            ".bz2",
        ]
        .iter()
        .any(|e| name.ends_with(e))
}

/// `report.tar.gz` -> `report`, `photos.kabs.001` -> `photos`.
pub fn archive_stem(path: &Path) -> String {
    let mut name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    for ext in [
        ".001", ".kabs", ".zip", ".7z", ".rar", ".gz", ".tgz", ".xz", ".txz", ".zst", ".bz2",
        ".tar", ".exe",
    ] {
        // `get` rather than slicing: the cut may fall inside a letter.
        let cut = name.len().saturating_sub(ext.len());
        if cut > 0
            && name
                .get(cut..)
                .is_some_and(|end| end.eq_ignore_ascii_case(ext))
        {
            name.truncate(cut);
        }
    }
    name
}

/// A folder next to the archive, named after it.
pub fn folder_for(archive: &Path) -> PathBuf {
    let folder = archive.with_file_name(archive_stem(archive));
    if folder.is_file() {
        folder.with_file_name(format!("{} files", archive_stem(archive)))
    } else {
        folder
    }
}

/// The name, without extension, for a new archive of `inputs`.
pub fn new_archive_stem(inputs: &[PathBuf]) -> String {
    let stem = match inputs {
        [only] if only.is_dir() => only.file_name(),
        [only] => only.file_stem(),
        [first, ..] => first.parent().and_then(Path::file_name),
        [] => None,
    };
    stem.map_or("Archive".into(), |s| s.to_string_lossy().into_owned())
}

/// Where to put a new archive of `inputs`: beside them, without replacing
/// anything that is already there.
pub fn new_archive_path(inputs: &[PathBuf], extension: &str) -> PathBuf {
    let parent = inputs
        .first()
        .and_then(|p| p.parent())
        .unwrap_or(Path::new("."));
    let stem = new_archive_stem(inputs);
    let mut path = parent.join(format!("{stem}.{extension}"));
    let mut number = 2;
    while path.exists() {
        path = parent.join(format!("{stem} ({number}).{extension}"));
        number += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        for (name, stem) in [
            ("report.tar.gz", "report"),
            ("photos.kabs.001", "photos"),
            ("Setup.ZIP", "Setup"),
            (".zip", ".zip"),
            ("تقرير.7z", "تقرير"),
            ("notes", "notes"),
        ] {
            assert_eq!(archive_stem(Path::new(name)), stem);
        }
    }

    #[test]
    fn new_archives_do_not_replace_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "x").unwrap();
        let inputs = [file];
        assert_eq!(
            new_archive_path(&inputs, "zip"),
            dir.path().join("notes.zip")
        );
        std::fs::write(dir.path().join("notes.zip"), "x").unwrap();
        assert_eq!(
            new_archive_path(&inputs, "zip"),
            dir.path().join("notes (2).zip")
        );
    }
}
