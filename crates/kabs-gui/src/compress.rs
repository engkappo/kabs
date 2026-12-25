//! The "new archive" screen.

use std::path::{Path, PathBuf};

use eframe::egui;
use kabs_core::{Codec, CompressOptions, Format, Job};

use crate::util::size;

const FORMATS: [Format; 6] = [
    Format::Kabs,
    Format::Zip,
    Format::SevenZ,
    Format::TarGz,
    Format::TarXz,
    Format::TarZst,
];
const LEVELS: [&str; 6] = ["Store", "Fastest", "Fast", "Normal", "Maximum", "Ultra"];
const CODECS: [(Codec, &str); 6] = [
    (Codec::Auto, "Automatic"),
    (Codec::Zstd, "Zstandard (fast)"),
    (Codec::Lzma2, "LZMA2 (small)"),
    (Codec::Brotli, "Brotli (text)"),
    (Codec::Best, "Best of all three (slow)"),
    (Codec::Store, "No compression"),
];
const SPLITS: [(u64, &str); 5] = [
    (0, "Do not split"),
    (25, "25 MB (e-mail)"),
    (100, "100 MB"),
    (700, "700 MB (CD)"),
    (4000, "4000 MB (FAT32)"),
];

#[derive(Default)]
pub struct Form {
    pub inputs: Vec<(PathBuf, String)>,
    output: String,
    /// The user typed a name, so stop suggesting one.
    named: bool,
    options: CompressOptions,
    split_mb: u64,
    password: String,
    repeat: String,
    exclude: String,
    sfx: bool,
}

/// What the screen wants the app to do.
pub enum Action {
    None,
    Back,
    /// Compress, then optionally wrap the result as a program.
    Start(Box<Job>, Option<PathBuf>),
}

