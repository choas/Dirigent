//! The Advanced page: developer options and the settings file itself.

use eframe::egui;

use super::SettingsActions;
use super::row::{RowStyle, caption, settings_grid, settings_row, sub_heading};
use crate::app::{DirigentApp, SPACE_XS};

impl DirigentApp {
    pub(super) fn render_settings_advanced(
        &mut self,
        ui: &mut egui::Ui,
        fs: f32,
        actions: &mut SettingsActions,
    ) {
        let semantic = self.semantic.clone();
        let style = RowStyle {
            semantic: &semantic,
            fs,
            mark_gated: true,
        };

        settings_grid("advanced_grid").show(ui, |ui| {
            settings_row(ui, &style, "Frame timing:", "show_frame_timing", |ui| {
                ui.checkbox(
                    &mut self.settings.show_frame_timing,
                    "Show frame timing in the status bar",
                )
                .on_hover_text(
                    "Display the per-frame timing breakdown and memory usage in the status bar.",
                );
            });
        });

        sub_heading(ui, "Settings file");
        let path = self.project_root.join(".Dirigent").join("settings.json");
        ui.label(
            egui::RichText::new(path.display().to_string())
                .monospace()
                .small(),
        );
        ui.add_space(SPACE_XS);
        ui.horizontal(|ui| {
            #[cfg(target_os = "macos")]
            if ui.small_button("Reveal in Finder").clicked() {
                let _ = std::process::Command::new("open")
                    .arg("-R")
                    .arg(&path)
                    .spawn();
            }
            if ui
                .small_button("Reload from disk")
                .on_hover_text("Replace the page's values with the file; unsaved edits are lost")
                .clicked()
            {
                actions.reload_from_disk = true;
            }
        });
        caption(
            ui,
            &semantic,
            "Settings are per project. A repository's file can set every field, but only the \
             cosmetic ones apply before you trust the repository (see Security & Trust).",
        );
    }
}
