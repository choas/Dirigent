//! The Runs page: prompt contents, auto-continue and the Dirigent MCP server.

use eframe::egui;

use super::row::{RowStyle, caption, mono_field, settings_grid, settings_row, sub_heading};
use crate::app::DirigentApp;

const DEFAULT_MCP_BIN: &str = "dirigent-mcp";

fn binary_found(name: &str) -> bool {
    which::which(name).is_ok() || std::path::Path::new(name).exists()
}

impl DirigentApp {
    pub(super) fn render_settings_runs(&mut self, ui: &mut egui::Ui, fs: f32) {
        let semantic = self.semantic.clone();
        let style = RowStyle {
            semantic: &semantic,
            fs,
            mark_gated: true,
        };

        sub_heading(ui, "Prompt");
        settings_grid("runs_prompt_grid").show(ui, |ui| {
            settings_row(
                ui,
                &style,
                "Prompt suggestions:",
                "prompt_suggestions_enabled",
                |ui| {
                    ui.checkbox(
                        &mut self.settings.prompt_suggestions_enabled,
                        "Show refinement hints below the prompt field",
                    )
                    .on_hover_text("Heuristic checks for short, vague, or missing-verb prompts.");
                },
            );
            settings_row(
                ui,
                &style,
                "Auto-context file:",
                "auto_context_file",
                |ui| {
                    ui.checkbox(
                        &mut self.settings.auto_context_file,
                        "Include file content (\u{00B1}50 lines) around the cue location",
                    )
                    .on_hover_text(
                        "Sends the surrounding source code directly to the AI, reducing tool \
                     calls and latency.",
                    );
                },
            );
            settings_row(
                ui,
                &style,
                "Auto-context git diff:",
                "auto_context_git_diff",
                |ui| {
                    ui.checkbox(
                        &mut self.settings.auto_context_git_diff,
                        "Include the git diff in the prompt",
                    )
                    .on_hover_text(
                        "Appends the current unstaged diff so the AI sees recent changes without \
                     an extra tool call.",
                    );
                },
            );
        });

        sub_heading(ui, "Session");
        settings_grid("runs_session_grid").show(ui, |ui| {
            settings_row(ui, &style, "Auto-continue:", "auto_continue", |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(
                        &mut self.settings.auto_continue,
                        "Send \"continue\" when a run stops mid-task",
                    )
                    .on_hover_text(
                        "Detects when the AI stopped while still working (e.g. mid-tool-use) \
                         and automatically resumes the session.",
                    );
                    if self.settings.auto_continue {
                        ui.label("max:");
                        ui.add(
                            egui::DragValue::new(&mut self.settings.auto_continue_max)
                                .range(1..=10),
                        );
                    }
                });
            });
        });

        sub_heading(ui, "Dirigent MCP");
        caption(
            ui,
            &semantic,
            "Injected into a run whose prompt mentions \"Dirigent\", so the agent can read and \
             move cues while it works.",
        );
        let configured = if self.settings.dirigent_mcp_server_path.is_empty() {
            DEFAULT_MCP_BIN.to_string()
        } else {
            self.settings.dirigent_mcp_server_path.clone()
        };
        let found = match &self.settings_page.mcp_bin_check {
            Some((key, found)) if *key == configured => *found,
            _ => {
                let found = binary_found(&configured);
                self.settings_page.mcp_bin_check = Some((configured.clone(), found));
                found
            }
        };
        settings_grid("runs_mcp_grid").show(ui, |ui| {
            settings_row(
                ui,
                &style,
                "Server binary:",
                "dirigent_mcp_server_path",
                |ui| {
                    ui.horizontal(|ui| {
                        ui.add(mono_field(
                            &mut self.settings.dirigent_mcp_server_path,
                            "dirigent-mcp (on PATH)",
                        ));
                        if found {
                            ui.label(
                                egui::RichText::new("\u{2713} found")
                                    .small()
                                    .color(semantic.success),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new("not found")
                                    .small()
                                    .color(semantic.warning),
                            )
                            .on_hover_text(
                                "Build and link it: cd dirigent-mcp-server && npm install && \
                                 npm run build && npm link",
                            );
                        }
                    });
                },
            );
            settings_row(ui, &style, "Database:", "dirigent_mcp_db_path", |ui| {
                ui.add(mono_field(
                    &mut self.settings.dirigent_mcp_db_path,
                    "fallback when the project has no .Dirigent/Dirigent.db",
                ));
            });
        });
    }
}
