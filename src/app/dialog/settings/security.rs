//! The Security & Trust page: makes the trust gate visible (which fields of
//! the repository's settings file are withheld and why), and is the canonical
//! home of the permission switches.

use eframe::egui;

use super::SettingsActions;
use super::row::{RowStyle, caption, settings_grid, settings_row, sub_heading};
use crate::app::{DirigentApp, SPACE_SM, SPACE_XS};

impl DirigentApp {
    pub(super) fn render_settings_security(
        &mut self,
        ui: &mut egui::Ui,
        fs: f32,
        actions: &mut SettingsActions,
    ) {
        let semantic = self.semantic.clone();
        let style = RowStyle {
            semantic: &semantic,
            fs,
            mark_gated: false,
        };

        sub_heading(ui, "Repository trust");
        let file_exists = self
            .project_root
            .join(".Dirigent")
            .join("settings.json")
            .is_file();
        let untrusted = !self.settings.hooks_trusted;
        let withheld: Vec<(String, String)> = self
            .settings_page
            .trust
            .as_ref()
            .map(|t| t.fields.clone())
            .unwrap_or_default();

        if untrusted {
            ui.label(
                egui::RichText::new(format!(
                    "\u{26A0} Not trusted on this machine. {} execution-capable field(s) from \
                     .Dirigent/settings.json are withheld; the other pages show defaults for \
                     them, agents run restricted and pre/post-run scripts are skipped.",
                    withheld.len()
                ))
                .color(semantic.warning),
            );
        } else {
            ui.label(
                egui::RichText::new(
                    "\u{2713} Trusted on this machine. Execution-capable fields from \
                     .Dirigent/settings.json apply.",
                )
                .color(semantic.success),
            );
        }
        if !file_exists {
            caption(
                ui,
                &semantic,
                "There is no .Dirigent/settings.json yet; Save creates it.",
            );
        }
        if untrusted && !withheld.is_empty() {
            ui.add_space(SPACE_XS);
            caption(
                ui,
                &semantic,
                "Withheld fields and their values in the file:",
            );
            egui::ScrollArea::vertical()
                .id_salt("withheld_fields")
                .max_height(220.0)
                .show(ui, |ui| {
                    for (name, value) in &withheld {
                        ui.strong(name.as_str());
                        ui.add(egui::Label::new(
                            egui::RichText::new(value.as_str()).monospace().size(11.0),
                        ));
                        ui.add_space(SPACE_XS);
                    }
                });
        }
        ui.add_space(SPACE_XS);
        ui.horizontal(|ui| {
            if untrusted
                && ui
                    .small_button("Review and trust\u{2026}")
                    .on_hover_text("Show the approval dialog for the withheld fields again")
                    .clicked()
            {
                actions.review_trust = true;
            }
            if ui
                .small_button("Reload from disk")
                .on_hover_text("Re-read .Dirigent/settings.json and re-evaluate trust")
                .clicked()
            {
                actions.reload_from_disk = true;
            }
        });
        caption(
            ui,
            &semantic,
            "Approvals are remembered per repository, by a content hash of the execution-capable \
             fields, in the user profile. Cosmetic fields (theme, fonts, notifications) never \
             need approval.",
        );

        ui.add_space(SPACE_SM);
        sub_heading(ui, "Permissions");
        settings_grid("security_grid").show(ui, |ui| {
            settings_row(
                ui,
                &style,
                "Skip permissions:",
                "allow_dangerous_skip_permissions",
                |ui| {
                    ui.vertical(|ui| {
                        ui.add_enabled(
                            !untrusted,
                            egui::Checkbox::new(
                                &mut self.settings.allow_dangerous_skip_permissions,
                                "Let the agent act without permission prompts",
                            ),
                        )
                        .on_hover_text(
                            "Claude and Herdr: appends --dangerously-skip-permissions. ACP: \
                         auto-approves the agent's permission requests. Without it, headless \
                         Claude runs can only describe changes instead of editing files.",
                        );
                        if untrusted {
                            caption(
                                ui,
                                &semantic,
                                "Forced off while the repository is untrusted.",
                            );
                        }
                    });
                },
            );
            settings_row(
                ui,
                &style,
                "Home folder:",
                "allow_home_folder_access",
                |ui| {
                    ui.vertical(|ui| {
                        ui.checkbox(
                            &mut self.settings.allow_home_folder_access,
                            "Allow AI access to personal folders",
                        )
                        .on_hover_text(
                            "When disabled, a Claude Code PreToolUse hook blocks tool calls that \
                         target personal directories such as Documents, Desktop, Downloads, \
                         Photos, Music, Library and .ssh.",
                        );
                        caption(
                            ui,
                            &semantic,
                            "The guard hook is installed or removed on Save.",
                        );
                    });
                },
            );
        });

        ui.add_space(SPACE_SM);
        sub_heading(ui, "Hook scripts");
        let hooks = if self.settings.hooks_trusted {
            "Pre/post-run scripts run with your user account's permissions."
        } else {
            "Pre/post-run scripts are skipped (with a warning in the run log) until the \
             repository is trusted."
        };
        ui.label(hooks);
    }
}
