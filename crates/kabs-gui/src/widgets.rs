//! The buttons, cards and headers every screen is built from.

use eframe::egui::{
    self, accesskit::Role, Align2, Color32, CursorIcon, FontId, Response, Sense, Stroke,
    StrokeKind, ThemePreference, WidgetInfo,
};
use egui_phosphor::regular as icons;

use crate::lang::{heading, reads_rtl, shaped, sized, weak, Lang};
use crate::theme::{self, palette};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Normal,
    /// The one thing most people want to do on this screen.
    Primary,
    Danger,
}

/// Fill, border and text colour of a button in its current state.
fn colours(ui: &egui::Ui, kind: Kind, response: &Response) -> (Color32, Stroke, Color32) {
    let p = palette(ui);
    let hot = response.hovered() || response.has_focus();
    if !ui.is_enabled() {
        let faded = p.muted.gamma_multiply(0.55);
        return (Color32::TRANSPARENT, Stroke::NONE, faded);
    }
    match kind {
        Kind::Primary => {
            let fill = if hot {
                p.accent.gamma_multiply(0.88)
            } else {
                p.accent
            };
            (fill, Stroke::NONE, p.on_accent)
        }
        Kind::Normal | Kind::Danger => {
            let text = if kind == Kind::Danger {
                p.danger
            } else {
                p.text
            };
            if hot {
                (p.soft, Stroke::new(1.0, p.accent), text)
            } else {
                (p.surface, Stroke::new(1.0, p.border), text)
            }
        }
    }
}

fn frame(ui: &egui::Ui, response: &Response, fill: Color32, line: Stroke) {
    ui.painter()
        .rect(response.rect, 10.0, fill, line, StrokeKind::Inside);
}

/// Words centred on a point, laid out in the right direction.
fn centred(ui: &egui::Ui, at: egui::Pos2, text: &str, size: f32, colour: Color32) {
    let galley = ui.painter().layout_job(sized(ui, text, size));
    let corner = at - galley.size() / 2.0;
    ui.painter().galley(corner, galley, colour);
}

fn finish(response: Response, enabled: bool, label: &str) -> Response {
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

/// A toolbar button: a large icon over its name.
pub fn tool(ui: &mut egui::Ui, icon: &str, label: &str, enabled: bool, kind: Kind) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let width = ui
            .painter()
            .layout_job(sized(ui, label, 12.5))
            .size()
            .x
            .max(52.0)
            + 22.0;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 58.0), Sense::click());
        let (fill, line, text) = colours(ui, kind, &response);
        frame(ui, &response, fill, line);
        ui.painter().text(
            rect.center_top() + egui::vec2(0.0, 21.0),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(22.0),
            text,
        );
        centred(
            ui,
            rect.center_bottom() - egui::vec2(0.0, 14.0),
            label,
            12.5,
            text,
        );
        finish(response, enabled, label)
    })
    .inner
}

/// A wide button with an icon beside its name.
pub fn action(ui: &mut egui::Ui, icon: &str, label: &str, enabled: bool, kind: Kind) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let galley = ui.painter().layout_job(sized(ui, label, 14.5));
        let width = galley.size().x + 52.0;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 34.0), Sense::click());
        let (fill, line, text) = colours(ui, kind, &response);
        frame(ui, &response, fill, line);
        // The icon sits where the line of text begins.
        let rtl = reads_rtl();
        let (icon_x, text_x) = if rtl {
            (rect.right() - 21.0, rect.left() + 14.0)
        } else {
            (rect.left() + 21.0, rect.left() + 36.0)
        };
        ui.painter().text(
            egui::pos2(icon_x, rect.center().y),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(17.0),
            text,
        );
        let at = egui::pos2(text_x, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, text);
        finish(response, enabled, label)
    })
    .inner
}

/// A large card-like button for the start screen.
pub fn tile(
    ui: &mut egui::Ui,
    lang: Lang,
    size: egui::Vec2,
    icon: &str,
    title: &str,
    hint: &str,
    kind: Kind,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (fill, line, text) = colours(ui, kind, &response);
    frame(ui, &response, fill, line);
    let p = palette(ui);
    let primary = kind == Kind::Primary;
    let icon_colour = if primary { text } else { p.accent };
    let hint_colour = if primary { text } else { p.muted };
    let edge = |from_start: f32| {
        if lang.rtl() {
            rect.right() - from_start
        } else {
            rect.left() + from_start
        }
    };
    ui.painter().text(
        egui::pos2(edge(36.0), rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(32.0),
        icon_colour,
    );
    for (words, font, dy, colour) in [(title, 17.0, -11.0, text), (hint, 12.0, 14.0, hint_colour)] {
        let galley = ui.painter().layout_job(sized(ui, words, font));
        let x = if lang.rtl() {
            edge(70.0) - galley.size().x
        } else {
            edge(70.0)
        };
        let at = egui::pos2(x, rect.center().y + dy - galley.size().y / 2.0);
        ui.painter().galley(at, galley, colour);
    }
    finish(response, true, title)
}

/// A bordered panel that groups related controls.
pub fn card<R>(ui: &mut egui::Ui, lang: Lang, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = palette(ui);
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(12)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(lang.column(), add).inner
        })
        .inner
}

