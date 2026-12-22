use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui;

use super::super::graph_helpers::{self, GraphPaintCtx};
use super::super::{DiffReview, DirigentApp, FONT_SCALE_SUBHEADING};
use crate::diff_view::{self, DiffViewMode};
use crate::file_tree::FileEntry;
use crate::settings::SemanticColors;

use crate::settings::VcsBackend;

use super::super::vcs_dispatch;

/// Bundled context for recursive file-tree rendering, reducing parameter count.
pub(super) struct FileTreeCtx<'a> {
    pub expanded: &'a mut HashSet<PathBuf>,
    pub current_file: &'a Option<PathBuf>,
    pub action: &'a mut Option<FileTreeAction>,
    pub project_root: &'a Path,
    pub dirty_files: &'a HashMap<String, char>,
    pub dirty_dirs: &'a HashSet<PathBuf>,
    pub semantic: &'a SemanticColors,
    pub depth: usize,
    pub font_size: f32,
    pub status_msg: &'a mut Option<String>,
}

/// Actions triggered from the file tree context menu.
pub(super) enum FileTreeAction {
    Open(PathBuf),
    AddToGitignore(PathBuf),
    Delete(PathBuf, bool),
    RenameStart(PathBuf),
}

/// Minimum gap between automatic graph-view history loads. Long enough that a
/// stationary viewport cannot trigger back-to-back revwalks, short enough that
/// fast scrolling still feels continuous.
const GRAPH_VIEW_LOAD_MORE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);

impl DirigentApp {
    pub(in super::super) fn render_file_tree_panel(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("file_tree")
            .default_size(220.0)
            .min_size(150.0)
            .max_size(400.0)
            .show_inside(ui, |ui| {
                self.render_file_tree_header(ui);
                ui.separator();

                let file_tree_height = Self::compute_file_tree_height(
                    ui.available_height(),
                    self.viewer.active().is_some_and(|t| !t.symbols.is_empty()),
                    self.git.show_log,
                );
                let (tree_action, tree_status_msg) =
                    self.render_file_tree_scroll(ui, file_tree_height);
                if let Some(msg) = tree_status_msg {
                    self.set_status_message(msg);
                }
                self.handle_file_tree_action(tree_action);

                ui.separator();

                self.render_symbol_outline(ui);
                self.render_git_log_section(ui);
            });
    }

    fn render_file_tree_header(&mut self, ui: &mut egui::Ui) {
        let fs = self.settings.font_size * FONT_SCALE_SUBHEADING;
        ui.horizontal(|ui| {
            let _ = ui.selectable_label(true, egui::RichText::new("Files").size(fs));
            let dirty_count = self.git.dirty_files.len();
            if dirty_count > 0
                && ui
                    .selectable_label(
                        false,
                        egui::RichText::new(format!("Changes ({dirty_count})")).size(fs),
                    )
                    .clicked()
            {
                self.git.show_git_view = true;
                self.expand_git_view_dirs();
            }
        });
    }

    fn render_file_tree_scroll(
        &mut self,
        ui: &mut egui::Ui,
        file_tree_height: f32,
    ) -> (Option<FileTreeAction>, Option<String>) {
        egui::ScrollArea::vertical()
            .id_salt("file_tree_scroll")
            .max_height(file_tree_height)
            .show(ui, |ui| self.render_file_tree_entries(ui))
            .inner
    }

    fn render_file_tree_entries(
        &mut self,
        ui: &mut egui::Ui,
    ) -> (Option<FileTreeAction>, Option<String>) {
        let mut action = None;
        let mut status_msg = None;
        if let Some(ref tree) = self.file_tree {
            let current_file = self.viewer.current_file().cloned();
            let mut ctx = FileTreeCtx {
                expanded: &mut self.expanded_dirs,
                current_file: &current_file,
                action: &mut action,
                project_root: &self.project_root,
                dirty_files: &self.git.dirty_files,
                dirty_dirs: &self.git.dirty_dirs,
                semantic: &self.semantic,
                depth: 0,
                font_size: self.settings.font_size,
                status_msg: &mut status_msg,
            };
            for entry in &tree.entries {
                Self::render_file_entry(ui, entry, &mut ctx);
            }
        }
        (action, status_msg)
    }

    /// Compute the height available for the file tree scroll area.
    fn compute_file_tree_height(available: f32, has_outline: bool, git_log_open: bool) -> f32 {
        let reserved = match (has_outline, git_log_open) {
            (true, true) => 174.0 + available * 0.3,
            (true, false) => 174.0,
            (false, true) => available * 0.4,
            (false, false) => 24.0,
        };
        (available - reserved).max(80.0)
    }

