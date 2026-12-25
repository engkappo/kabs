//! Colours for the light and dark themes, and which of them to use.

use eframe::egui::{self, Color32, CornerRadius, Stroke, Theme, ThemePreference, Visuals};

use crate::lang::{read_setting, write_setting};

pub struct Palette {
    pub background: Color32,
    /// Cards, fields and buttons.
    pub surface: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// Hover and selection tint.
    pub soft: Color32,
    pub danger: Color32,
}

const LIGHT: Palette = Palette {
    background: Color32::from_rgb(0xF4, 0xF6, 0xF8),
    surface: Color32::WHITE,
    border: Color32::from_rgb(0xD8, 0xDF, 0xE5),
    text: Color32::from_rgb(0x17, 0x21, 0x2B),
    muted: Color32::from_rgb(0x5A, 0x66, 0x72),
    accent: Color32::from_rgb(0x0E, 0x6E, 0x7A),
    on_accent: Color32::WHITE,
    soft: Color32::from_rgb(0xE1, 0xF0, 0xF2),
    danger: Color32::from_rgb(0xB3, 0x26, 0x1E),
};

const DARK: Palette = Palette {
    background: Color32::from_rgb(0x17, 0x1A, 0x1F),
    surface: Color32::from_rgb(0x21, 0x26, 0x2D),
    border: Color32::from_rgb(0x36, 0x3E, 0x49),
    text: Color32::from_rgb(0xE8, 0xEC, 0xF0),
    muted: Color32::from_rgb(0x9C, 0xA7, 0xB3),
    accent: Color32::from_rgb(0x45, 0xB8, 0xC8),
    on_accent: Color32::from_rgb(0x05, 0x26, 0x2B),
    soft: Color32::from_rgb(0x1C, 0x39, 0x40),
    danger: Color32::from_rgb(0xFF, 0x8A, 0x80),
};

/// The palette of whichever theme `ui` is being drawn in.
pub fn palette(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

fn visuals(p: &Palette, mut v: Visuals) -> Visuals {
    let radius = CornerRadius::same(8);
    let line = Stroke::new(1.0, p.border);
    let text = Stroke::new(1.0, p.text);
    v.panel_fill = p.background;
    v.window_fill = p.surface;
    v.window_stroke = line;
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = radius;
    v.extreme_bg_color = p.surface;
    v.text_edit_bg_color = Some(p.surface);
    v.faint_bg_color = p.soft.gamma_multiply(0.5);
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.accent;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.on_accent);
    for widget in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        widget.corner_radius = radius;
        widget.fg_stroke = text;
        widget.bg_stroke = line;
        widget.bg_fill = p.surface;
        widget.weak_bg_fill = p.surface;
        widget.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_fill = p.background;
    // The slider rail and checkbox need to show against a white card.
    v.widgets.inactive.bg_fill = p.border;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.muted.gamma_multiply(0.6));
    v.slider_trailing_fill = true;
    for widget in [&mut v.widgets.hovered, &mut v.widgets.active] {
        widget.weak_bg_fill = p.soft;
        widget.bg_fill = p.soft;
        widget.bg_stroke = Stroke::new(1.0, p.accent);
    }
    v
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
    ctx.set_visuals_of(Theme::Light, visuals(&LIGHT, Visuals::light()));
    ctx.set_visuals_of(Theme::Dark, visuals(&DARK, Visuals::dark()));
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(14.0, 6.0);
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.interact_size.y = 34.0;
        style.interaction.selectable_labels = false;
    });
    ctx.set_theme(load());
}

/// Light unless the user chose otherwise.
fn load() -> ThemePreference {
    let saved = std::env::var("KABS_THEME")
        .ok()
        .or_else(|| read_setting("theme"));
    match saved.as_deref().map(str::trim) {
        Some("dark") => ThemePreference::Dark,
        Some("system") => ThemePreference::System,
        _ => ThemePreference::Light,
    }
}

pub fn choose(ctx: &egui::Context, preference: ThemePreference) {
    ctx.set_theme(preference);
    let name = match preference {
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
        ThemePreference::System => "system",
    };
    write_setting("theme", name);
}
