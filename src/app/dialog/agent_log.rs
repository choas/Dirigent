use eframe::egui;

use crate::agents::{AgentKind, AgentStatus};
use crate::db::AgentRunEntry;

use super::super::{DirigentApp, SPACE_SM, SPACE_XS, icon};

impl DirigentApp {
    /// Agent run log rendered in the central panel (replaces code viewer).
    pub(in crate::app) fn render_agent_log_central(&mut self, ui: &mut egui::Ui) {
        let Some(kind) = self.agent_state.show_output else {
            return;
        };
        let fs = self.settings.font_size;

        let kind_key = kind.db_key();
        let runs = self
            .db
            .get_recent_agent_runs_by_kind(&kind_key, 50)
            .unwrap_or_default();

        let mut close = false;
        let mut analyze_run_idx: Option<usize> = None;
        let mut fix_run_idx: Option<usize> = None;

        egui::CentralPanel::default().show_inside(ui, |ui| {
            self.render_agent_log_header(ui, kind, fs, &mut close);
            ui.separator();

            if runs.is_empty() {
                ui.label(
                    egui::RichText::new("No runs recorded yet.")
                        .italics()
                        .color(self.semantic.tertiary_text),
                );
                return;
            }

            self.render_agent_log_run_list(ui, kind, &runs, &mut analyze_run_idx, &mut fix_run_idx);
        });

        if let Some(idx) = fix_run_idx {
            self.handle_fix_run(kind, &runs, idx);
        } else if let Some(idx) = analyze_run_idx {
            self.handle_analyze_run(kind, &runs, idx);
        }

        if close {
            self.handle_agent_log_close();
        }
    }

    /// Render the header bar with back button, agent label, status, and command.
    fn render_agent_log_header(
        &self,
        ui: &mut egui::Ui,
        kind: AgentKind,
        fs: f32,
        close: &mut bool,
    ) {
        ui.horizontal(|ui| {
            if ui.button(icon("\u{2190} Back", fs)).clicked() {
                *close = true;
            }
            ui.separator();
            let agent_label = self
                .settings
                .agents
                .iter()
                .find(|a| a.kind == kind)
                .map(|a| a.display_name().to_string())
                .unwrap_or_else(|| kind.label().to_string());
            ui.strong(format!("{} Runs", agent_label));
            ui.separator();
            self.render_agent_status_label(ui, kind, fs);
            self.render_agent_command_label(ui, kind);
        });
    }

    /// Show current agent status icon and label.
    fn render_agent_status_label(&self, ui: &mut egui::Ui, kind: AgentKind, fs: f32) {
        if let Some(status) = self.agent_state.statuses.get(&kind) {
            let (icon_str, color) = match status {
                AgentStatus::Running => ("\u{21BB} Running", self.semantic.accent),
                AgentStatus::Passed => ("\u{2713} Passed", self.semantic.success),
                AgentStatus::Failed => ("\u{2717} Failed", self.semantic.danger),
                AgentStatus::Error => ("! Error", self.semantic.danger),
                AgentStatus::Idle => ("Idle", self.semantic.secondary_text),
            };
            ui.label(icon(icon_str, fs).color(color));
        }
    }

    /// Show the agent command in monospace.
    fn render_agent_command_label(&self, ui: &mut egui::Ui, kind: AgentKind) {
        if let Some(config) = self.settings.agents.iter().find(|a| a.kind == kind) {
            ui.separator();
            ui.label(
                egui::RichText::new(&config.command)
                    .monospace()
                    .small()
                    .color(self.semantic.muted_text()),
            );
        }
    }