    /// Process actions returned from the file tree (open, gitignore, delete, rename).
    fn handle_file_tree_action(&mut self, action: Option<FileTreeAction>) {
        match action {
            Some(FileTreeAction::Open(path)) => {
                self.push_nav_history();
                self.load_file(path);
            }
            Some(FileTreeAction::AddToGitignore(path)) => {
                self.handle_add_to_gitignore(&path);
            }
            Some(FileTreeAction::Delete(path, is_dir)) => {
                self.pending_file_delete = Some((path, is_dir));
            }
            Some(FileTreeAction::RenameStart(path)) => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                self.rename_target = Some(path);
                self.rename_buffer = name;
                self.rename_focus_requested = false;
            }
            None => {}
        }
    }

    /// Append a path to .gitignore.
    pub(in super::super) fn handle_add_to_gitignore(&mut self, path: &Path) {
        let rel = path
            .strip_prefix(&self.project_root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let gitignore = self.project_root.join(".gitignore");
        let entry_line = if path.is_dir() {
            format!("{}/", rel)
        } else {
            rel.clone()
        };
        let current = match std::fs::read_to_string(&gitignore) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                self.set_status_message(format!("Failed to read .gitignore: {}", e));
                return;
            }
        };
        let separator = if current.ends_with('\n') || current.is_empty() {
            ""
        } else {
            "\n"
        };
        if let Err(e) = std::fs::write(
            &gitignore,
            format!("{}{}{}\n", current, separator, entry_line),
        ) {
            self.set_status_message(format!("Failed to update .gitignore: {}", e));
        } else {
            self.set_status_message(format!("Added '{}' to .gitignore", entry_line));
            self.reload_file_tree();
        }
    }

    /// Render the symbol outline collapsible section.
    fn render_symbol_outline(&mut self, ui: &mut egui::Ui) {
        let Some(symbols) = self
            .viewer
            .active()
            .map(|t| &t.symbols)
            .filter(|s| !s.is_empty())
        else {
            return;
        };

        let outline_header = egui::CollapsingHeader::new(
            egui::RichText::new(format!("Outline ({})", symbols.len()))
                .size(self.settings.font_size * FONT_SCALE_SUBHEADING)
                .strong(),
        )
        .default_open(self.viewer.show_outline);
        let accent = self.semantic.accent;
        let outline_resp = outline_header.show(ui, |ui| {
            let mut scroll_to: Option<usize> = None;
            // Rows are single-line (truncated) small labels, so the list can be
            // virtualised: a large file has hundreds of symbols and the outline
            // shows about ten of them at a time.
            let row_height = ui.text_style_height(&egui::TextStyle::Small);
            egui::ScrollArea::vertical()
                .id_salt("outline_scroll")
                .max_height(200.0)
                .show_rows(ui, row_height, symbols.len(), |ui, range| {
                    for sym in &symbols[range] {
                        let indent = sym.depth as f32 * 12.0;
                        ui.horizontal(|ui| {
                            ui.add_space(indent);
                            ui.label(
                                egui::RichText::new(sym.kind.icon())
                                    .monospace()
                                    .small()
                                    .color(accent),
                            );
                            let kind_label = sym.kind.label();
                            let label: std::borrow::Cow<str> = if kind_label.is_empty() {
                                std::borrow::Cow::Borrowed(&sym.name)
                            } else {
                                std::borrow::Cow::Owned(format!("{} {}", kind_label, sym.name))
                            };
                            if ui
                                .add(
                                    egui::Label::new(egui::RichText::new(label.as_ref()).small())
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                )
                                .clicked()
                            {
                                scroll_to = Some(sym.line);
                            }
                        });
                    }
                });
            scroll_to
        });
        self.viewer.show_outline = outline_resp.fully_open();
        if let Some(line) = outline_resp.body_returned.flatten() {
            self.viewer.scroll_to_line = Some(line);
        }

        ui.separator();
    }

    /// Render the git log collapsible section.
    fn render_git_log_section(&mut self, ui: &mut egui::Ui) {
        let ahead_label = if self.git.ahead_of_remote > 0 {
            format!(" [+{}]", self.git.ahead_of_remote)
        } else {
            String::new()
        };
        let log_name = match self.settings.vcs_backend {
            VcsBackend::Jj => "jj Log",
            VcsBackend::Git => "Git Log",
        };
        let header_text = format!(
            "{} ({}/{}){}",
            log_name,
            self.git.commit_history.len(),
            self.git.commit_history_total,
            ahead_label
        );
        ui.horizontal(|ui| {
            let header_resp = egui::CollapsingHeader::new(
                egui::RichText::new(&header_text)
                    .size(self.settings.font_size * FONT_SCALE_SUBHEADING)
                    .strong(),
            )
            .default_open(self.git.show_log)
            .show(ui, |_ui| {});
            self.git.show_log = header_resp.fully_open();

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("\u{1F4CA}")
                    .on_hover_text("Open full graph view")
                    .clicked()
                {
                    self.open_graph_view();
                }
            });
        });

        if self.git.show_log {
            let result = self.render_git_log_entries(ui);
            if let Some((full_hash, message, body, author)) = result {
                self.open_commit_diff_review(&full_hash, &message, body, &author);
            }
        }
    }

    fn open_graph_view(&mut self) {
        // Clear competing central overlays first; the dispatch in
        // should_render_central_overlay checks show_graph_view last, so an active
        // settings/log/diff/agent/workflow overlay would otherwise preempt it.
        self.dismiss_central_overlays();
        self.git.show_graph_view = true;
        self.git.graph_view_limit = 100;
        self.git.graph_view_exhausted = false;
        self.git.graph_view_last_load = None;
        self.reload_graph_view_history();
    }

    pub(in crate::app) fn reload_graph_view_history(&mut self) {
        let limit = self.git.graph_view_limit;
        match self.settings.vcs_backend {
            VcsBackend::Jj => {
                let jj_path = &self.settings.jj_cli_path;
                self.git.graph_view_commits =
                    crate::jj::jj_read_commit_history(&self.project_root, limit, jj_path);
            }
            VcsBackend::Git => {
                self.git.graph_view_commits =
                    crate::git::read_commit_history(&self.project_root, limit);
            }
        }
        // Fewer commits than asked for means the walk hit the root: there is
        // nothing left to load, so stop the auto-load-more from re-walking.
        self.git.graph_view_exhausted = self.git.graph_view_commits.len() < limit;
        self.git.graph_view_last_load = Some(std::time::Instant::now());
        let (rows, max_lanes) = crate::git::graph::compute_graph(&self.git.graph_view_commits);
        self.git.graph_view_rows = rows;
        self.git.graph_view_max_lanes = max_lanes;
    }

    /// Grow the graph view's window, at most once per
    /// [`GRAPH_VIEW_LOAD_MORE_INTERVAL`].
    ///
    /// The auto-load-more trigger is "the viewport is near the bottom", which
    /// stays true for every frame after a load completes. Unthrottled, that
    /// meant a full libgit2 revwalk plus graph layout *per frame* — quadratic
    /// work and visible stutter for anyone parked at the bottom of a large
    /// repository.
    pub(in crate::app) fn maybe_load_more_graph_view_history(&mut self) {
        if self.git.graph_view_exhausted {
            return;
        }
        let recent = self
            .git
            .graph_view_last_load
            .is_some_and(|t| t.elapsed() < GRAPH_VIEW_LOAD_MORE_INTERVAL);
        if recent {
            return;
        }
        self.git.graph_view_limit += 100;
        self.reload_graph_view_history();
    }

    /// Render individual commit entries inside the git log scroll area.
    fn render_git_log_entries(
        &mut self,
        ui: &mut egui::Ui,
    ) -> Option<(String, String, String, String)> {
        let mut clicked_commit: Option<(String, String, String, String)> = None;
        let mut load_more = false;

        // Precompute graph column width: each lane = 12px, cap at 6 lanes.
        let lane_width = 12.0_f32;
        let visible_lanes = self.git.graph_max_lanes.clamp(1, 6);
        // Cast bool→u8 first: Rust does not allow direct bool→f32 casts.
        let extra_for_ellipsis = (self.git.graph_max_lanes > 6) as u8 as f32;
        let graph_col_width = (visible_lanes as f32 + extra_for_ellipsis + 0.5) * lane_width;

        // Compute branch lineage highlight from previous frame's hovered row.
        let lineage = self
            .git
            .hovered_graph_row
            .and_then(|row| graph_helpers::compute_branch_lineage(&self.git.graph_rows, row));

        egui::ScrollArea::vertical()
            .id_salt("git_log_scroll")
            .show(ui, |ui| {
                let avail_width = ui.available_width();
                let char_width = self.settings.font_size * 0.52;
                let hash_prefix_len = 8;
                let text_avail = avail_width - graph_col_width - 4.0;
                let max_msg_chars = ((text_avail / char_width) as usize)
                    .saturating_sub(hash_prefix_len)
                    .max(10);
                let ahead = self.git.ahead_of_remote;
                let mut new_hovered: Option<usize> = None;
                for (idx, commit) in self.git.commit_history.iter().enumerate() {
                    let is_unpushed = idx < ahead;
                    let graph_row = self.git.graph_rows.get(idx);
                    let highlight_lane = lineage
                        .as_ref()
                        .filter(|l| l.rows.get(idx).copied().unwrap_or(false))
                        .map(|l| l.lane);
                    let (clicked, hovered) = render_commit_row(
                        ui,
                        &CommitRowParams {
                            commit,
                            is_unpushed,
                            max_msg_chars,
                            graph_row,
                            graph_col_width,
                            lane_width,
                            semantic: &self.semantic,
                            highlight_lane,
                            any_highlight_active: lineage.is_some(),
                        },
                    );
                    if clicked {
                        clicked_commit = Some((
                            commit.full_hash.clone(),
                            commit.message.clone(),
                            commit.body.clone(),
                            commit.author.clone(),
                        ));
                    }
                    if hovered {
                        new_hovered = Some(idx);
                    }
                }
                self.git.hovered_graph_row = new_hovered;
                if self.git.commit_history.len() == self.git.commit_history_limit {
                    ui.add_space(4.0);
                    if ui
                        .button(
                            egui::RichText::new("Load More\u{2026}")
                                .small()
                                .color(ui.visuals().hyperlink_color),
                        )
                        .clicked()
                    {
                        load_more = true;
                    }
                }
            });
        if load_more {
            self.git.commit_history_limit += 10;
            self.reload_commit_history();
        }
        clicked_commit
    }

    /// Open a diff review for the given commit.
    pub(in crate::app) fn open_commit_diff_review(
        &mut self,
        full_hash: &str,
        message: &str,
        body: String,
        author: &str,
    ) {
        let short_hash = &full_hash[..7.min(full_hash.len())];
        let diff_text = match vcs_dispatch::get_commit_diff(
            &self.settings.vcs_backend,
            &self.settings.jj_cli_path,
            &self.project_root,
            full_hash,
        ) {
            Some(d) => d,
            None => {
                self.set_status_message(format!("Failed to load diff for commit {}", short_hash));
                return;
            }
        };
        let parsed = diff_view::parse_unified_diff(&diff_text);
        let cue_text = if body.len() > message.len() {
            body
        } else {
            format!("{} {}", short_hash, message)
        };
        self.dismiss_central_overlays();
        self.diff_review = Some(DiffReview {
            cue_id: 0,
            diff: diff_text,
            cue_text,
            commit_hash: Some(full_hash.to_string()),
            commit_author: Some(author.to_string()),
            parsed,
            view_mode: DiffViewMode::Inline,
            read_only: true,
            collapsed_files: HashSet::new(),
            prompt_expanded: false,
            reply_text: String::new(),
            search_active: false,
            search_query: String::new(),
            search_matches: Vec::new(),
            search_current: None,
            staging: None,
        });
    }

    fn render_file_entry(ui: &mut egui::Ui, entry: &FileEntry, ctx: &mut FileTreeCtx<'_>) {
        if entry.is_dir {
            Self::render_dir_entry(ui, entry, ctx);
        } else {
            Self::render_file_leaf_entry(ui, entry, ctx);
        }
    }

    /// Render a directory entry row (disclosure triangle, name, context menu, children).
    fn render_dir_entry(ui: &mut egui::Ui, entry: &FileEntry, ctx: &mut FileTreeCtx<'_>) {
        let indent = ctx.depth as f32 * 16.0;
        let is_expanded = ctx.expanded.contains(&entry.path);
        let dir_has_dirty = ctx.dirty_dirs.contains(&entry.path);

        let (row_rect, response) = allocate_tree_row(ui);
        paint_hover_highlight(ui, &response, row_rect);

        // Disclosure triangle
        let triangle = if is_expanded { "\u{25BC}" } else { "\u{25B6}" };
        let text_pos = row_rect.left_center() + egui::vec2(indent, 0.0);
        ui.painter().text(
            egui::pos2(text_pos.x + 6.0, text_pos.y),
            egui::Align2::LEFT_CENTER,
            triangle,
            egui::FontId::proportional(10.0),
            ui.visuals().weak_text_color(),
        );

        // Directory name
        let name_color = entry_name_color(ui, entry.is_ignored, dir_has_dirty, ctx.semantic);
        let name_rect = ui.painter().text(
            egui::pos2(text_pos.x + 20.0, text_pos.y),
            egui::Align2::LEFT_CENTER,
            &entry.name,
            egui::FontId::proportional(ctx.font_size),
            name_color,
        );

        if entry.is_symlink {
            paint_symlink_badge(ui, name_rect, ctx.font_size);
        }

        if response.clicked() {
            if is_expanded {
                ctx.expanded.remove(&entry.path);
            } else {
                ctx.expanded.insert(entry.path.clone());
            }
        }

        render_dir_context_menu(
            &response,
            entry,
            ctx.project_root,
            ctx.semantic,
            ctx.action,
            ctx.status_msg,
        );

        if is_expanded {
            let child_depth = ctx.depth + 1;
            let prev_depth = ctx.depth;
            ctx.depth = child_depth;
            for child in &entry.children {
                Self::render_file_entry(ui, child, ctx);
            }
            ctx.depth = prev_depth;
        }
    }

    /// Render a file (leaf) entry row (name, git badge, context menu).
    fn render_file_leaf_entry(ui: &mut egui::Ui, entry: &FileEntry, ctx: &mut FileTreeCtx<'_>) {
        let indent = ctx.depth as f32 * 16.0;
        let is_selected = ctx.current_file.as_ref() == Some(&entry.path);
        let rel = entry
            .path
            .strip_prefix(ctx.project_root)
            .unwrap_or(&entry.path)
            .to_string_lossy()
            .replace('\\', "/");
        let status_letter = ctx.dirty_files.get(&rel).copied();

        let (row_rect, response) = allocate_tree_row(ui);

        if is_selected {
            ui.painter()
                .rect_filled(row_rect, 0, ctx.semantic.selection_bg());
        }
        if !is_selected {
            paint_hover_highlight(ui, &response, row_rect);
        }

        // File name
        let name_color =
            entry_name_color(ui, entry.is_ignored, status_letter.is_some(), ctx.semantic);
        let text_pos = row_rect.left_center() + egui::vec2(indent + 20.0, 0.0);
        let name_rect = ui.painter().text(
            text_pos,
            egui::Align2::LEFT_CENTER,
            &entry.name,
            egui::FontId::proportional(ctx.font_size),
            name_color,
        );

        if entry.is_symlink {
            paint_symlink_badge(ui, name_rect, ctx.font_size);
        }

        paint_git_status_badge(ui, row_rect, status_letter, ctx.semantic);

        if response.clicked() {
            *ctx.action = Some(FileTreeAction::Open(entry.path.clone()));
        }

        render_file_context_menu(
            &response,
            entry,
            &rel,
            ctx.semantic,
            ctx.action,
            ctx.status_msg,
        );
    }
}