impl Form {
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            if self.inputs.iter().any(|(p, _)| *p == path) {
                continue;
            }
            let note = match path.metadata() {
                Ok(m) if m.is_dir() => "folder".to_string(),
                Ok(m) => size(m.len()),
                Err(_) => continue,
            };
            self.inputs.push((path, note));
        }
        self.suggest_name();
    }

    fn suggest_name(&mut self) {
        let Some((first, _)) = self.inputs.first() else {
            return;
        };
        if self.named {
            return;
        }
        let parent = first.parent().unwrap_or(Path::new("."));
        let stem = if self.inputs.len() == 1 {
            if first.is_dir() {
                first.file_name()
            } else {
                first.file_stem()
            }
        } else {
            parent.file_name()
        };
        let stem = stem.map_or("Archive".into(), |s| s.to_string_lossy().into_owned());
        let name = format!("{stem}.{}", self.options.format.extension());
        self.output = parent.join(name).to_string_lossy().into_owned();
    }

    fn set_format(&mut self, format: Format) {
        let old = format!(".{}", self.options.format.extension());
        self.options.format = format;
        if let Some(stem) = self.output.strip_suffix(&old) {
            self.output = format!("{stem}.{}", format.extension());
        }
    }

    fn job(&self) -> (Job, Option<PathBuf>) {
        let mut options = self.options.clone();
        let kabs = options.format == Format::Kabs;
        options.password = (!self.password.is_empty()).then(|| self.password.clone());
        options.volume_size =
            (kabs && !self.sfx && self.split_mb > 0).then_some(self.split_mb << 20);
        if !kabs || self.sfx {
            options.recovery_percent = 0;
        }
        options.exclude = self
            .exclude
            .split(';')
            .map(|s| s.trim().to_string())
            .collect();
        options.exclude.retain(|s| !s.is_empty());
        let output = PathBuf::from(self.output.trim());
        let sfx = (kabs && self.sfx).then(|| output.with_extension("exe"));
        let inputs = self.inputs.iter().map(|(p, _)| p.clone()).collect();
        (
            Job::Compress {
                inputs,
                output,
                options,
            },
            sfx,
        )
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> Action {
        let mut action = Action::None;
        ui.horizontal(|ui| {
            if ui.button("< Back").clicked() {
                action = Action::Back;
            }
            ui.heading("New archive");
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                self.input_list(ui);
                ui.separator();
                self.option_grid(ui);
                ui.add_space(8.0);
                let mismatch = self.password != self.repeat;
                if mismatch {
                    ui.colored_label(ui.visuals().warn_fg_color, "The passwords do not match.");
                }
                let ready = !self.inputs.is_empty() && !self.output.trim().is_empty() && !mismatch;
                let button = egui::Button::new(egui::RichText::new("Compress").size(18.0));
                if ui.add_enabled(ready, button).clicked() {
                    let (job, sfx) = self.job();
                    action = Action::Start(Box::new(job), sfx);
                }
            });
        action
    }

    fn input_list(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Add files").clicked() {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    self.add(files);
                }
            }
            if ui.button("Add folder").clicked() {
                if let Some(folders) = rfd::FileDialog::new().pick_folders() {
                    self.add(folders);
                }
            }
            ui.weak("or drag them onto this window");
        });
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("inputs")
            .max_height(130.0)
            .show(ui, |ui| {
                for (i, (path, note)) in self.inputs.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("x").on_hover_text("Remove").clicked() {
                            remove = Some(i);
                        }
                        ui.label(path.to_string_lossy());
                        ui.weak(note);
                    });
                }
            });
        if let Some(i) = remove {
            self.inputs.remove(i);
            self.suggest_name();
        }
    }

    fn option_grid(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("options")
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                ui.label("Save as");
                ui.horizontal(|ui| {
                    let field = egui::TextEdit::singleline(&mut self.output).desired_width(440.0);
                    self.named |= ui.add(field).changed();
                    if ui.button("Browse").clicked() {
                        if let Some(path) = rfd::FileDialog::new().save_file() {
                            self.output = path.to_string_lossy().into_owned();
                            self.named = true;
                        }
                    }
                });
                ui.end_row();

                ui.label("Format");
                ui.horizontal(|ui| {
                    for format in FORMATS {
                        let chosen = self.options.format == format;
                        if ui.selectable_label(chosen, format.extension()).clicked() {
                            self.set_format(format);
                        }
                    }
                });
                ui.end_row();

                ui.label("Level");
                let level = usize::from(self.options.level);
                ui.add(
                    egui::Slider::new(&mut self.options.level, 0..=5)
                        .show_value(false)
                        .text(LEVELS[level.min(5)]),
                );
                ui.end_row();

                let kabs = self.options.format == Format::Kabs;
                if kabs {
                    ui.label("Method");
                    let current = CODECS.iter().find(|(c, _)| *c == self.options.codec);
                    egui::ComboBox::from_id_salt("codec")
                        .selected_text(current.map_or("", |c| c.1))
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (codec, name) in CODECS {
                                ui.selectable_value(&mut self.options.codec, codec, name);
                            }
                        });
                    ui.end_row();
                }

                if matches!(
                    self.options.format,
                    Format::Kabs | Format::Zip | Format::SevenZ
                ) {
                    ui.label("Password");
                    ui.add(egui::TextEdit::singleline(&mut self.password).password(true));
                    ui.end_row();
                    ui.label("Repeat password");
                    ui.add(egui::TextEdit::singleline(&mut self.repeat).password(true));
                    ui.end_row();
                } else {
                    self.password.clear();
                    self.repeat.clear();
                }

                ui.label("Leave out");
                ui.add(
                    egui::TextEdit::singleline(&mut self.exclude)
                        .hint_text("*.tmp; node_modules")
                        .desired_width(300.0),
                );
                ui.end_row();

                if kabs {
                    ui.label("Split into volumes");
                    ui.add_enabled_ui(!self.sfx, |ui| {
                        let current = SPLITS.iter().find(|s| s.0 == self.split_mb);
                        egui::ComboBox::from_id_salt("split")
                            .selected_text(current.map_or("", |s| s.1))
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for (mb, name) in SPLITS {
                                    ui.selectable_value(&mut self.split_mb, mb, name);
                                }
                            });
                    });
                    ui.end_row();

                    ui.label("Recovery record");
                    ui.add_enabled(
                        !self.sfx,
                        egui::Slider::new(&mut self.options.recovery_percent, 0..=30).suffix("%"),
                    )
                    .on_hover_text("Extra data that lets a damaged archive be repaired");
                    ui.end_row();

                    ui.label("Options");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut self.options.solid, "Solid (smaller)");
                        ui.checkbox(&mut self.options.dedup, "Store duplicate data once");
                        if cfg!(windows) {
                            ui.checkbox(&mut self.sfx, "Self-extracting program (.exe)");
                        }
                    });
                    ui.end_row();
                }
            });
    }
}
