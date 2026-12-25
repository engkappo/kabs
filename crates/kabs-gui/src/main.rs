//! The Kabs desktop app. The same program is the stub of self-extracting
//! archives: if it finds an archive appended to itself it offers to unpack it.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod browser;
mod compress;
mod lang;
mod task;
mod text;
mod theme;
mod util;
mod widgets;

use std::path::PathBuf;

use app::{App, Start};

fn start_from_args() -> Start {
    if let Ok(exe) = std::env::current_exe() {
        if kabs_core::is_self_extracting(&exe) {
            return Start::SelfExtract(exe);
        }
    }
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let first = args.first().map(|a| a.to_string_lossy().into_owned());
    match first.as_deref() {
        None => Start::Home,
        Some("--compress") => Start::Compress(args[1..].to_vec()),
        Some("--extract-here") => match args.get(1) {
            Some(archive) => Start::ExtractHere(archive.clone()),
            None => Start::Home,
        },
        // "Send to" passes the selected files without any switch.
        _ if args.len() == 1 && is_archive(&args[0]) => Start::Open(args[0].clone()),
        _ => Start::Compress(args),
    }
}

fn is_archive(path: &std::path::Path) -> bool {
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

fn main() -> eframe::Result {
    let start = start_from_args();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Kabs")
            .with_inner_size([940.0, 660.0])
            .with_min_inner_size([700.0, 500.0])
            .with_icon(util::icon())
            .with_drag_and_drop(true),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Kabs",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc, start)))),
    );
    // There is no console to print to, so say why the window never opened.
    if let Err(e) = &result {
        rfd::MessageDialog::new()
            .set_title("Kabs")
            .set_description(format!("Kabs could not open its window.\n\n{e}"))
            .show();
    }
    result
}