// ---------------------------------------------------------------------------
// Git graph rendering helpers
// ---------------------------------------------------------------------------

/// Parameters for rendering a single commit row.
struct CommitRowParams<'a> {
    commit: &'a crate::git::CommitInfo,
    is_unpushed: bool,
    max_msg_chars: usize,
    graph_row: Option<&'a crate::git::graph::GraphRow>,
    graph_col_width: f32,
    lane_width: f32,
    semantic: &'a SemanticColors,
    highlight_lane: Option<usize>,
    any_highlight_active: bool,
}

fn render_commit_row(ui: &mut egui::Ui, params: &CommitRowParams<'_>) -> (bool, bool) {
    let is_dark = params.semantic.is_dark();
    let lane_colors = params.semantic.lane_colors();
    let row_height = ui.text_style_height(&egui::TextStyle::Small) + 4.0;
    let full_width = ui.available_width();

    // Allocate full row for click detection.
    let (row_rect, response) =
        ui.allocate_exact_size(egui::vec2(full_width, row_height), egui::Sense::click());

    graph_helpers::paint_graph_row_background(
        ui,
        row_rect,
        response.hovered(),
        is_dark,
        params.highlight_lane,
    );

    // Paint graph column.
    if let Some(graph) = params.graph_row {
        let gctx = GraphPaintCtx {
            graph_left: row_rect.left(),
            lane_width: params.lane_width,
            base_line_width: 1.5,
            dot_radius: 3.0,
            ellipsis_font_size: row_height * 0.7,
            max_visible_lanes: 6,
            lane_colors: &lane_colors,
            highlight_lane: params.highlight_lane,
            any_highlight_active: params.any_highlight_active,
        };
        graph_helpers::paint_graph_column(ui, row_rect, graph, &gctx);
    }

    // Paint commit text to the right of the graph column.
    let text_x = row_rect.left() + params.graph_col_width + 2.0;
    let text_y = row_rect.center().y;

    let msg_budget = params.max_msg_chars.max(10);
    let msg = if params.commit.message.len() > msg_budget + 3 {
        format!(
            "{}...",
            super::super::truncate_str(&params.commit.message, msg_budget)
        )
    } else {
        params.commit.message.clone()
    };
    let dot = if params.is_unpushed { "\u{25CF} " } else { "" };
    let label = format!("{}{} {}", dot, params.commit.short_hash, msg);

    let text_color = commit_text_color(ui, params);

    let label_font = egui::FontId::monospace(ui.text_style_height(&egui::TextStyle::Small) * 0.85);
    ui.painter().text(
        egui::pos2(text_x, text_y),
        egui::Align2::LEFT_CENTER,
        &label,
        label_font.clone(),
        text_color,
    );

    // Branch/tag labels as colored badges.
    graph_helpers::paint_commit_badges(
        ui,
        params.commit,
        text_x,
        text_y,
        &label,
        &label_font,
        text_color,
        &lane_colors,
        params.semantic.warning,
    );

    // Hover tooltip.
    let hover_text = graph_helpers::format_commit_hover(params.commit, params.is_unpushed, false);
    let hovered = response.hovered();
    let response = response.on_hover_text(hover_text);

    (response.clicked(), hovered)
}

