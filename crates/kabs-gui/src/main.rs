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
use kabs_core::names::is_archive;
use kabs_core::Format;

fn start_from_args() -> Start {
    if let Ok(exe) = std::env::current_exe() {
        if kabs_core::is_self_extracting(&exe) {
            return Start::SelfExtract(exe);
        }
    }
    start_for(std::env::args_os().skip(1).map(PathBuf::from).collect())
}

/// What the command line asks for. The switches are the right-click menu's.
fn start_for(mut args: Vec<PathBuf>) -> Start {
    let Some(first) = args.first() else {
        return Start::Home;
    };
    let switch = first.to_string_lossy().into_owned();
    // A selection too long for a command line arrives in a file.
    if switch == "--args-file" {
        let list = args.get(1).and_then(|file| {
            let text = std::fs::read_to_string(file).ok()?;
            let _ = std::fs::remove_file(file);
            Some(text.lines().map(PathBuf::from).collect::<Vec<_>>())
        });
        return match list {
            Some(list) if list.first().is_some_and(|a| a.as_os_str() != "--args-file") => {
                start_for(list)
            }
            _ => Start::Home,
        };
    }
    if !switch.starts_with("--") {
        // "Send to" passes the selected files without any switch.
        return if args.len() == 1 && is_archive(&args[0]) {
            Start::Open(args.remove(0))
        } else {
            Start::Compress(args)
        };
    }
    args.remove(0);
    let format = if switch == "--add" && !args.is_empty() {
        Some(args.remove(0).to_string_lossy().into_owned())
    } else {
        None
    };
    if args.is_empty() {
        return Start::Home;
    }
    match switch.as_str() {
        "--open" => Start::Open(args.remove(0)),
        "--compress" => Start::Compress(args),
        "--add" => match format.as_deref() {
            Some("zip") => Start::Add(args, Format::Zip),
            _ => Start::Add(args, Format::Kabs),
        },
        "--extract" => Start::Extract(args),
        "--extract-here" => Start::ExtractHere(args),
        "--extract-each" => Start::ExtractEach(args),
        _ => Start::Home,
    }
}

fn main() -> eframe::Result {
    let start = start_from_args();
    // A job from the right-click menu only needs room for its progress.
    let (size, smallest) = if start.runs_at_once() {
        ([520.0, 300.0], [420.0, 240.0])
    } else {
        ([940.0, 660.0], [700.0, 500.0])
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Kabs")
            .with_inner_size(size)
            .with_min_inner_size(smallest)
            .with_icon(util::icon())
            .with_drag_and_drop(true),
        centered: true,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn start(args: &[&str]) -> Start {
        start_for(args.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn switches_of_the_menu() {
        assert!(matches!(start(&[]), Start::Home));
        assert!(matches!(start(&["--open", "a.zip"]), Start::Open(_)));
        assert!(matches!(start(&["--extract", "a.zip"]), Start::Extract(a) if a.len() == 1));
        assert!(
            matches!(start(&["--extract-here", "a.zip", "b.7z"]), Start::ExtractHere(a) if a.len() == 2)
        );
        assert!(matches!(
            start(&["--extract-each", "a.zip"]),
            Start::ExtractEach(_)
        ));
        assert!(matches!(
            start(&["--add", "zip", "notes.txt"]),
            Start::Add(a, Format::Zip) if a.len() == 1
        ));
        assert!(matches!(start(&["--add", "kabs"]), Start::Home));
        assert!(matches!(start(&["notes.txt"]), Start::Compress(_)));
    }

    #[test]
    fn a_long_selection_comes_in_a_file() {
        let list = std::env::temp_dir().join(format!("kabs-test-{}.txt", std::process::id()));
        std::fs::write(&list, "--compress\none\ntwo").unwrap();
        let started = start_for(vec!["--args-file".into(), list.clone()]);
        assert!(matches!(started, Start::Compress(a) if a.len() == 2));
        assert!(!list.exists(), "the list is used once");
    }
}
