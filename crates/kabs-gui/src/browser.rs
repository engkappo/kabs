//! The screen that shows what is inside an archive.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use eframe::egui::{self, accesskit::Role, CursorIcon, Sense, WidgetInfo};
use egui_phosphor::regular as icons;
use kabs_core::{Format, Listing};

use crate::lang::{shaped, sized, weak, Lang};
use crate::theme::palette;
use crate::util::size;
use kabs_core::names::folder_for;

use crate::widgets::{action, file_icon, header, tool, Kind};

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

const ROW_HEIGHT: f32 = 34.0;

/// The layout that pushes what follows to the far edge of a line.
fn far(lang: Lang) -> egui::Layout {
    if lang.rtl() {
        egui::Layout::left_to_right(egui::Align::Center)
    } else {
        egui::Layout::right_to_left(egui::Align::Center)
    }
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

    fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, lang: &mut Lang) -> Action {
        let mut action = Action::None;
        let subtitle = self.summary(*lang);
        if header(ui, lang, &self.name(), &subtitle) {
            if self.folder.is_empty() {
                action = Action::Back;
            } else {
                let parent = self.folder.rsplit_once('/').map_or("", |p| p.0).to_string();
                self.enter(parent);
            }
        }
        let lang = *lang;
        self.toolbar(ui, lang, &mut action);
        if !self.listing.comment.is_empty() {
            ui.label(shaped(ui, &self.listing.comment));
        }
        if !self.folder.is_empty() {
            self.breadcrumb(ui, lang);
        }
        self.list(ui, lang);
        action
    }

    fn summary(&self, lang: Lang) -> String {
        let format = self.listing.format.extension();
        let total = size(self.listing.total_size);
        let stored = size(self.listing.stored_size);
        let locked = self.listing.encrypted;
        // The Arabic line starts with Arabic so that it reads from the right. The
        // invisible marks keep "4.8 KB" together and apart from what follows.
        match lang {
            Lang::En => format!(
                "{format}{}  ·  {total} unpacked  ·  {stored} on disk",
                if locked { ", encrypted" } else { "" }
            ),
            Lang::Ar => format!(
                "بعد الفك: \u{200E}{total}\u{200F}  ·  على القرص: \u{200E}{stored}\u{200F}  ·  {format}{}",
                if locked { "، مشفر" } else { "" }
            ),
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, lang: Lang, out: &mut Action) {
        let chosen: Vec<String> = self.selected.iter().cloned().collect();
        let count = chosen.len();
        // Numbers appear only when something is selected.
        let counted = |label: &str| {
            if count == 0 {
                label.to_string()
            } else {
                format!("{label} ({count})")
            }
        };
        let row = egui::vec2(ui.available_width(), 58.0);
        ui.allocate_ui_with_layout(row, lang.flow().with_main_wrap(true), |ui| {
            let extract = counted(lang.t("Extract", "فك الضغط"));
            if tool(ui, icons::EXPORT, &extract, true, Kind::Primary).clicked() {
                *out = Action::Extract(chosen.clone(), folder_for(&self.path));
            }
            let to = lang.t("Extract to…", "فك إلى…");
            if tool(ui, icons::FOLDER_OPEN, to, true, Kind::Normal).clicked() {
                if let Some(dest) = rfd::FileDialog::new().pick_folder() {
                    *out = Action::Extract(chosen.clone(), dest);
                }
            }
            let test = lang.t("Test", "فحص");
            if tool(ui, icons::CHECK_CIRCLE, test, true, Kind::Normal).clicked() {
                *out = Action::Test;
            }
            if self.editable {
                ui.separator();
                let files = lang.t("Add files", "إضافة ملفات");
                if tool(ui, icons::FILE_PLUS, files, true, Kind::Normal).clicked() {
                    if let Some(files) = rfd::FileDialog::new().pick_files() {
                        *out = Action::Add(files);
                    }
                }
                let folder = lang.t("Add folder", "إضافة مجلد");
                if tool(ui, icons::FOLDER_PLUS, folder, true, Kind::Normal).clicked() {
                    if let Some(folders) = rfd::FileDialog::new().pick_folders() {
                        *out = Action::Add(folders);
                    }
                }
                let delete = counted(lang.t("Delete", "حذف"));
                if tool(ui, icons::TRASH, &delete, count > 0, Kind::Danger).clicked() {
                    *out = Action::Delete(chosen.clone());
                }
            }
            if self.listing.format == Format::Kabs {
                ui.separator();
                Self::more(ui, lang, out);
            }
        });
        ui.add_space(4.0);
    }

    /// Less common things to do with a kabs archive.
    fn more(ui: &mut egui::Ui, lang: Lang, out: &mut Action) {
        let label = lang.t("More", "المزيد");
        let button = tool(ui, icons::DOTS_THREE, label, true, Kind::Normal);
        egui::Popup::menu(&button).show(|ui| {
            ui.with_layout(lang.column(), |ui| {
                let protect = lang.t("Add recovery record", "إضافة سجل استرداد");
                if action(ui, icons::SHIELD_PLUS, protect, true, Kind::Normal).clicked() {
                    *out = Action::Protect;
                }
                let repair = lang.t("Repair archive", "إصلاح الأرشيف");
                if action(ui, icons::WRENCH, repair, true, Kind::Normal).clicked() {
                    *out = Action::Repair;
                }
                if cfg!(windows) {
                    let program = lang.t("Make self-extracting .exe", "إنشاء ملف ذاتي الفك");
                    if action(ui, icons::APP_WINDOW, program, true, Kind::Normal).clicked() {
                        *out = Action::Sfx;
                    }
                }
            });
        });
    }

    /// Where we are inside the archive; each step can be clicked.
    fn breadcrumb(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let mut go = None;
        lang.row(ui, |ui| {
            if ui.link(shaped(ui, &self.name())).clicked() {
                go = Some(String::new());
            }
            let parts: Vec<&str> = self.folder.split('/').collect();
            for (i, part) in parts.iter().enumerate() {
                // Painted, so that the arrow sits level with the words.
                let size = egui::vec2(14.0, ui.spacing().interact_size.y);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    if lang.rtl() {
                        icons::CARET_LEFT
                    } else {
                        icons::CARET_RIGHT
                    },
                    egui::FontId::proportional(13.0),
                    palette(ui).muted,
                );
                if i + 1 == parts.len() {
                    ui.label(shaped(ui, part));
                } else if ui.link(shaped(ui, part)).clicked() {
                    go = Some(parts[..=i].join("/"));
                }
            }
        });
        if let Some(folder) = go {
            self.enter(folder);
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let p = palette(ui);
        egui::Frame::new()
            .fill(p.surface)
            .stroke(egui::Stroke::new(1.0, p.border))
            .corner_radius(12)
            .inner_margin(6)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.titles(ui, lang);
                ui.separator();
                if self.rows.is_empty() {
                    ui.set_height(ui.available_height());
                    ui.vertical_centered(|ui| {
                        ui.add_space(30.0);
                        let text = lang.t("There is nothing here.", "لا يوجد شيء هنا.");
                        ui.label(weak(ui, text));
                    });
                    return;
                }
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut open = None;
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                    ui,
                    ROW_HEIGHT,
                    self.rows.len(),
                    |ui, range| {
                        for index in range {
                            if let Some(folder) = self.row(ui, lang, index) {
                                open = Some(folder);
                            }
                        }
                    },
                );
                if let Some(folder) = open {
                    self.enter(folder);
                }
            });
    }

    /// Column names, with a box that selects everything shown.
    fn titles(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let width = egui::vec2(ui.available_width(), 24.0);
        ui.allocate_ui_with_layout(width, lang.flow(), |ui| {
            ui.add_space(8.0);
            let mut all = !self.rows.is_empty() && self.selected.len() == self.rows.len();
            if ui.checkbox(&mut all, "").changed() {
                self.selected.clear();
                if all {
                    self.selected
                        .extend(self.rows.iter().map(|r| r.path.clone()));
                }
            }
            ui.add_space(28.0);
            ui.label(weak(ui, lang.t("Name", "الاسم")));
            ui.with_layout(far(lang), |ui| {
                ui.add_space(14.0);
                ui.label(weak(ui, lang.t("Size", "الحجم")));
            });
        });
    }

    /// One file or folder. Returns the folder to open, if it was clicked.
    fn row(&mut self, ui: &mut egui::Ui, lang: Lang, index: usize) -> Option<String> {
        let row = self.rows[index].clone();
        let p = palette(ui);
        let width = egui::vec2(ui.available_width(), ROW_HEIGHT);
        let (rect, _) = ui.allocate_exact_size(width, Sense::hover());
        // Registered before the checkbox, so that the checkbox wins its clicks.
        let response = ui.interact(rect, ui.scope_id().with(("row", &row.path)), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &row.name));
        let mut ticked = self.selected.contains(&row.path);
        if ticked {
            ui.painter().rect_filled(rect, 8.0, p.soft);
        } else if response.hovered() {
            ui.painter()
                .rect_filled(rect, 8.0, p.soft.gamma_multiply(0.5));
        }

        let builder = egui::UiBuilder::new().max_rect(rect).layout(lang.flow());
        let mut child = ui.new_child(builder);
        child.add_space(8.0);
        let mut toggle = child.checkbox(&mut ticked, "").changed();
        let colour = if row.is_dir { p.accent } else { p.muted };
        let icon = egui::RichText::new(file_icon(&row.name, row.is_dir))
            .size(20.0)
            .color(colour);
        child.label(icon);
        let name = sized(&child, &row.name, 14.0);
        child.label(name);
        child.with_layout(far(lang), |ui| {
            ui.add_space(14.0);
            ui.weak(size(row.size));
        });

        let mut open = None;
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            if row.is_dir {
                open = Some(row.path.clone());
            } else {
                toggle = true;
                ticked = !ticked;
            }
        }
        if toggle {
            if ticked {
                self.selected.insert(row.path);
            } else {
                self.selected.remove(&row.path);
            }
        }
        open
    }
}
