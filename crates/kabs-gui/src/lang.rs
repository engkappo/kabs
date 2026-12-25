//! English and Arabic, and widgets that lay out either way.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, text::LayoutJob, Align, Color32, Layout, TextFormat, TextStyle};

use crate::text::visual_pieces;

/// Which way text is read, for the helpers that only lay out words.
static RIGHT_TO_LEFT: AtomicBool = AtomicBool::new(false);

/// Whether the interface is in a right-to-left language.
pub fn reads_rtl() -> bool {
    RIGHT_TO_LEFT.load(Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ar,
}

fn settings_file(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("Kabs").join(name))
}

pub fn read_setting(name: &str) -> Option<String> {
    std::fs::read_to_string(settings_file(name)?).ok()
}

pub fn write_setting(name: &str, value: &str) {
    let Some(file) = settings_file(name) else {
        return;
    };
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, value);
}

impl Lang {
    fn from_code(code: &str) -> Option<Self> {
        match code.trim().get(..2)? {
            "ar" => Some(Lang::Ar),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    /// The user's last choice, or else the system's language.
    pub fn load() -> Self {
        let lang = std::env::var("KABS_LANG")
            .ok()
            .or_else(|| read_setting("language"))
            .or_else(sys_locale::get_locale)
            .and_then(|code| Self::from_code(&code))
            .unwrap_or(Lang::En);
        lang.apply();
        lang
    }

    fn apply(self) {
        RIGHT_TO_LEFT.store(self.rtl(), Ordering::Relaxed);
    }

    /// Use this language from now on.
    pub fn choose(self) {
        self.apply();
        let code = match self {
            Lang::En => "en",
            Lang::Ar => "ar",
        };
        write_setting("language", code);
    }

    pub fn t(self, en: &'static str, ar: &'static str) -> &'static str {
        match self {
            Lang::En => en,
            Lang::Ar => ar,
        }
    }

    pub fn rtl(self) -> bool {
        self == Lang::Ar
    }

    /// Controls flow from the side the language starts on.
    pub fn flow(self) -> Layout {
        if self.rtl() {
            Layout::right_to_left(Align::Center)
        } else {
            Layout::left_to_right(Align::Center)
        }
    }

    /// A column whose items hug the side the language starts on.
    pub fn column(self) -> Layout {
        Layout::top_down(if self.rtl() { Align::Max } else { Align::Min })
    }

    /// One wrapping line of controls, in reading order.
    pub fn row<R>(self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, self.flow().with_main_wrap(true), add)
            .inner
    }

    /// A form line: a label of fixed width, then its controls.
    pub fn field<R>(
        self,
        ui: &mut egui::Ui,
        label: &str,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, self.flow(), |ui| {
            let cell = egui::vec2(140.0, ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(cell, self.flow(), |ui| {
                ui.set_min_width(cell.x);
                ui.label(shaped(ui, label));
            });
            add(ui)
        })
        .inner
    }
}

fn job(ui: &egui::Ui, text: &str, style: TextStyle, color: Color32) -> LayoutJob {
    let font_id = style.resolve(ui.style());
    let mut job = LayoutJob::default();
    for piece in visual_pieces(text, RIGHT_TO_LEFT.load(Ordering::Relaxed)) {
        let format = TextFormat {
            font_id: font_id.clone(),
            color,
            ..Default::default()
        };
        job.append(&piece, 0.0, format);
    }
    job
}

/// Body text; takes the colour of the widget that shows it.
pub fn shaped(ui: &egui::Ui, text: &str) -> LayoutJob {
    job(ui, text, TextStyle::Body, Color32::PLACEHOLDER)
}

pub fn heading(ui: &egui::Ui, text: &str) -> LayoutJob {
    job(ui, text, TextStyle::Heading, Color32::PLACEHOLDER)
}

pub fn weak(ui: &egui::Ui, text: &str) -> LayoutJob {
    job(ui, text, TextStyle::Body, ui.visuals().weak_text_color())
}

pub fn colored(ui: &egui::Ui, text: &str, color: Color32) -> LayoutJob {
    job(ui, text, TextStyle::Body, color)
}

pub fn sized(ui: &egui::Ui, text: &str, size: f32) -> LayoutJob {
    let mut job = job(ui, text, TextStyle::Button, Color32::PLACEHOLDER);
    for section in &mut job.sections {
        section.format.font_id.size = size;
    }
    job
}
