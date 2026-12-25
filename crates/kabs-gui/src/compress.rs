//! The "new archive" screen.

use std::path::{Path, PathBuf};

use eframe::egui;
use egui_phosphor::regular as icons;
use kabs_core::{Codec, CompressOptions, Format, Job};

use crate::lang::{colored, shaped, weak, Lang};
use crate::theme::palette;
use crate::util::size;
use crate::widgets::{action, card, file_icon, header, tool_small, Kind};

const FORMATS: [Format; 6] = [
    Format::Kabs,
    Format::Zip,
    Format::SevenZ,
    Format::TarGz,
    Format::TarXz,
    Format::TarZst,
];
const LEVELS: [(&str, &str); 6] = [
    ("Store", "تخزين فقط"),
    ("Fastest", "الأسرع"),
    ("Fast", "سريع"),
    ("Normal", "عادي"),
    ("Maximum", "أقصى"),
    ("Ultra", "فائق"),
];
const CODECS: [(Codec, &str, &str); 6] = [
    (Codec::Auto, "Automatic", "تلقائي"),
    (Codec::Zstd, "Zstandard (fast)", "Zstandard (سريع)"),
    (Codec::Lzma2, "LZMA2 (small)", "LZMA2 (أصغر حجم)"),
    (Codec::Brotli, "Brotli (text)", "Brotli (للنصوص)"),
    (
        Codec::Best,
        "Best of all three (slow)",
        "أفضل الثلاثة (بطيء)",
    ),
    (Codec::Store, "No compression", "بدون ضغط"),
];
const SPLITS: [(u64, &str, &str); 5] = [
    (0, "Do not split", "بدون تقسيم"),
    (25, "25 MB (e-mail)", "25 MB (البريد)"),
    (100, "100 MB", "100 MB"),
    (700, "700 MB (CD)", "700 MB (أسطوانة)"),
    (4000, "4000 MB (FAT32)", "4000 MB (FAT32)"),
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
                // Folders are labelled when shown, in the chosen language.
                Ok(m) if m.is_dir() => String::new(),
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

    pub fn show(&mut self, ui: &mut egui::Ui, lang: &mut Lang) -> Action {
        let mut out = Action::None;
        if header(ui, lang, lang.t("New archive", "أرشيف جديد"), "") {
            out = Action::Back;
        }
        let lang = *lang;
        // The main button stays in view however far the options scroll.
        egui::Panel::bottom("compress_bar")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 8)))
            .show_separator_line(false)
            .show(ui, |ui| {
                let size = egui::vec2(ui.available_width(), 36.0);
                // Filled from the far end, where a dialog's main button goes.
                let layout = if lang.rtl() {
                    egui::Layout::left_to_right(egui::Align::Center)
                } else {
                    egui::Layout::right_to_left(egui::Align::Center)
                };
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    let mismatch = self.password != self.repeat;
                    let ready =
                        !self.inputs.is_empty() && !self.output.trim().is_empty() && !mismatch;
                    let label = lang.t("Compress now", "ابدأ الضغط");
                    if action(ui, icons::PACKAGE, label, ready, Kind::Primary).clicked() {
                        let (job, sfx) = self.job();
                        out = Action::Start(Box::new(job), sfx);
                    }
                    if mismatch {
                        let text =
                            lang.t("The passwords do not match.", "كلمتا المرور غير متطابقتين.");
                        let colour = ui.visuals().error_fg_color;
                        ui.label(colored(ui, text, colour));
                    }
                });
            });
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                card(ui, lang, |ui| self.input_list(ui, lang));
                card(ui, lang, |ui| self.main_options(ui, lang));
                self.advanced_card(ui, lang);
            });
        out
    }

    fn advanced_card(&mut self, ui: &mut egui::Ui, lang: Lang) {
        card(ui, lang, |ui| {
            let title = lang.t("Advanced options", "خيارات متقدمة");
            egui::CollapsingHeader::new(shaped(ui, title))
                .id_salt("advanced")
                .show(ui, |ui| {
                    ui.with_layout(lang.column(), |ui| self.advanced_options(ui, lang));
                });
        });
    }

    fn input_list(&mut self, ui: &mut egui::Ui, lang: Lang) {
        lang.row(ui, |ui| {
            let files = lang.t("Add files", "إضافة ملفات");
            if action(ui, icons::FILE_PLUS, files, true, Kind::Normal).clicked() {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    self.add(files);
                }
            }
            let folder = lang.t("Add folder", "إضافة مجلد");
            if action(ui, icons::FOLDER_PLUS, folder, true, Kind::Normal).clicked() {
                if let Some(folders) = rfd::FileDialog::new().pick_folders() {
                    self.add(folders);
                }
            }
            let hint = lang.t("or drag them onto this window", "أو اسحبها إلى هذه النافذة");
            ui.label(weak(ui, hint));
        });
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("inputs")
            .max_height(120.0)
            .show(ui, |ui| {
                for (i, (path, note)) in self.inputs.iter().enumerate() {
                    lang.row(ui, |ui| {
                        if tool_small(ui, icons::X, lang.t("Remove", "إزالة")).clicked() {
                            remove = Some(i);
                        }
                        let name = path.to_string_lossy();
                        let icon = egui::RichText::new(file_icon(&name, note.is_empty()))
                            .size(20.0)
                            .color(palette(ui).accent);
                        ui.label(icon);
                        ui.label(shaped(ui, &name));
                        let note = if note.is_empty() {
                            lang.t("folder", "مجلد")
                        } else {
                            note.as_str()
                        };
                        ui.label(weak(ui, note));
                    });
                }
            });
        if let Some(i) = remove {
            self.inputs.remove(i);
            self.suggest_name();
        }
    }

    /// What nearly everyone needs: name, format, level and password.
    fn main_options(&mut self, ui: &mut egui::Ui, lang: Lang) {
        lang.field(ui, lang.t("Save as", "حفظ باسم"), |ui| {
            let field = egui::TextEdit::singleline(&mut self.output).desired_width(430.0);
            self.named |= ui.add(field).changed();
            let browse = lang.t("Browse", "استعراض");
            if action(ui, icons::FOLDER_OPEN, browse, true, Kind::Normal).clicked() {
                if let Some(path) = rfd::FileDialog::new().save_file() {
                    self.output = path.to_string_lossy().into_owned();
                    self.named = true;
                }
            }
        });

        lang.field(ui, lang.t("Format", "الصيغة"), |ui| {
            for format in FORMATS {
                let chosen = self.options.format == format;
                if ui.selectable_label(chosen, format.extension()).clicked() {
                    self.set_format(format);
                }
            }
        });

        lang.field(ui, lang.t("Level", "مستوى الضغط"), |ui| {
            let (en, ar) = LEVELS[usize::from(self.options.level).min(5)];
            ui.add(egui::Slider::new(&mut self.options.level, 0..=5).show_value(false));
            ui.label(shaped(ui, lang.t(en, ar)));
        });

        if !matches!(
            self.options.format,
            Format::Kabs | Format::Zip | Format::SevenZ
        ) {
            self.password.clear();
            self.repeat.clear();
            return;
        }
        lang.field(ui, lang.t("Password", "كلمة المرور"), |ui| {
            let hint = shaped(ui, lang.t("optional", "اختياري"));
            let field = egui::TextEdit::singleline(&mut self.password)
                .password(true)
                .hint_text(hint);
            ui.add(field);
        });
        // Asked for only once there is something to repeat.
        if !self.password.is_empty() || !self.repeat.is_empty() {
            lang.field(
                ui,
                lang.t("Repeat password", "تأكيد كلمة المرور"),
                |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.repeat).password(true));
                },
            );
        }
    }

    fn advanced_options(&mut self, ui: &mut egui::Ui, lang: Lang) {
        let kabs = self.options.format == Format::Kabs;
        if kabs {
            lang.field(ui, lang.t("Method", "الطريقة"), |ui| {
                let current = CODECS.iter().find(|c| c.0 == self.options.codec);
                let shown = current.map_or("", |c| lang.t(c.1, c.2));
                egui::ComboBox::from_id_salt("codec")
                    .selected_text(shaped(ui, shown))
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for (codec, en, ar) in CODECS {
                            let name = shaped(ui, lang.t(en, ar));
                            ui.selectable_value(&mut self.options.codec, codec, name);
                        }
                    });
            });
        }

        lang.field(ui, lang.t("Leave out", "استثناء"), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.exclude)
                    .hint_text("*.tmp; node_modules")
                    .desired_width(300.0),
            );
        });

        if !kabs {
            return;
        }
        lang.field(
            ui,
            lang.t("Split into volumes", "تقسيم إلى أجزاء"),
            |ui| {
                ui.add_enabled_ui(!self.sfx, |ui| {
                    let current = SPLITS.iter().find(|s| s.0 == self.split_mb);
                    let shown = current.map_or("", |s| lang.t(s.1, s.2));
                    egui::ComboBox::from_id_salt("split")
                        .selected_text(shaped(ui, shown))
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (mb, en, ar) in SPLITS {
                                let name = shaped(ui, lang.t(en, ar));
                                ui.selectable_value(&mut self.split_mb, mb, name);
                            }
                        });
                });
            },
        );

        lang.field(
            ui,
            lang.t("Recovery record", "سجل الاسترداد"),
            |ui| {
                let slider =
                    egui::Slider::new(&mut self.options.recovery_percent, 0..=30).suffix("%");
                let hint = lang.t(
                    "Extra data that lets a damaged archive be repaired",
                    "بيانات إضافية تسمح بإصلاح الأرشيف التالف",
                );
                ui.add_enabled(!self.sfx, slider)
                    .on_hover_text(shaped(ui, hint));
            },
        );

        let solid = lang.t("Solid (smaller)", "ضغط متصل (أصغر)");
        let dedup = lang.t("Store duplicate data once", "تخزين المكرر مرة واحدة");
        let program = lang.t(
            "Self-extracting program (.exe)",
            "ملف ذاتي الفك (\u{200E}.exe)",
        );
        lang.field(ui, lang.t("Options", "خيارات"), |ui| {
            let text = shaped(ui, solid);
            ui.checkbox(&mut self.options.solid, text);
            let text = shaped(ui, dedup);
            ui.checkbox(&mut self.options.dedup, text);
        });
        if cfg!(windows) {
            lang.field(ui, "", |ui| {
                let text = shaped(ui, program);
                ui.checkbox(&mut self.sfx, text);
            });
        }
    }
}
