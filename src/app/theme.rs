use eframe::egui;

use crate::settings::FontWeight;

use super::{DirigentApp, FONT_SCALE_HEADING, FONT_SCALE_SMALL};

/// Common font directory paths on macOS.
fn font_dirs() -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    vec![
        "/System/Library/Fonts".to_string(),
        "/System/Library/Fonts/Supplemental".to_string(),
        "/Library/Fonts".to_string(),
        format!("{}/Library/Fonts", home),
    ]
}

/// Try to load a font from the system by name and weight. Returns (bytes, ttc_index).
fn load_system_font(name: &str, weight: &FontWeight) -> Option<(Vec<u8>, u32)> {
    let dirs = font_dirs();
    let exts = ["ttf", "ttc", "otf"];

    if let Some(font) = load_weighted_font(name, weight, &dirs, &exts) {
        return Some(font);
    }

    if let Some(font) = load_known_font(name, weight) {
        return Some(font);
    }

    load_base_font(name, &dirs, &exts)
}

fn load_weighted_font(
    name: &str,
    weight: &FontWeight,
    dirs: &[String],
    exts: &[&str],
) -> Option<(Vec<u8>, u32)> {
    if *weight == FontWeight::Regular {
        return None;
    }
    let suffix = weight.file_suffix();
    for dir in dirs {
        for ext in exts {
            for sep in &["-", " "] {
                let path = format!("{}/{}{}{}.{}", dir, name, sep, suffix, ext);
                if let Ok(data) = std::fs::read(&path) {
                    return Some((data, 0));
                }
            }
        }
    }
    None
}

fn load_known_font(name: &str, weight: &FontWeight) -> Option<(Vec<u8>, u32)> {
    for (path, index) in known_font_paths(name, weight) {
        if let Ok(data) = std::fs::read(path) {
            return Some((data, index));
        }
    }
    None
}

fn known_font_paths(name: &str, weight: &FontWeight) -> Vec<(&'static str, u32)> {
    match name {
        "Menlo" => vec![(
            "/System/Library/Fonts/Menlo.ttc",
            if weight.is_bold() { 1 } else { 0 },
        )],
        "Monaco" => vec![("/System/Library/Fonts/Monaco.ttf", 0)],
        "SF Mono" => vec![("/System/Library/Fonts/SFNSMono.ttf", 0)],
        "Courier New" if weight.is_bold() => vec![
            ("/System/Library/Fonts/Supplemental/Courier New Bold.ttf", 0),
            ("/Library/Fonts/Courier New Bold.ttf", 0),
        ],
        "Courier New" => vec![
            ("/System/Library/Fonts/Supplemental/Courier New.ttf", 0),
            ("/Library/Fonts/Courier New.ttf", 0),
        ],
        _ => vec![],
    }
}

fn load_base_font(name: &str, dirs: &[String], exts: &[&str]) -> Option<(Vec<u8>, u32)> {
    for dir in dirs {
        for ext in exts {
            let path = format!("{}/{}.{}", dir, name, ext);
            if let Ok(data) = std::fs::read(&path) {
                return Some((data, 0));
            }
        }
    }
    None
}

/// Returns a `RichText` using the dedicated icon font (SF Mono) at the given size.
pub(super) fn icon(text: &str, size: f32) -> egui::RichText {
    egui::RichText::new(text).font(egui::FontId::new(
        size,
        egui::FontFamily::Name("Icons".into()),
    ))
}

/// Returns a `RichText` using the dedicated icon font (SF Mono) at 75% of the given size.
pub(super) fn icon_small(text: &str, size: f32) -> egui::RichText {
    egui::RichText::new(text).font(egui::FontId::new(
        size * 0.75,
        egui::FontFamily::Name("Icons".into()),
    ))
}

