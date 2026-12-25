//! The screen that shows what is inside an archive.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use eframe::egui;
use kabs_core::{Format, Listing};

use crate::lang::{button_text, heading, shaped, weak, Lang};
use crate::util::{folder_for, size};

#[derive(Clone)]
struct Row {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
}

pub struct Browser {
    pub path: PathBuf,
    pub password: Option<String>,
    pub listing: Listing,
    /// Folder being shown, "" for the top.
    folder: String,
    rows: Vec<Row>,
    selected: HashSet<String>,
    /// Files can be added to and deleted from this archive.
    pub editable: bool,
}

pub enum Action {
    None,
    Back,
    /// Extract the given entries (all of them when empty) to a folder.
    Extract(Vec<String>, PathBuf),
    Add(Vec<PathBuf>),
    Delete(Vec<String>),
    Test,
    Protect,
    Repair,
    Sfx,
}

/// The direct children of `folder`, folders first.
fn children(listing: &Listing, folder: &str) -> Vec<Row> {
    let prefix = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    };
    let mut found: BTreeMap<(bool, String), Row> = BTreeMap::new();
    for entry in &listing.entries {
        let Some(rest) = entry.path.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let (name, deeper) = match rest.split_once('/') {
            Some((head, _)) => (head, true),
            None => (rest, false),
        };
        let is_dir = deeper || entry.is_dir;
        let row = found
            .entry((!is_dir, name.to_lowercase() + name))
            .or_insert_with(|| Row {
                name: name.to_string(),
                path: format!("{prefix}{name}"),
                is_dir,
                size: 0,
            });
        row.size += entry.size;
    }
    found.into_values().collect()
}

impl Browser {
    pub fn new(path: PathBuf, password: Option<String>, listing: Listing) -> Self {
        let rows = children(&listing, "");
        let editable = matches!(listing.format, Format::Kabs | Format::Zip)
            && !kabs_core::is_self_extracting(&path);
        Self {
            path,
            password,
            listing,
            folder: String::new(),
            rows,
            selected: HashSet::new(),
            editable,
        }
    }

    pub fn folder(&self) -> &str {
        &self.folder
    }

    /// Show `folder`, or the nearest one above it that still exists.
    pub fn enter(&mut self, mut folder: String) {
        loop {
            self.rows = children(&self.listing, &folder);
            if !self.rows.is_empty() || folder.is_empty() {
                break;
            }
            folder = folder.rsplit_once('/').map_or("", |p| p.0).to_string();
        }
        self.folder = folder;
        self.selected.clear();
    }

    pub fn show(&mut self, ui: &mut egui::Ui, lang: Lang) -> Action {
        let mut action = Action::None;
        lang.row(ui, |ui| {
            let back = button_text(ui, lang.t("< Back", "رجوع"));
            if ui.button(back).clicked() {
                if self.folder.is_empty() {
                    action = Action::Back;
                } else {
                    let parent = self.folder.rsplit_once('/').map_or("", |p| p.0).to_string();
                    self.enter(parent);
                }
            }
            let name = self.path.file_name().unwrap_or_default().to_string_lossy();
            ui.label(heading(ui, &name));
        });
        self.summary(ui, lang);
        ui.add_space(4.0);
        self.toolbar(ui, lang, &mut action);
        ui.separator();
        if !self.folder.is_empty() {
            ui.label(shaped(ui, &format!("/{}", self.folder)));
        }
        self.list(ui, lang);
        action
    }