fn commit_text_color(ui: &egui::Ui, params: &CommitRowParams<'_>) -> egui::Color32 {
    if params.commit.is_working_copy {
        params.semantic.accent
    } else if params.is_unpushed {
        ui.visuals().warn_fg_color
    } else {
        ui.visuals().text_color()
    }
}

// ---------------------------------------------------------------------------
// Free helper functions for file tree rendering (extracted to reduce complexity)
// ---------------------------------------------------------------------------

/// Allocate a full-width clickable row for a file tree entry.
pub(super) fn allocate_tree_row(ui: &mut egui::Ui) -> (egui::Rect, egui::Response) {
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
    let available_width = ui.available_width();
    ui.allocate_exact_size(
        egui::vec2(available_width, row_height),
        egui::Sense::click(),
    )
}

/// Paint a hover highlight behind a tree row if hovered.
pub(super) fn paint_hover_highlight(
    ui: &egui::Ui,
    response: &egui::Response,
    row_rect: egui::Rect,
) {
    if response.hovered() {
        let hover = if ui.visuals().dark_mode {
            egui::Color32::from_white_alpha(15)
        } else {
            egui::Color32::from_black_alpha(12)
        };
        ui.painter().rect_filled(row_rect, 0, hover);
    }
}

/// Determine the display color for a file or directory name.
pub(super) fn entry_name_color(
    ui: &egui::Ui,
    is_ignored: bool,
    is_dirty: bool,
    semantic: &SemanticColors,
) -> egui::Color32 {
    if is_ignored {
        ui.visuals().weak_text_color()
    } else if is_dirty {
        semantic.warning
    } else {
        ui.visuals().text_color()
    }
}

