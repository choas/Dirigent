//! The Version Control page. Switching to jj no longer runs `jj git init`
//! while browsing: Save does, or the inline button.

use eframe::egui;

use super::SettingsActions;
use super::row::{RowStyle, caption, mono_field, settings_grid, settings_row};
use crate::app::{DirigentApp, SPACE_SM};
use crate::settings::VcsBackend;

impl DirigentApp {
    pub(super) fn render_settings_vcs(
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

        settings_grid("vcs_grid").show(ui, |ui| {
            settings_row(ui, &style, "Backend:", "vcs_backend", |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("vcs_backend_combo")
                        .selected_text(self.settings.vcs_backend.display_name())
                        .show_ui(ui, |ui| {
                            for backend in VcsBackend::all() {
                                ui.selectable_value(
                                    &mut self.settings.vcs_backend,
                                    backend.clone(),
                                    backend.display_name(),
                                );
                            }
                        });
                    if self.settings.vcs_backend == VcsBackend::Jj
                        && !self.settings.jj_cli_path.is_empty()
                        && !std::path::Path::new(&self.settings.jj_cli_path).exists()
                    {
                        ui.label(
                            egui::RichText::new("binary not found at configured path")
                                .small()
                                .color(semantic.danger),
                        );
                    }
                });
            });
            if self.settings.vcs_backend == VcsBackend::Jj {
                settings_row(ui, &style, "jj CLI path:", "jj_cli_path", |ui| {
                    ui.add(mono_field(
                        &mut self.settings.jj_cli_path,
                        "leave empty to auto-detect",
                    ));
                });
            }
            settings_row(ui, &style, "Auto-commit:", "auto_commit", |ui| {
                ui.checkbox(
                    &mut self.settings.auto_commit,
                    "Commit each cue automatically when it completes",
                )
                .on_hover_text("The same switch as \"Auto-commit\" on the workflow toolbar.");
            });
            settings_row(ui, &style, "Commit footer:", "commit_footer", |ui| {
                ui.checkbox(
                    &mut self.settings.commit_footer,
                    "Add a Dirigent footer to commit messages",
                )
                .on_hover_text(
                    "Appends a \"Dirigent: <url>\" line to each generated commit message.",
                );
            });
            settings_row(
                ui,
                &style,
                "External diff tool:",
                "external_diff_tool",
                |ui| {
                    ui.vertical(|ui| {
                    ui.add(mono_field(
                        &mut self.settings.external_diff_tool,
                        "e.g. opendiff, meld, ksdiff",
                    ));
                    caption(
                        ui,
                        &semantic,
                        "\"Compare to\u{2026}\" launches it with the two folder paths; empty uses \
                         the built-in view.",
                    );
                });
                },
            );
        });

        if self.settings.vcs_backend == VcsBackend::Jj && !self.project_root.join(".jj").is_dir() {
            ui.add_space(SPACE_SM);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(
                        "No .jj directory yet \u{2014} Save runs `jj git init --colocate`.",
                    )
                    .small()
                    .color(semantic.secondary_text),
                );
                if ui
                    .small_button("Initialize now")
                    .on_hover_text("Create the colocated jj repository without saving")
                    .clicked()
                {
                    actions.init_jj = true;
                }
            });
        }
    }
}