    fn summary(&self, ui: &mut egui::Ui, lang: Lang) {
        let format = self.listing.format.extension();
        let total = size(self.listing.total_size);
        let stored = size(self.listing.stored_size);
        let locked = self.listing.encrypted;
        // The Arabic line starts with Arabic so that it reads from the right. The
        // invisible marks keep "4.8 KB" together and apart from what follows.
        let text = match lang {
            Lang::En => format!(
                "{format}{}  |  {total} unpacked  |  {stored} on disk",
                if locked { ", encrypted" } else { "" }
            ),
            Lang::Ar => format!(
                "بعد الفك: \u{200E}{total}\u{200F}  |  على القرص: \u{200E}{stored}\u{200F}  |  {format}{}",
                if locked { "، مشفر" } else { "" }
            ),
        };
        ui.label(weak(ui, &text));
        if !self.listing.comment.is_empty() {
            ui.label(shaped(ui, &self.listing.comment));
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, lang: Lang, action: &mut Action) {
        let chosen: Vec<String> = self.selected.iter().cloned().collect();
        let count = chosen.len();
        let button = |ui: &mut egui::Ui, text: &str, enabled: bool| {
            let text = button_text(ui, text);
            ui.add_enabled(enabled, egui::Button::new(text)).clicked()
        };
        lang.row(ui, |ui| {
            if button(ui, lang.t("Extract all", "فك الكل"), true) {
                *action = Action::Extract(Vec::new(), folder_for(&self.path));
            }
            if button(ui, lang.t("Extract to...", "فك إلى..."), true) {
                if let Some(dest) = rfd::FileDialog::new().pick_folder() {
                    *action = Action::Extract(chosen.clone(), dest);
                }
            }
            let label = format!("{} ({count})", lang.t("Extract selected", "فك المحدد"));
            if button(ui, &label, count > 0) {
                *action = Action::Extract(chosen.clone(), folder_for(&self.path));
            }
            ui.separator();
            if button(ui, lang.t("Test", "فحص"), true) {
                *action = Action::Test;
            }
            if self.listing.format == Format::Kabs {
                if button(ui, lang.t("Add recovery record", "إضافة سجل استرداد"), true)
                {
                    *action = Action::Protect;
                }
                if button(ui, lang.t("Repair", "إصلاح"), true) {
                    *action = Action::Repair;
                }
                if cfg!(windows) && button(ui, lang.t("Make .exe", "إنشاء ملف تنفيذي"), true)
                {
                    *action = Action::Sfx;
                }
            }
        });
        if !self.editable {
            return;
        }
        lang.row(ui, |ui| {
            if button(ui, lang.t("Add files", "إضافة ملفات"), true) {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    *action = Action::Add(files);
                }
            }
            if button(ui, lang.t("Add folder", "إضافة مجلد"), true) {
                if let Some(folders) = rfd::FileDialog::new().pick_folders() {
                    *action = Action::Add(folders);
                }
            }
            let label = format!("{} ({count})", lang.t("Delete", "حذف"));
            if button(ui, &label, count > 0) {
                *action = Action::Delete(chosen.clone());
            }
        });
    }

    fn list(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let height = ui.spacing().interact_size.y;
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            height,
            self.rows.len(),
            |ui, range| {
                for row in &self.rows[range] {
                    let size_of = egui::vec2(ui.available_width(), height);
                    ui.allocate_ui_with_layout(size_of, lang.flow(), |ui| {
                        let mut ticked = self.selected.contains(&row.path);
                        if ui.checkbox(&mut ticked, "").changed() {
                            if ticked {
                                self.selected.insert(row.path.clone());
                            } else {
                                self.selected.remove(&row.path);
                            }
                        }
                        if row.is_dir {
                            let name = shaped(ui, &format!("{}/", row.name));
                            if ui.link(name).clicked() {
                                open = Some(row.path.clone());
                            }
                        } else {
                            ui.label(shaped(ui, &row.name));
                        }
                        // The size sits at the far edge.
                        let far = if lang.rtl() {
                            egui::Layout::left_to_right(egui::Align::Center)
                        } else {
                            egui::Layout::right_to_left(egui::Align::Center)
                        };
                        ui.with_layout(far, |ui| {
                            ui.weak(size(row.size));
                        });
                    });
                }
            },
        );
        if let Some(folder) = open {
            self.enter(folder);
        }
    }
}