/// Paint a git status badge character right-aligned in the row.
pub(super) fn paint_git_status_badge(
    ui: &egui::Ui,
    row_rect: egui::Rect,
    status_letter: Option<char>,
    semantic: &SemanticColors,
) {
    if let Some(letter) = status_letter {
        let badge_color = match letter {
            'D' => semantic.danger,
            'A' | '?' => semantic.success,
            _ => semantic.warning,
        };
        let badge_text = format!("{}", letter);
        let badge_pos = egui::pos2(row_rect.right() - 14.0, row_rect.center().y);
        ui.painter().text(
            badge_pos,
            egui::Align2::CENTER_CENTER,
            &badge_text,
            egui::FontId::monospace(10.0),
            badge_color,
        );
    }
}

/// Paint a small "link" glyph just after a symlinked entry's name to mark it
/// as a symbolic link (to a file or directory).
pub(super) fn paint_symlink_badge(ui: &egui::Ui, name_rect: egui::Rect, font_size: f32) {
    let pos = egui::pos2(name_rect.right() + 6.0, name_rect.center().y);
    ui.painter().text(
        pos,
        egui::Align2::LEFT_CENTER,
        "\u{1F517}", // 🔗
        egui::FontId::proportional((font_size - 2.0).max(8.0)),
        ui.visuals().weak_text_color(),
    );
}

