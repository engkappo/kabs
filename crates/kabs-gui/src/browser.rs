//! The screen that shows what is inside an archive.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use eframe::egui;
use kabs_core::{Format, Listing};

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
}

pub enum Action {
    None,
    Back,
    /// Extract the given entries (all of them when empty) to a folder.
    Extract(Vec<String>, PathBuf),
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
        Self {
            path,
            password,
            listing,
            folder: String::new(),
            rows,
            selected: HashSet::new(),
        }
    }

    fn enter(&mut self, folder: String) {
        self.rows = children(&self.listing, &folder);
        self.folder = folder;
        self.selected.clear();
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Action {
        let mut action = Action::None;
        ui.horizontal(|ui| {
            if ui.button("< Back").clicked() {
                if self.folder.is_empty() {
                    action = Action::Back;
                } else {
                    let parent = self.folder.rsplit_once('/').map_or("", |p| p.0).to_string();
                    self.enter(parent);
                }
            }
            let name = self.path.file_name().unwrap_or_default().to_string_lossy();
            ui.heading(name);
        });
        ui.weak(format!(
            "{}{}  |  {} unpacked  |  {} on disk",
            self.listing.format.extension(),
            if self.listing.encrypted {
                ", encrypted"
            } else {
                ""
            },
            size(self.listing.total_size),
            size(self.listing.stored_size),
        ));
        if !self.listing.comment.is_empty() {
            ui.label(&self.listing.comment);
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let chosen: Vec<String> = self.selected.iter().cloned().collect();
            if ui.button("Extract all").clicked() {
                action = Action::Extract(Vec::new(), folder_for(&self.path));
            }
            if ui.button("Extract to...").clicked() {
                if let Some(dest) = rfd::FileDialog::new().pick_folder() {
                    action = Action::Extract(chosen.clone(), dest);
                }
            }
            let label = format!("Extract selected ({})", chosen.len());
            if ui
                .add_enabled(!chosen.is_empty(), egui::Button::new(label))
                .clicked()
            {
                action = Action::Extract(chosen, folder_for(&self.path));
            }
            ui.separator();
            if ui.button("Test").clicked() {
                action = Action::Test;
            }
            if self.listing.format == Format::Kabs {
                if ui.button("Add recovery record").clicked() {
                    action = Action::Protect;
                }
                if ui.button("Repair").clicked() {
                    action = Action::Repair;
                }
                if cfg!(windows) && ui.button("Make .exe").clicked() {
                    action = Action::Sfx;
                }
            }
        });
        ui.separator();
        if !self.folder.is_empty() {
            ui.monospace(format!("/{}", self.folder));
        }

        let height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            height,
            self.rows.len(),
            |ui, range| {
                for row in &self.rows[range] {
                    ui.horizontal(|ui| {
                        let mut ticked = self.selected.contains(&row.path);
                        if ui.checkbox(&mut ticked, "").changed() {
                            if ticked {
                                self.selected.insert(row.path.clone());
                            } else {
                                self.selected.remove(&row.path);
                            }
                        }
                        if row.is_dir {
                            if ui.link(format!("{}/", row.name)).clicked() {
                                open = Some(row.path.clone());
                            }
                        } else {
                            ui.label(&row.name);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.weak(size(row.size));
                        });
                    });
                }
            },
        );
        if let Some(folder) = open {
            self.enter(folder);
        }
        action
    }
}