    /// Render the scrollable list of agent runs.
    fn render_agent_log_run_list(
        &self,
        ui: &mut egui::Ui,
        kind: AgentKind,
        runs: &[AgentRunEntry],
        analyze_run_idx: &mut Option<usize>,
        fix_run_idx: &mut Option<usize>,
    ) {
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                for (idx, run) in runs.iter().enumerate() {
                    self.render_single_run_entry(ui, kind, run, idx, analyze_run_idx, fix_run_idx);
                    if idx < runs.len() - 1 {
                        ui.separator();
                    }
                }
            });
    }

    /// Render a single run entry: header line + output block.
    fn render_single_run_entry(
        &self,
        ui: &mut egui::Ui,
        kind: AgentKind,
        run: &AgentRunEntry,
        idx: usize,
        analyze_run_idx: &mut Option<usize>,
        fix_run_idx: &mut Option<usize>,
    ) {
        ui.horizontal(|ui| {
            self.render_run_header_labels(ui, run);
            self.render_run_action_buttons(ui, kind, run, idx, analyze_run_idx, fix_run_idx);
        });

        self.render_log_output_block(ui, run);
    }

    /// Render the status icon, timestamp, duration, and optional cue ID labels.
    fn render_run_header_labels(&self, ui: &mut egui::Ui, run: &AgentRunEntry) {
        let dur = crate::app::util::format_duration_ms(run.duration_ms);
        let (status_icon, status_color) = self.agent_status_icon_and_color(&run.status);

        ui.label(
            egui::RichText::new(status_icon)
                .strong()
                .color(status_color),
        );
        ui.label(
            egui::RichText::new(&run.started_at)
                .small()
                .color(self.semantic.muted_text()),
        );
        ui.label(
            egui::RichText::new(format!("({})", dur))
                .small()
                .color(self.semantic.secondary_text),
        );
        if let Some(cue_id) = run.cue_id {
            ui.label(
                egui::RichText::new(format!("cue #{}", cue_id))
                    .small()
                    .color(self.semantic.tertiary_text),
            );
        }
    }

    /// Render the Analyze / Fix action buttons for a run entry.
    fn render_run_action_buttons(
        &self,
        ui: &mut egui::Ui,
        kind: AgentKind,
        run: &AgentRunEntry,
        idx: usize,
        analyze_run_idx: &mut Option<usize>,
        fix_run_idx: &mut Option<usize>,
    ) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(
                    egui::RichText::new("\u{1F50D} Analyze")
                        .small()
                        .color(self.semantic.accent),
                )
                .clicked()
            {
                *analyze_run_idx = Some(idx);
            }
            // Show "Fix with AI" button for Audit agents with failed/error runs
            if kind == AgentKind::Audit
                && (run.status == "failed" || run.status == "error")
                && ui
                    .button(
                        egui::RichText::new("\u{1F527} Fix with AI")
                            .small()
                            .color(self.semantic.danger),
                    )
                    .clicked()
            {
                *fix_run_idx = Some(idx);
            }
        });
    }

    /// Render the output block for a run entry.
    fn render_log_output_block(&self, ui: &mut egui::Ui, run: &AgentRunEntry) {
        self.render_agent_output_frame(ui, &run.output, None);
    }

    /// Render agent run output in a styled frame.
    /// When `scroll` is provided as `(id, max_height)`, wraps output in a vertical scroll area.
    pub(super) fn render_agent_output_frame(
        &self,
        ui: &mut egui::Ui,
        output: &str,
        scroll: Option<(egui::Id, f32)>,
    ) {
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: SPACE_SM as i8,
                top: SPACE_XS as i8,
                right: SPACE_XS as i8,
                bottom: SPACE_SM as i8,
            })
            .corner_radius(4)
            .fill(self.semantic.selection_bg())
            .show(ui, |ui| {
                if output.trim().is_empty() {
                    ui.label(
                        egui::RichText::new("(no output)")
                            .italics()
                            .color(self.semantic.tertiary_text),
                    );
                } else if let Some((id, max_height)) = scroll {
                    egui::ScrollArea::vertical()
                        .id_salt(id)
                        .max_height(max_height)
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(output).monospace().small());
                        });
                } else {
                    ui.label(egui::RichText::new(output).monospace().small());
                }
            });
    }

    /// Map a run status string to an icon character and color.
    pub(super) fn agent_status_icon_and_color(
        &self,
        status: &str,
    ) -> (&'static str, egui::Color32) {
        match status {
            "passed" => ("\u{2713}", self.semantic.success),
            "failed" => ("\u{2717}", self.semantic.danger),
            "error" => ("!", self.semantic.danger),
            _ => ("\u{25CF}", self.semantic.secondary_text),
        }
    }

    /// Create a cue from the selected run's output for analysis.
    fn handle_analyze_run(&mut self, kind: AgentKind, runs: &[AgentRunEntry], idx: usize) {
        if let Some(run) = runs.get(idx) {
            let status_label = match run.status.as_str() {
                "passed" => "PASSED",
                "failed" => "FAILED",
                "error" => "ERROR",
                other => other,
            };
            let cue_text = format!(
                "Analyze this {} agent run ({}):\n\n$ {}\n\n{}",
                kind.label(),
                status_label,
                run.command,
                run.output.trim(),
            );
            self.create_cue_and_close_log(&cue_text);
        }
    }

    /// Create a cue from a failed audit run asking the AI to fix the issues.
    fn handle_fix_run(&mut self, kind: AgentKind, runs: &[AgentRunEntry], idx: usize) {
        if let Some(run) = runs.get(idx) {
            let cue_text = format!(
                "The {} agent exited with status \"{}\". Review the output below and fix any actionable issues by updating dependencies, applying patches, or making the necessary code changes. Ignore non-actionable warnings or environment errors.\n\n$ {}\n\n<agent-output>\n{}\n</agent-output>",
                kind.label(),
                run.status,
                run.command,
                run.output.trim(),
            );
            self.create_cue_and_close_log(&cue_text);
        }
    }

    /// Insert a cue, reload the pool, and close the agent log.
    fn create_cue_and_close_log(&mut self, cue_text: &str) {
        match self.db.insert_global_cue(cue_text) {
            Ok(_id) => {
                self.reload_cues();
                self.agent_state.show_output = None;
            }
            Err(e) => {
                self.set_status_message(format!("Failed to create cue: {e}"));
            }
        }
    }

    /// Handle closing the agent log and optionally returning to settings. The
    /// settings session survived the round trip, so unsaved edits are intact
    /// and nothing is reloaded from disk.
    fn handle_agent_log_close(&mut self) {
        self.agent_state.show_output = None;
        if self.agent_state.return_to_settings {
            self.agent_state.return_to_settings = false;
            self.open_settings(super::settings::SettingsCategory::Agents);
        }
    }
}
