//! What the submenu offers for a selection, apart from any Windows details.

use std::path::{Path, PathBuf};

use crate::names;

#[derive(Debug, PartialEq, Eq)]
pub enum Item {
    Separator,
    Command {
        label: String,
        /// Switches for kabs-gui, to be followed by the selected paths.
        switches: &'static [&'static str],
    },
}

fn command(label: impl Into<String>, switches: &'static [&'static str]) -> Item {
    Item::Command {
        label: label.into(),
        switches,
    }
}

/// A file name made fit for a menu: not too long, and with `&` shown as itself
/// rather than underlining the next letter.
fn shown(name: &str) -> String {
    const LONGEST: usize = 40;
    let letters: Vec<char> = name.chars().collect();
    let short = if letters.len() > LONGEST {
        let head: String = letters[..LONGEST - 15].iter().collect();
        let tail: String = letters[letters.len() - 14..].iter().collect();
        format!("{head}…{tail}")
    } else {
        name.to_string()
    };
    short.replace('&', "&&")
}

/// Keeps a left-to-right name from being scrambled inside Arabic text.
fn quoted(name: &str, arabic: bool) -> String {
    if arabic {
        format!("\u{2068}{}\u{2069}", shown(name))
    } else {
        shown(name)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn items(paths: &[PathBuf], arabic: bool) -> Vec<Item> {
    let t = |en: &str, ar: &str| if arabic { ar } else { en }.to_string();
    if paths.is_empty() {
        return Vec::new();
    }
    let add = command(
        t("Add to archive...", "إضافة إلى أرشيف..."),
        &["--compress"],
    );
    if paths.iter().all(|p| names::is_archive(p)) {
        let extract = command(t("Extract files...", "فك الملفات..."), &["--extract"]);
        let here = command(t("Extract Here", "فك الضغط هنا"), &["--extract-here"]);
        if let [only] = paths {
            let folder = quoted(&file_name(&names::folder_for(only)), arabic);
            let each = if arabic {
                format!("فك إلى {folder}\\")
            } else {
                format!("Extract to {folder}\\")
            };
            return vec![
                command(t("Open with Kabs", "فتح باستخدام كبس"), &["--open"]),
                Item::Separator,
                extract,
                here,
                command(each, &["--extract-each"]),
            ];
        }
        let each = t("Extract each to its own folder", "فك كل أرشيف في مجلده");
        return vec![
            extract,
            here,
            command(each, &["--extract-each"]),
            Item::Separator,
            add,
        ];
    }
    let mut items = vec![add];
    let kinds: [(&str, &[&str]); 2] = [("kabs", &["--add", "kabs"]), ("zip", &["--add", "zip"])];
    for (extension, switches) in kinds {
        let name = file_name(&names::new_archive_path(paths, extension));
        let name = quoted(&name, arabic);
        let label = if arabic {
            format!("إضافة إلى \"{name}\"")
        } else {
            format!("Add to \"{name}\"")
        };
        items.push(command(label, switches));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[Item]) -> Vec<&str> {
        items
            .iter()
            .map(|i| match i {
                Item::Separator => "-",
                Item::Command { label, .. } => label,
            })
            .collect()
    }

    #[test]
    fn menus_follow_the_selection() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, "x").unwrap();
            path
        };
        let zip = file("Smoke&Editor.zip");
        let rar = file("other.rar");
        let text = file("notes.txt");

        assert_eq!(
            labels(&items(std::slice::from_ref(&zip), false)),
            [
                "Open with Kabs",
                "-",
                "Extract files...",
                "Extract Here",
                "Extract to Smoke&&Editor\\",
            ]
        );
        assert_eq!(
            labels(&items(&[zip.clone(), rar], false)),
            [
                "Extract files...",
                "Extract Here",
                "Extract each to its own folder",
                "-",
                "Add to archive...",
            ]
        );
        assert_eq!(
            labels(&items(&[text], false)),
            [
                "Add to archive...",
                "Add to \"notes.kabs\"",
                "Add to \"notes.zip\"",
            ]
        );
        // A folder is packed even if its name looks like an archive's.
        let folder = dir.path().join("photos.zip");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(labels(&items(&[folder], false))[0], "Add to archive...");
        assert_eq!(items(&[], false), []);
    }

    #[test]
    fn long_names_are_shortened() {
        let name = "a".repeat(90);
        assert_eq!(shown(&name).chars().count(), 40);
    }
}