/// Render the context menu for a directory entry.
fn render_dir_context_menu(
    response: &egui::Response,
    entry: &FileEntry,
    project_root: &Path,
    semantic: &SemanticColors,
    action: &mut Option<FileTreeAction>,
    status_msg: &mut Option<String>,
) {
    let entry_path = entry.path.clone();
    let rel_path = entry_path
        .strip_prefix(project_root)
        .unwrap_or(&entry_path)
        .to_string_lossy()
        .to_string();
    let is_ignored = entry.is_ignored;

    response.context_menu(|ui| {
        render_copy_path_items(ui, &entry_path, &rel_path, status_msg);
        ui.separator();
        render_reveal_open_terminal_items(ui, &entry_path, &entry_path, status_msg);
        ui.separator();
        render_file_mutation_items(ui, &entry_path, is_ignored, true, semantic, action);
    });
}

/// Render the context menu for a file entry.
fn render_file_context_menu(
    response: &egui::Response,
    entry: &FileEntry,
    rel: &str,
    semantic: &SemanticColors,
    action: &mut Option<FileTreeAction>,
    status_msg: &mut Option<String>,
) {
    let entry_path = entry.path.clone();
    let rel_clone = rel.to_string();
    let parent_dir = entry_path.parent().unwrap_or(&entry_path).to_path_buf();
    let is_ignored = entry.is_ignored;

    response.context_menu(|ui| {
        render_copy_path_items(ui, &entry_path, &rel_clone, status_msg);
        ui.separator();
        render_reveal_open_terminal_items(ui, &entry_path, &parent_dir, status_msg);
        ui.separator();
        render_file_mutation_items(ui, &entry_path, is_ignored, false, semantic, action);
    });
}

