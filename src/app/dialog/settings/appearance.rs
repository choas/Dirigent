//! The Appearance page. Theme, font and diff-colour changes re-apply the
//! theme immediately (the previous page applied them on Save).

use eframe::egui;

use super::row::{RowStyle, caption, settings_grid, settings_row, sub_heading};
use crate::app::{CustomThemeEdit, DirigentApp};
use crate::settings::{DiffColorScheme, FontWeight, HeartbeatStyle, RunningAnimation, ThemeChoice};

const FONT_FAMILIES: &[&str] = &[
    "Menlo",
    "SF Mono",
    "Monaco",
    "Courier New",
    "JetBrains Mono",
    "Fira Code",
    "Source Code Pro",
    "Consolas",
];

impl DirigentApp {
    pub(super) fn render_settings_appearance(&mut self, ui: &mut egui::Ui, fs: f32) {
        let semantic = self.semantic.clone();
        let style = RowStyle {
            semantic: &semantic,
            fs,
            mark_gated: true,
        };
        let mut reapply = false;

        settings_grid("appearance_grid").show(ui, |ui| {
            settings_row(ui, &style, "Theme:", "theme", |ui| {
                ui.horizontal(|ui| {
                    let before = self.settings.theme.clone();
                    self.render_theme_combo(ui);
                    reapply |= self.settings.theme != before;
                    self.render_custom_theme_buttons(ui);
                });
            });
            settings_row(ui, &style, "Font:", "font_family", |ui| {
                let before = self.settings.font_family.clone();
                egui::ComboBox::from_id_salt("font_combo")
                    .selected_text(&self.settings.font_family)
                    .show_ui(ui, |ui| {
                        for font in FONT_FAMILIES {
                            ui.selectable_value(
                                &mut self.settings.font_family,
                                font.to_string(),
                                *font,
                            );
                        }
                    });
                reapply |= self.settings.font_family != before;
            });
            settings_row(ui, &style, "Font size:", "font_size", |ui| {
                let resp = ui
                    .add(egui::Slider::new(&mut self.settings.font_size, 8.0..=32.0).step_by(0.5));
                // Fonts reload on apply, so wait for the drag to end.
                reapply |= resp.drag_stopped() || (resp.changed() && !resp.dragged());
            });
            settings_row(ui, &style, "Font weight:", "font_weight", |ui| {
                let before = self.settings.font_weight.clone();
                egui::ComboBox::from_id_salt("font_weight_combo")
                    .selected_text(self.settings.font_weight.display_name())
                    .show_ui(ui, |ui| {
                        for weight in FontWeight::all() {
                            ui.selectable_value(
                                &mut self.settings.font_weight,
                                weight.clone(),
                                weight.display_name(),
                            );
                        }
                    });
                reapply |= self.settings.font_weight != before;
            });
            settings_row(ui, &style, "Diff colors:", "diff_color_scheme", |ui| {
                let before = self.settings.diff_color_scheme.clone();
                egui::ComboBox::from_id_salt("diff_color_combo")
                    .selected_text(self.settings.diff_color_scheme.display_name())
                    .show_ui(ui, |ui| {
                        for scheme in DiffColorScheme::all() {
                            ui.selectable_value(
                                &mut self.settings.diff_color_scheme,
                                scheme.clone(),
                                scheme.display_name(),
                            );
                        }
                    });
                reapply |= self.settings.diff_color_scheme != before;
            });
            settings_row(ui, &style, "Run animation:", "running_animation", |ui| {
                egui::ComboBox::from_id_salt("running_animation_combo")
                    .selected_text(self.settings.running_animation.display_name())
                    .show_ui(ui, |ui| {
                        for anim in RunningAnimation::all() {
                            ui.selectable_value(
                                &mut self.settings.running_animation,
                                anim.clone(),
                                anim.display_name(),
                            );
                        }
                    });
            });
            if self.settings.running_animation == RunningAnimation::ClaudeCodeName {
                settings_row(ui, &style, "  Name:", "claude_code_display_name", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.claude_code_display_name)
                            .desired_width(160.0)
                            .hint_text("optional"),
                    );
                });
            }
            settings_row(ui, &style, "Heartbeat:", "heartbeat_style", |ui| {
                egui::ComboBox::from_id_salt("heartbeat_style_combo")
                    .selected_text(self.settings.heartbeat_style.display_name())
                    .show_ui(ui, |ui| {
                        for style in HeartbeatStyle::all() {
                            ui.selectable_value(
                                &mut self.settings.heartbeat_style,
                                style.clone(),
                                style.display_name(),
                            );
                        }
                    });
            });
            settings_row(ui, &style, "Dock icon:", "custom_dock_icon_path", |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.settings.custom_dock_icon_path)
                                .desired_width(200.0)
                                .hint_text("default logo")
                                .font(egui::TextStyle::Monospace),
                        );
                        if ui.small_button("Browse\u{2026}").clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .add_filter("Images", &["png", "jpg", "jpeg", "ico", "icns"])
                                .pick_file()
                        {
                            self.settings.custom_dock_icon_path =
                                path.to_string_lossy().to_string();
                        }
                        if !self.settings.custom_dock_icon_path.is_empty()
                            && ui
                                .small_button("\u{2715}")
                                .on_hover_text("Reset to default logo")
                                .clicked()
                        {
                            self.settings.custom_dock_icon_path.clear();
                        }
                    });
                    caption(ui, &semantic, "Applied on Save.");
                });
            });
        });

        sub_heading(ui, "Notifications");
        settings_grid("notifications_grid").show(ui, |ui| {
            settings_row(ui, &style, "Sound:", "notify_sound", |ui| {
                ui.checkbox(
                    &mut self.settings.notify_sound,
                    "Play a sound when a cue is ready for review",
                );
            });
            settings_row(ui, &style, "Popup:", "notify_popup", |ui| {
                ui.checkbox(&mut self.settings.notify_popup, "Show a macOS notification");
            });
        });

        if reapply {
            self.needs_theme_apply = true;
        }
    }

    fn render_theme_combo(&mut self, ui: &mut egui::Ui) {
        let theme_label = self.settings.theme.display_name().to_string();
        egui::ComboBox::from_id_salt("theme_combo")
            .selected_text(&theme_label)
            .show_ui(ui, |ui| {
                render_builtin_theme_options(ui, &mut self.settings.theme);
                self.render_custom_theme_options(ui);
            });
    }

    fn render_custom_theme_options(&mut self, ui: &mut egui::Ui) {
        if self.settings.custom_themes.is_empty() {
            return;
        }
        ui.separator();
        for custom_theme in &self.settings.custom_themes {
            let is_selected = matches!(
                &self.settings.theme,
                ThemeChoice::Custom(active) if active.name == custom_theme.name
            );
            if ui
                .selectable_label(is_selected, &custom_theme.name)
                .clicked()
            {
                self.settings.theme = ThemeChoice::Custom(custom_theme.clone());
            }
        }
    }

    fn render_custom_theme_buttons(&mut self, ui: &mut egui::Ui) {
        if ui
            .small_button("+")
            .on_hover_text("New custom theme")
            .clicked()
        {
            self.custom_theme_edit = Some(CustomThemeEdit::new(
                self.settings.theme.to_custom_theme(),
                None,
            ));
        }
        if let ThemeChoice::Custom(ref custom_theme) = self.settings.theme
            && ui
                .small_button("\u{270E}")
                .on_hover_text("Edit custom theme")
                .clicked()
        {
            let idx = self
                .settings
                .custom_themes
                .iter()
                .position(|theme| theme == custom_theme);
            self.custom_theme_edit = Some(CustomThemeEdit::new(custom_theme.clone(), idx));
        }
    }
}

fn render_builtin_theme_options(ui: &mut egui::Ui, theme: &mut ThemeChoice) {
    let variants = ThemeChoice::all_variants();
    let mut prev_was_dark = variants.first().is_none_or(|variant| variant.is_dark());
    for variant in variants {
        let is_dark = variant.is_dark();
        if prev_was_dark && !is_dark {
            ui.separator();
        }
        prev_was_dark = is_dark;
        ui.selectable_value(theme, variant.clone(), variant.display_name());
    }
}