/// Theme and language. `backwards` is for a line that is filled from its far
/// end, so that the choices still appear in reading order.
pub fn preferences(ui: &mut egui::Ui, lang: &mut Lang, backwards: bool) {
    let current = ui.ctx().options(|o| o.theme_preference);
    let mut choices = [
        Some((ThemePreference::Light, icons::SUN, lang.t("Light", "فاتح"))),
        Some((ThemePreference::Dark, icons::MOON, lang.t("Dark", "داكن"))),
        Some((
            ThemePreference::System,
            icons::MONITOR,
            lang.t("System", "النظام"),
        )),
        // The language button.
        None,
    ];
    if backwards {
        choices.reverse();
    }
    for choice in choices {
        match choice {
            Some((preference, icon, name)) => {
                let kind = if current == preference {
                    Kind::Primary
                } else {
                    Kind::Normal
                };
                if action(ui, icon, name, true, kind).clicked() {
                    theme::choose(ui.ctx(), preference);
                }
            }
            None => {
                // Each language is offered in its own words.
                let other = lang.t("العربية", "English");
                if action(ui, icons::TRANSLATE, other, true, Kind::Normal).clicked() {
                    *lang = if lang.rtl() { Lang::En } else { Lang::Ar };
                    lang.choose();
                }
            }
        }
    }
}

/// The same choices tucked behind one button, for busy screens.
pub fn settings_menu(ui: &mut egui::Ui, lang: &mut Lang) {
    let label = lang.t("Settings", "الإعدادات");
    let button = tool_small(ui, icons::GEAR_SIX, label);
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.with_layout(lang.column(), |ui| {
                ui.label(weak(ui, lang.t("Theme", "المظهر")));
                preferences(ui, lang, false);
            });
        });
}

/// A square button that is only an icon, named in its tooltip.
pub fn tool_small(ui: &mut egui::Ui, icon: &str, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), Sense::click());
    let (fill, line, text) = colours(ui, Kind::Normal, &response);
    frame(ui, &response, fill, line);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(18.0),
        text,
    );
    let tip = shaped(ui, label);
    finish(response, true, label).on_hover_text(tip)
}

/// Back button, title and settings. Returns true when back was pressed.
pub fn header(ui: &mut egui::Ui, lang: &mut Lang, title: &str, subtitle: &str) -> bool {
    let mut back = false;
    let size = egui::vec2(ui.available_width(), 44.0);
    ui.allocate_ui_with_layout(size, lang.flow(), |ui| {
        let arrow = if lang.rtl() {
            icons::ARROW_RIGHT
        } else {
            icons::ARROW_LEFT
        };
        back = tool_small(ui, arrow, lang.t("Back", "رجوع")).clicked();
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width() - 46.0, 44.0),
            lang.column(),
            |ui| {
                // Fill the line so that settings sits at the far edge.
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 1.0;
                if subtitle.is_empty() {
                    ui.add_space(8.0);
                }
                ui.add(egui::Label::new(heading(ui, title)).truncate());
                if !subtitle.is_empty() {
                    ui.add(egui::Label::new(weak(ui, subtitle)).truncate());
                }
            },
        );
        settings_menu(ui, lang);
    });
    ui.add_space(4.0);
    back
}

/// The icon that stands for a file or folder.
pub fn file_icon(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return icons::FOLDER;
    }
    let extension = name.rsplit_once('.').map_or("", |p| p.1).to_lowercase();
    match extension.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "svg" => icons::IMAGE,
        "mp4" | "mkv" | "mov" | "avi" | "webm" => icons::FILM_STRIP,
        "mp3" | "wav" | "flac" | "m4a" | "ogg" => icons::MUSIC_NOTE,
        "zip" | "7z" | "rar" | "kabs" | "tar" | "gz" | "xz" | "zst" => icons::FILE_ARCHIVE,
        "txt" | "md" | "pdf" | "doc" | "docx" | "log" | "csv" => icons::FILE_TEXT,
        _ => icons::FILE,
    }
}

/// A text field whose outline still shows while it is being typed in. egui
/// draws that outline, and selected text, in the selection colours, which here
/// are meant for filled buttons: white on a white card.
pub fn input(ui: &mut egui::Ui, field: egui::TextEdit<'_>) -> Response {
    let palette = palette(ui);
    let before = ui.visuals().selection;
    let selection = &mut ui.visuals_mut().selection;
    selection.bg_fill = palette.soft;
    selection.stroke = egui::Stroke::new(1.5, palette.accent);
    let response = ui.add(field);
    ui.visuals_mut().selection = before;
    response
}