fn render_file_mutation_items(
    ui: &mut egui::Ui,
    entry_path: &Path,
    is_ignored: bool,
    is_dir: bool,
    semantic: &SemanticColors,
    action: &mut Option<FileTreeAction>,
) {
    if !is_ignored && ui.button("Add to .gitignore").clicked() {
        *action = Some(FileTreeAction::AddToGitignore(entry_path.to_path_buf()));
        ui.close();
    }
    if ui.button("Rename\u{2026}").clicked() {
        *action = Some(FileTreeAction::RenameStart(entry_path.to_path_buf()));
        ui.close();
    }
    let delete_label = if is_dir {
        "Delete Directory\u{2026}"
    } else {
        "Delete File\u{2026}"
    };
    if ui
        .button(egui::RichText::new(delete_label).color(semantic.danger))
        .clicked()
    {
        *action = Some(FileTreeAction::Delete(entry_path.to_path_buf(), is_dir));
        ui.close();
    }
}

/// Render "Copy Path", "Copy Relative Path", "Copy Name", and (for files) "Copy Contents".
fn render_copy_path_items(
    ui: &mut egui::Ui,
    abs_path: &Path,
    rel_path: &str,
    status_msg: &mut Option<String>,
) {
    if ui.button("Copy Name").clicked() {
        let name = abs_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        ui.ctx().copy_text(name.clone());
        *status_msg = Some("Name copied".into());
        ui.close();
    }
    if ui.button("Copy Path").clicked() {
        let path = abs_path.to_string_lossy().to_string();
        ui.ctx().copy_text(path);
        *status_msg = Some("Path copied".into());
        ui.close();
    }
    if ui.button("Copy Relative Path").clicked() {
        ui.ctx().copy_text(rel_path.to_string());
        *status_msg = Some("Relative path copied".into());
        ui.close();
    }
    render_copy_contents_item(ui, abs_path, status_msg);
}

struct CopyContentsState {
    too_large: bool,
    likely_binary: bool,
}

impl CopyContentsState {
    fn enabled(&self) -> bool {
        !self.too_large && !self.likely_binary
    }

    fn label(&self) -> &'static str {
        if self.too_large {
            "Copy Contents (file too large)"
        } else if self.likely_binary {
            "Copy Contents (binary file)"
        } else {
            "Copy Contents"
        }
    }
}

fn render_copy_contents_item(ui: &mut egui::Ui, abs_path: &Path, status_msg: &mut Option<String>) {
    if !abs_path.is_file() {
        return;
    }

    let state = copy_contents_state(ui, abs_path);
    if ui
        .add_enabled(state.enabled(), egui::Button::new(state.label()))
        .clicked()
    {
        copy_file_contents(ui, abs_path, status_msg);
        ui.close();
    }
}

