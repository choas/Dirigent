mod actions;
mod bulk_actions;
mod cue_card;
pub(in crate::app) mod helpers;
mod history;
mod markdown_import;

use std::collections::HashMap;

use eframe::egui;

use super::{CueAction, DirigentApp, FONT_SCALE_SUBHEADING, PendingPlay, SPACE_XS};
use crate::db::{Cue, CueStatus};

/// (text, file_path, line_number, line_number_end, attached_images)
type ReuseCueData = (String, String, usize, Option<usize>, Vec<String>);

use crate::settings;

use helpers::{build_section_header, format_import_message, render_cue_pool_buttons};
use markdown_import::{parse_markdown_sections, pick_markdown_file};

use std::path::PathBuf;

impl DirigentApp {
    pub(super) fn render_cue_pool(&mut self, ui: &mut egui::Ui) {
        // Clean up expired transition flashes
        self.cue_move_flash
            .retain(|_, when| when.elapsed().as_secs_f32() < 1.0);

        egui::Panel::right("cue_pool")
            .default_size(250.0)
            .min_size(200.0)
            .max_size(500.0)
            .show_inside(ui, |ui| {
                let (
                    selected_play,
                    custom_cue_requested,
                    import_requested,
                    inbox_import_requested,
                ) = self.render_cue_pool_header(ui);
                self.handle_playbook_selection(selected_play);
                self.handle_custom_cue_request(custom_cue_requested);
                self.handle_import_request(import_requested);
                self.handle_inbox_import(inbox_import_requested);
                self.render_source_filter(ui);
                let reuse_cue = self.render_prompt_history(ui);
                self.handle_reuse_cue(reuse_cue);

                let panel_rect = ui.max_rect();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.render_cue_pool_scroll_contents(ui);
                });

                self.render_lava_lamp(ui, panel_rect);
            });
    }

    fn render_cue_pool_scroll_contents(&mut self, ui: &mut egui::Ui) {
        let mut actions: Vec<(i64, CueAction)> = Vec::new();
        let mut load_more_archived = false;

        let cues_owned = std::mem::take(&mut self.cues);
        let source_filter = self.sources.filter.clone();
        let filtered_archived_count = self.cached_filtered_archived_count;
        let grouped = helpers::group_cues_by_status(&cues_owned, &source_filter);

        for &status in CueStatus::all() {
            let section_cues = grouped.get(&status).map(|v| v.as_slice()).unwrap_or(&[]);
            self.render_cue_section(
                ui,
                status,
                section_cues,
                &mut actions,
                &mut load_more_archived,
                filtered_archived_count,
            );
        }

        self.cues = cues_owned;
        self.handle_load_more_archived(load_more_archived);
        self.claude.expand_running = false;
        self.process_cue_pool_actions(actions);
    }

    fn handle_load_more_archived(&mut self, load_more_archived: bool) {
        if load_more_archived {
            self.archived_cue_limit += 10;
            self.reload_cues();
        }
    }

    fn process_cue_pool_actions(&mut self, mut actions: Vec<(i64, CueAction)>) {
        suppress_diff_actions_when_log_opens(&mut actions);
        for (id, action) in actions {
            self.process_cue_action(id, action);
        }
    }

    fn render_cue_pool_header(
        &mut self,
        ui: &mut egui::Ui,
    ) -> (Option<crate::settings::Play>, bool, bool, bool) {
        let mut result = (None, false, false, false);
        let heading_text = &self.cached_heading_text;
        let font_size = self.settings.font_size;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(heading_text)
                    .size(font_size * FONT_SCALE_SUBHEADING)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                result = render_cue_pool_buttons(ui, &self.settings.playbook, &self.inbox_files);
            });
        });
        result
    }

    fn handle_playbook_selection(&mut self, selected_play: Option<crate::settings::Play>) {
        let Some(play) = selected_play else {
            return;
        };
        let prompt = self.build_play_prompt(&play);
        let vars = settings::parse_play_variables(&prompt);
        if vars.is_empty() {
            match self.db.insert_global_cue(&prompt) {
                Ok(_) => self.reload_cues(),
                Err(e) => self.set_status_message(format!("Failed to create cue: {}", e)),
            }
            return;
        }
        let mut auto_resolved = HashMap::new();
        let mut selected = Vec::new();
        let mut custom_text = Vec::new();
        for (i, var) in vars.iter().enumerate() {
            if var.name.eq_ignore_ascii_case("LICENSE") {
                let has_license = [
                    "LICENSE",
                    "LICENSE.md",
                    "LICENSE.txt",
                    "LICENCE",
                    "LICENCE.md",
                ]
                .iter()
                .any(|f| self.project_root.join(f).exists());
                if has_license {
                    auto_resolved.insert(i, "already present".to_string());
                }
            }
            selected.push(0);
            custom_text.push(String::new());
        }
        if auto_resolved.len() == vars.len() {
            let resolved: Vec<(String, String)> = vars
                .iter()
                .enumerate()
                .map(|(i, v)| (v.token.clone(), auto_resolved[&i].clone()))
                .collect();
            let final_prompt = settings::substitute_play_variables(&prompt, &resolved);
            match self.db.insert_global_cue(&final_prompt) {
                Ok(_) => self.reload_cues(),
                Err(e) => self.set_status_message(format!("Failed to create cue: {}", e)),
            }
        } else {
            self.pending_play = Some(PendingPlay {
                prompt,
                variables: vars,
                selected,
                custom_text,
                auto_resolved,
            });
        }
    }

    fn build_play_prompt(&self, play: &crate::settings::Play) -> String {
        let Some(ref cmd) = play.command else {
            return play.prompt.clone();
        };
        if cmd.trim().is_empty() {
            return play.prompt.clone();
        }
        match std::process::Command::new("sh")
            .args(["-c", cmd])
            .current_dir(&self.project_root)
            .output()
        {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                let mut result = play.prompt.clone();
                let combined = if !stderr.is_empty() && !stdout.is_empty() {
                    format!("{}\n{}", stdout.trim(), stderr.trim())
                } else if !stdout.is_empty() {
                    stdout.trim().to_string()
                } else {
                    stderr.trim().to_string()
                };
                if !combined.is_empty() {
                    result.push_str(&format!(
                        "\n\nCommand `{}` output:\n```\n{}\n```",
                        cmd, combined
                    ));
                }
                result
            }
            Err(e) => {
                let mut result = play.prompt.clone();
                result.push_str(&format!("\n\n(Command `{}` failed: {})", cmd, e));
                result
            }
        }
    }

    fn handle_custom_cue_request(&mut self, requested: bool) {
        if requested {
            self.global_prompt_input.clear();
        }
    }

    fn handle_import_request(&mut self, import_requested: bool) {
        if !import_requested {
            return;
        }
        let Some(path) = pick_markdown_file(&self.project_root) else {
            return;
        };
        let Ok(content) = std::fs::read_to_string(&path) else {
            return;
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("import")
            .to_string();
        let sections = parse_markdown_sections(&content);
        let (new_count, updated_count) = self.import_sections(&sections, &path, &stem);
        self.reload_cues();
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("document");
        let msg = format_import_message(new_count, updated_count, filename);
        self.set_status_message(msg);
    }

    fn import_sections(
        &self,
        sections: &[markdown_import::ImportedSection],
        path: &std::path::Path,
        stem: &str,
    ) -> (usize, usize) {
        let mut new_count = 0usize;
        let mut updated_count = 0usize;
        for section in sections {
            let source_ref = format!("{}#{}", path.display(), section.number);
            let text = format!("{}\n\n{}", section.title, section.body);
            match self.db.cue_exists_by_source_ref(&source_ref) {
                Ok(true) => {
                    if self.db_log(
                        "update imported cue",
                        self.db.update_cue_by_source_ref(&source_ref, &text, "", 0),
                    ) {
                        updated_count += 1;
                    }
                }
                Ok(false) => {
                    if self.db_log(
                        "create imported cue",
                        self.db
                            .insert_cue_from_source(&text, stem, "", &source_ref, "", 0),
                    ) {
                        new_count += 1;
                    }
                }
                Err(e) => {
                    log::error!("Failed to check source ref {}: {}", source_ref, e);
                }
            }
        }
        (new_count, updated_count)
    }

    fn handle_inbox_import(&mut self, requested: bool) {
        if !requested {
            return;
        }
        let files: Vec<PathBuf> = std::mem::take(&mut self.inbox_files);
        if files.is_empty() {
            return;
        }
        let mut new_count = 0usize;
        let mut updated_count = 0usize;
        for path in &files {
            let Ok(content) = std::fs::read_to_string(path) else {
                continue;
            };
            let text = content.trim().to_string();
            if text.is_empty() {
                continue;
            }
            let checksum = super::compute_file_checksum(&text);
            let source_ref = format!("inbox#{}", path.display());
            match self.db.cue_exists_by_source_ref(&source_ref) {
                Ok(true) => {
                    if self.db_log(
                        "update imported cue",
                        self.db.update_cue_by_source_ref(&source_ref, &text, "", 0),
                    ) {
                        self.db_log(
                            "store import checksum",
                            self.db
                                .update_source_id_by_source_ref(&source_ref, &checksum),
                        );
                        updated_count += 1;
                    }
                }
                Ok(false) => {
                    if self.db_log(
                        "create imported cue",
                        self.db.insert_cue_from_source(
                            &text,
                            "inbox",
                            &checksum,
                            &source_ref,
                            "",
                            0,
                        ),
                    ) {
                        new_count += 1;
                    }
                }
                Err(e) => {
                    log::error!("Failed to check inbox source ref {}: {}", source_ref, e);
                }
            }
        }
        self.reload_cues();
        self.inbox_files = self.scan_and_filter_inbox();
        let msg = format_import_message(new_count, updated_count, ".Dirigent/inbox");
        self.set_status_message(msg);
    }

    fn render_source_filter(&mut self, ui: &mut egui::Ui) {
        if self.cached_unique_labels.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            let current = self.sources.filter.as_deref().unwrap_or("All");
            egui::ComboBox::from_id_salt("source_filter")
                .selected_text(current)
                .width(ui.available_width() - 8.0)
                .show_ui(ui, |ui| {
                    let is_all = self.sources.filter.is_none();
                    if ui.selectable_label(is_all, "All").clicked() {
                        self.sources.filter = None;
                        self.cached_filtered_archived_count = self.archived_cue_count;
                    }
                    // Clone the cached labels to avoid holding a borrow on self.
                    let labels = self.cached_unique_labels.clone();
                    for label in &labels {
                        let display = label.to_string();
                        let selected = self.sources.filter.as_deref() == Some(label.as_str());
                        if ui.selectable_label(selected, &display).clicked() {
                            self.sources.filter = Some(label.clone());
                            self.cached_filtered_archived_count =
                                self.db.archived_cue_count_by_source(label).unwrap_or(0);
                        }
                    }
                });
        });
    }

    fn render_cue_section(
        &mut self,
        ui: &mut egui::Ui,
        status: CueStatus,
        section_cues: &[&Cue],
        actions: &mut Vec<(i64, CueAction)>,
        load_more_archived: &mut bool,
        filtered_archived_count: usize,
    ) {
        let header = build_section_header(status, section_cues.len(), filtered_archived_count);
        let header_rt = egui::RichText::new(header)
            .size(self.settings.font_size * FONT_SCALE_SUBHEADING)
            .strong();
        let mut collapsing = egui::CollapsingHeader::new(header_rt)
            .id_salt(status.label())
            .default_open(status == CueStatus::Inbox || status == CueStatus::Review);
        if status == CueStatus::Ready && self.claude.expand_running {
            collapsing = collapsing.open(Some(true));
        }
        collapsing.show(ui, |ui| {
            if section_cues.is_empty() {
                ui.label(
                    egui::RichText::new("(empty)")
                        .italics()
                        .color(self.semantic.tertiary_text),
                );
            }
            self.render_section_bulk_actions(ui, status, section_cues, actions);
            for cue in section_cues {
                // Cards scrolled out of view keep their last height instead of
                // being laid out; cards the user is typing into always render
                // so their text fields keep focus.
                let keep_live = self.editing_cue.as_ref().is_some_and(|e| e.id == cue.id)
                    || self.reply_inputs.contains_key(&cue.id)
                    || self.tag_inputs.contains_key(&cue.id)
                    || self.schedule_inputs.contains_key(&cue.id);
                if !keep_live
                    && let Some(height) = crate::diff_view::row_is_offscreen(
                        ui,
                        self.cue_card_heights.get(&cue.id).copied(),
                    )
                {
                    ui.allocate_exact_size(egui::vec2(0.0, height), egui::Sense::hover());
                    ui.add_space(SPACE_XS);
                    continue;
                }
                self.render_cue_card(ui, cue, actions, status);
            }
            if status == CueStatus::Archived && filtered_archived_count > section_cues.len() {
                let remaining = filtered_archived_count - section_cues.len();
                let label = format!("Load more ({} remaining)", remaining);
                if ui.small_button(label).clicked() {
                    *load_more_archived = true;
                }
            }
        });
    }

    fn render_lava_lamp(&mut self, ui: &mut egui::Ui, panel_rect: egui::Rect) {
        use crate::settings::RunningAnimation;

        if self.settings.running_animation == RunningAnimation::Off {
            return;
        }
        if !self.cached_has_running_cue {
            return;
        }
        let margin = 8.0;
        let scale = if self.lava_lamp_big { 3.0 } else { 1.0 };
        let is_dark = self.settings.theme.is_dark();
        let accent = self.semantic.accent;

        match self.settings.running_animation {
            RunningAnimation::LavaLamp => {
                let (w, h) = super::lava_lamp::size(scale);
                let origin = egui::pos2(
                    panel_rect.right() - w - margin,
                    panel_rect.bottom() - h - margin,
                );
                let rect = egui::Rect::from_min_size(origin, egui::vec2(w, h));
                let resp = ui.allocate_rect(rect, egui::Sense::click());
                if resp.clicked() {
                    self.lava_lamp_big = !self.lava_lamp_big;
                }
                super::lava_lamp::paint_at(ui.painter(), ui.ctx(), origin, accent, is_dark, scale);
            }
            RunningAnimation::ClaudeCodeName => {
                let name = &self.settings.claude_code_display_name;
                let (w, h) = super::claude_code_name::size(scale, name);
                let origin = egui::pos2(
                    panel_rect.right() - w - margin,
                    panel_rect.bottom() - h - margin,
                );
                let rect = egui::Rect::from_min_size(origin, egui::vec2(w, h));
                let resp = ui.allocate_rect(rect, egui::Sense::click());
                if resp.clicked() {
                    self.lava_lamp_big = !self.lava_lamp_big;
                }
                super::claude_code_name::paint_at(
                    ui.painter(),
                    ui.ctx(),
                    origin,
                    accent,
                    is_dark,
                    scale,
                    name,
                );
            }
            RunningAnimation::Dino => {
                let (w, h) = super::dino::size(scale);
                let origin = egui::pos2(
                    panel_rect.right() - w - margin,
                    panel_rect.bottom() - h - margin,
                );
                let rect = egui::Rect::from_min_size(origin, egui::vec2(w, h));
                let resp = ui.allocate_rect(rect, egui::Sense::click());
                if resp.clicked() {
                    self.lava_lamp_big = !self.lava_lamp_big;
                }
                super::dino::paint_at(ui.painter(), ui.ctx(), origin, accent, is_dark, scale);
            }
            RunningAnimation::Jujutsu => {
                let (w, h) = super::jujutsu::size(scale);
                let origin = egui::pos2(
                    panel_rect.right() - w - margin,
                    panel_rect.bottom() - h - margin,
                );
                let rect = egui::Rect::from_min_size(origin, egui::vec2(w, h));
                let resp = ui.allocate_rect(rect, egui::Sense::click());
                if resp.clicked() {
                    self.lava_lamp_big = !self.lava_lamp_big;
                }
                super::jujutsu::paint_at(ui.painter(), ui.ctx(), origin, accent, is_dark, scale);
            }
            RunningAnimation::Thunderdome => {
                let (w, h) = super::thunderdome::size(scale);
                let origin = egui::pos2(
                    panel_rect.right() - w - margin,
                    panel_rect.bottom() - h - margin,
                );
                let rect = egui::Rect::from_min_size(origin, egui::vec2(w, h));
                let resp = ui.allocate_rect(rect, egui::Sense::click());
                if resp.clicked() {
                    self.lava_lamp_big = !self.lava_lamp_big;
                }
                super::thunderdome::paint_at(
                    ui.painter(),
                    ui.ctx(),
                    origin,
                    accent,
                    is_dark,
                    scale,
                );
            }
            RunningAnimation::Off => {}
        }
    }
}

fn suppress_diff_actions_when_log_opens(actions: &mut Vec<(i64, CueAction)>) {
    let log_cue_ids: std::collections::HashSet<i64> = actions
        .iter()
        .filter_map(|(_, action)| match action {
            CueAction::ShowRunningLog(id) => Some(*id),
            _ => None,
        })
        .collect();
    if !log_cue_ids.is_empty() {
        actions.retain(
            |(_, action)| !matches!(action, CueAction::ShowDiff(id) if log_cue_ids.contains(id)),
        );
    }
}
