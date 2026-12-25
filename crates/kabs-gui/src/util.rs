use std::path::{Path, PathBuf};

pub fn size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    if unit == "B" {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {unit}")
    }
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
        if name.len() > ext.len() && name.to_lowercase().ends_with(ext) {
            name.truncate(name.len() - ext.len());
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

/// Show a folder, or a file's folder, in the system file manager.
pub fn reveal(path: &Path) {
    let folder = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(folder).spawn();
}

/// A small drawn icon: a box pressed between two bars.
pub fn icon() -> eframe::egui::IconData {
    const N: u32 = 64;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let inside = |x0, y0, x1, y1| x >= x0 && x < x1 && y >= y0 && y < y1;
            let bars = inside(8, 6, 56, 14) || inside(8, 50, 56, 58);
            let pixel = if bars || inside(29, 20, 35, 44) {
                [242, 169, 59, 255]
            } else if inside(14, 18, 50, 46) {
                [37, 99, 108, 255]
            } else {
                [0, 0, 0, 0]
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    eframe::egui::IconData {
        rgba,
        width: N,
        height: N,
    }
}