impl DirigentApp {
    pub(super) fn apply_theme(&mut self, ctx: &egui::Context) {
        if !self.needs_theme_apply {
            return;
        }
        self.needs_theme_apply = false;
        let mut visuals = self.settings.theme.visuals();
        // A blinking caret costs ~6 repaints per second for as long as a text
        // field has focus (egui wakes up early for each edge and then settles
        // with two more frames). The prompt field keeps focus most of the
        // time, so show a steady caret instead.
        visuals.text_cursor.blink = false;
        ctx.set_visuals(visuals);
        self.semantic = self
            .settings
            .theme
            .semantic_colors_with_diff_scheme(self.settings.diff_color_scheme.clone());
        self.viewer.syntax_theme = if self.settings.theme.is_dark() {
            egui_extras::syntax_highlighting::CodeTheme::dark(self.settings.font_size)
        } else {
            egui_extras::syntax_highlighting::CodeTheme::light(self.settings.font_size)
        };
        crate::syntax::clear_highlight_cache();

        let mut style = (*ctx.global_style()).clone();
        let font_family = &self.settings.font_family;
        let size = self.settings.font_size;

        // Load the user's chosen font from the system and register it with egui.
        // Use a weight-qualified key so egui treats different weights as distinct fonts.
        let font_key = format!(
            "{}-{}",
            font_family,
            self.settings.font_weight.file_suffix()
        );
        let mut font_def = egui::FontDefinitions::default();
        if let Some((font_bytes, index)) = load_system_font(font_family, &self.settings.font_weight)
        {
            let mut font_data = egui::FontData::from_owned(font_bytes);
            font_data.index = index;
            font_def
                .font_data
                .insert(font_key.clone(), font_data.into());
            font_def
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, font_key.clone());
            font_def
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, font_key.clone());
        }
        // Add symbol fallback fonts so icons render even when the chosen
        // code font lacks glyphs like ▶, ●, ↺, etc.
        // SF Mono has the best coverage for our icon characters, so it comes first.
        let symbol_fonts: &[(&str, &str, u32)] = &[
            (
                "DiriSymFallback_SFMono",
                "/System/Library/Fonts/SFNSMono.ttf",
                0,
            ),
            (
                "DiriSymFallback_Symbols",
                "/System/Library/Fonts/Apple Symbols.ttf",
                0,
            ),
            (
                "DiriSymFallback_Menlo",
                "/System/Library/Fonts/Menlo.ttc",
                0,
            ),
        ];
        for &(name, path, index) in symbol_fonts {
            if let Ok(data) = std::fs::read(path) {
                let mut fd = egui::FontData::from_owned(data);
                fd.index = index;
                font_def.font_data.insert(name.to_string(), fd.into());
                font_def
                    .families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .push(name.to_string());
                font_def
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .push(name.to_string());
                font_def
                    .families
                    .entry(egui::FontFamily::Name("Icons".into()))
                    .or_default()
                    .push(name.to_string());
            }
        }
        // Ensure the "Icons" family always exists so icon() / icon_small() never
        // panic.  When no symbol font was loaded, fall back to Monospace fonts.
        {
            let needs_fallback = font_def
                .families
                .get(&egui::FontFamily::Name("Icons".into()))
                .is_none_or(|v| v.is_empty());
            if needs_fallback {
                let mono = font_def
                    .families
                    .get(&egui::FontFamily::Monospace)
                    .cloned()
                    .unwrap_or_default();
                font_def
                    .families
                    .insert(egui::FontFamily::Name("Icons".into()), mono);
            }
        }
        ctx.set_fonts(font_def);

        // Scale all text styles based on the chosen font size
        style.text_styles.insert(
            egui::TextStyle::Small,
            egui::FontId::new(size * FONT_SCALE_SMALL, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Body,
            egui::FontId::new(size, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            egui::FontId::new(size, egui::FontFamily::Monospace),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            egui::FontId::new(size, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Heading,
            egui::FontId::new(size * FONT_SCALE_HEADING, egui::FontFamily::Proportional),
        );
        ctx.set_global_style(style);
    }
}