fn copy_contents_state(ui: &egui::Ui, abs_path: &Path) -> CopyContentsState {
    let cache_id = egui::Id::new(("copy_contents_cache", abs_path));
    if let Some((too_large, likely_binary)) = ui.data(|d| d.get_temp(cache_id)) {
        return CopyContentsState {
            too_large,
            likely_binary,
        };
    }

    const MAX_COPY_SIZE: u64 = 10 * 1024 * 1024;
    let file_size = std::fs::metadata(abs_path).map(|m| m.len()).unwrap_or(0);
    let state = CopyContentsState {
        too_large: file_size > MAX_COPY_SIZE,
        likely_binary: is_likely_binary(abs_path),
    };
    ui.data_mut(|d| d.insert_temp(cache_id, (state.too_large, state.likely_binary)));
    state
}

fn copy_file_contents(ui: &egui::Ui, abs_path: &Path, status_msg: &mut Option<String>) {
    match std::fs::read_to_string(abs_path) {
        Ok(contents) => {
            ui.ctx().copy_text(contents);
            *status_msg = Some("File contents copied".into());
        }
        Err(err) => {
            *status_msg = Some(format!("Failed to read file: {err}"));
        }
    }
}

fn is_likely_binary(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    use std::io::Read;
    let mut buf = [0u8; 8192];
    let n = match file.take(8192).read(&mut buf) {
        Ok(n) => n,
        Err(_) => return false,
    };
    buf[..n].contains(&0)
}

/// Render "Reveal in File Manager" and "Open in Terminal" context menu items.
fn render_reveal_open_terminal_items(
    ui: &mut egui::Ui,
    reveal_path: &Path,
    terminal_path: &Path,
    status_msg: &mut Option<String>,
) {
    let reveal_label = if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(target_os = "windows") {
        "Reveal in Explorer"
    } else {
        "Reveal in File Manager"
    };

    if ui.button(reveal_label).clicked() {
        match spawn_reveal(reveal_path) {
            Ok(_) => ui.close(),
            Err(e) => {
                *status_msg = Some(format!("Failed to reveal: {e}"));
            }
        }
    }
    if ui.button("Open in Terminal").clicked() {
        match spawn_terminal(terminal_path) {
            Ok(_) => ui.close(),
            Err(e) => {
                *status_msg = Some(format!("Failed to open terminal: {e}"));
            }
        }
    }
}

/// Open the system file manager to reveal the given path.
pub(super) fn spawn_reveal(path: &Path) -> std::io::Result<std::process::Child> {
    if cfg!(target_os = "macos") {
        if path.is_file() {
            std::process::Command::new("open")
                .arg("-R")
                .arg(path)
                .spawn()
        } else {
            std::process::Command::new("open").arg(path).spawn()
        }
    } else if cfg!(target_os = "windows") {
        if path.is_file() {
            std::process::Command::new("explorer")
                .arg(format!("/select,\"{}\"", path.display()))
                .spawn()
        } else {
            std::process::Command::new("explorer").arg(path).spawn()
        }
    } else {
        // Linux / other: xdg-open on the parent directory for files
        let target = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        std::process::Command::new("xdg-open").arg(target).spawn()
    }
}

/// Open a terminal emulator at the given directory.
fn spawn_terminal(dir: &Path) -> std::io::Result<std::process::Child> {
    if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .args(["-a", "Terminal"])
            .arg(dir)
            .spawn()
    } else if cfg!(target_os = "windows") {
        // Try Windows Terminal first, fall back to cmd.exe
        std::process::Command::new("wt")
            .arg("-d")
            .arg(dir)
            .spawn()
            .or_else(|_| {
                std::process::Command::new("cmd.exe")
                    .args(["/C", "start", "cmd.exe"])
                    .current_dir(dir)
                    .spawn()
            })
    } else {
        // Linux: try common terminals in order of preference
        std::process::Command::new("gnome-terminal")
            .arg(format!("--working-directory={}", dir.display()))
            .spawn()
            .or_else(|_| {
                std::process::Command::new("konsole")
                    .arg(format!("--workdir={}", dir.display()))
                    .spawn()
            })
            .or_else(|_| {
                std::process::Command::new("x-terminal-emulator")
                    .current_dir(dir)
                    .spawn()
            })
            .or_else(|_| std::process::Command::new("xdg-open").arg(dir).spawn())
    }
}
