use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use eframe::egui;

use super::symbols;
use super::{DirigentApp, ELAPSED_REPAINT, FS_RESCAN_DEBOUNCE, LOG_SYNC_INTERVAL, REPAINT_SLOW};
use crate::settings;

/// Beyond this many buffered rename paths, pairing old and new names is
/// unreliable and the plain file-tree rescan takes over.
const MAX_PAIRED_RENAMES: usize = 64;

/// Find the new path a renamed-away `old` path most likely moved to, among
/// the paths that appeared in the same batch of rename events: a unique
/// candidate with the same file name (moved), else a unique candidate in the
/// same directory (renamed in place), else the only candidate there is.
fn find_rename_target(old: &Path, candidates: &[PathBuf]) -> Option<PathBuf> {
    let candidates: Vec<&PathBuf> = candidates.iter().filter(|c| c.as_path() != old).collect();
    let same_name: Vec<&&PathBuf> = candidates
        .iter()
        .filter(|c| c.file_name() == old.file_name())
        .collect();
    if let [only] = same_name[..] {
        return Some((*only).clone());
    }
    let same_parent: Vec<&&PathBuf> = candidates
        .iter()
        .filter(|c| c.parent() == old.parent())
        .collect();
    if let [only] = same_parent[..] {
        return Some((*only).clone());
    }
    if let [only] = candidates[..] {
        return Some(only.clone());
    }
    None
}

impl DirigentApp {
    /// Re-read settings from disk (the file may have been changed externally by Claude Code).
    /// Only applies the new settings (and triggers a theme re-apply) if they actually differ
    /// from the current in-memory state, to avoid unnecessary theme resets on unrelated FS changes.
    pub(super) fn reload_settings_from_disk(&mut self) {
        let settings_load = settings::load_settings(&self.project_root);
        // Surface (or clear) the trust prompt before the equality short-circuit
        // below: when unapproved execution-capable fields appear in the file,
        // the *stripped* settings can equal the current in-memory state even
        // though the user still has to see the approval dialog.
        self.update_pending_trust(settings_load.pending_trust);
        if let Some(warning) = settings_load.warning {
            self.set_status_message(warning);
        }
        let new_settings = settings_load.settings;

        // Compare ignoring in-memory-only fields (recent_repos may differ from disk)
        let mut current_cmp = self.settings.clone();
        let mut new_cmp = new_settings.clone();
        current_cmp.recent_repos = Vec::new();
        new_cmp.recent_repos = Vec::new();

        let current_json = serde_json::to_string(&current_cmp).unwrap_or_default();
        let new_json = serde_json::to_string(&new_cmp).unwrap_or_default();

        if current_json == new_json {
            return;
        }

        let recent_repos = self.settings.recent_repos.clone();
        let auto_commit = self.settings.auto_commit;
        let old_backend = self.settings.vcs_backend.clone();
        self.settings = new_settings;
        self.settings.recent_repos = recent_repos;
        self.settings.auto_commit = auto_commit;
        self.needs_theme_apply = true;
        if self.settings.vcs_backend != old_backend {
            self.git.history_cache_key = (String::new(), 0);
            self.reload_git_info();
            self.reload_commit_history();
            self.reload_worktrees();
        }
    }

    /// Update the settings-trust prompt state after a reload from disk.
    fn update_pending_trust(&mut self, pending: Option<crate::settings::PendingTrust>) {
        match pending {
            Some(p) => {
                // Don't re-prompt for a field set the user already declined
                // this session; a changed file produces a new hash and prompts.
                if self.declined_trust_hash.as_deref() != Some(p.hash.as_str()) {
                    self.pending_trust = Some(p);
                }
            }
            None => {
                self.pending_trust = None;
                self.declined_trust_hash = None;
            }
        }
    }

    /// Handle filesystem changes: rescan file tree, reload tabs, trigger agents.
    pub(super) fn handle_fs_changes(&mut self) {
        // Apply background VCS refreshes (see `spawn_git_refresh`); a result
        // for a project we have since switched away from is dropped.
        while let Ok(refresh) = self.git_status_rx.try_recv() {
            if refresh.root != self.project_root || refresh.seq < self.git_refresh_applied {
                continue;
            }
            self.git_refresh_applied = refresh.seq;
            self.git.dirty_files = refresh.dirty_files;
            self.git
                .selected_files
                .retain(|f| self.git.dirty_files.contains_key(f));
            self.git.recompute_dirty_dirs(&self.project_root);
            self.git.ahead_of_remote = refresh.ahead_of_remote;
            self.git.diff_lines = refresh.diff_lines;
            if let Some(worktrees) = refresh.worktrees {
                self.git.worktrees = worktrees;
            }
        }

        // Poll for async PR detection result
        if let super::AsyncPoll::Ready(result) = self.git.pr_detect_op.poll() {
            if let Some((number, url)) = result {
                self.git.pr_number = Some(number);
                self.git.pr_url = Some(url);
            } else {
                self.git.pr_number = None;
                self.git.pr_url = None;
            }
        }

        let fs_ready = self.fs_changed.load(Ordering::Relaxed)
            && self.last_fs_rescan.elapsed() >= FS_RESCAN_DEBOUNCE;
        if !fs_ready {
            return;
        }
        self.fs_changed.store(false, Ordering::Relaxed);
        self.last_fs_rescan = std::time::Instant::now();
        self.reload_file_tree();
        self.spawn_git_refresh(false);
        if !self.dialogs.is_open(super::DialogId::Settings) {
            self.reload_settings_from_disk();
        }
        self.remap_renamed_tabs();
        self.reload_open_tabs();
        self.inbox_files = self.scan_and_filter_inbox();
        self.trigger_agents_for(&crate::agents::AgentTrigger::OnFileChange, None, "");
    }

    /// Recompute dirty files, the ahead-of-remote count and the changed-line
    /// map on a background thread. `git status` plus a `git diff` subprocess
    /// take tens of milliseconds even on a small repository, which used to
    /// stall the frame on every debounced file change. The result arrives
    /// through `git_status_rx` and is applied in [`Self::handle_fs_changes`].
    pub(super) fn spawn_git_refresh(&self, with_worktrees: bool) {
        let root = self.project_root.clone();
        let backend = self.settings.vcs_backend.clone();
        let jj_path = self.settings.jj_cli_path.clone();
        let tx = self.git_status_tx.clone();
        let ctx = Arc::clone(&self.egui_ctx);
        let seq = self.git_refresh_seq.get() + 1;
        self.git_refresh_seq.set(seq);
        std::thread::spawn(move || {
            let worktrees = with_worktrees.then(|| match backend {
                crate::settings::VcsBackend::Jj => {
                    crate::jj::jj_list_workspaces(&root, &jj_path).unwrap_or_default()
                }
                crate::settings::VcsBackend::Git => {
                    crate::git::list_worktrees(&root).unwrap_or_default()
                }
            });
            let refresh = super::GitRefresh {
                seq,
                dirty_files: super::vcs_dispatch::get_dirty_files(&backend, &jj_path, &root),
                diff_lines: super::vcs_dispatch::compute_diff_lines(&backend, &jj_path, &root),
                ahead_of_remote: super::vcs_dispatch::get_ahead_of_remote(
                    &backend, &jj_path, &root,
                ),
                worktrees,
                root,
            };
            if tx.send(refresh).is_ok()
                && let Some(ctx) = ctx.get()
            {
                ctx.request_repaint();
            }
        });
    }

    /// Reload all open tabs from disk, notify LSP for changed files, and refresh
    /// in-file search. Returns changed and failed paths.
    pub(super) fn reload_open_tabs_and_notify_lsp(&mut self) -> super::types::TabReloadResult {
        let mut changed = Vec::new();
        let mut failed = Vec::new();
        for tab in &mut self.viewer.tabs {
            match tab.reload_from_disk() {
                Ok(true) => changed.push(tab.file_path.clone()),
                Ok(false) => {}
                Err(e) => failed.push((tab.file_path.clone(), e.to_string())),
            }
        }
        if self.settings.lsp_enabled {
            for path in &changed {
                self.lsp.notify_file_changed(path);
            }
        }
        if self.search.in_file_active && !self.search.in_file_query.is_empty() {
            self.update_search_in_file_matches();
        }
        super::types::TabReloadResult { changed, failed }
    }

    /// Collect formatted problem messages from tabs that no longer exist on disk
    /// and from reload failures, de-duplicating by path.
    pub(super) fn collect_reload_problems(
        tabs: &[super::types::TabState],
        result: &super::types::TabReloadResult,
    ) -> Vec<String> {
        let mut seen: HashSet<&PathBuf> = HashSet::new();
        let mut problems: Vec<String> = Vec::new();
        for tab in tabs {
            if !tab.file_path.is_file()
                && let Some(name) = tab.file_path.file_name()
            {
                seen.insert(&tab.file_path);
                problems.push(format!("{} (deleted)", name.to_string_lossy()));
            }
        }
        for (path, err) in &result.failed {
            if seen.contains(path) {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            problems.push(format!("{} ({})", name, err));
        }
        problems
    }

    /// Force-reload all open tabs from disk (bypassing mtime cache), closing
    /// tabs for deleted files. Used after branch switches.
    pub(super) fn force_reload_open_tabs(&mut self) {
        for tab in &mut self.viewer.tabs {
            tab.last_mtime = None;
        }
        self.reload_open_tabs();
    }

    /// Remap open tabs whose files were renamed on disk (e.g. `mv` in a
    /// terminal) to their new paths, so the rename is followed instead of the
    /// tab being closed as deleted. Old and new paths arrive as separate
    /// rename events from the fs watcher; they are paired here by file name,
    /// then by parent directory, then by being the only candidate.
    pub(super) fn remap_renamed_tabs(&mut self) {
        let drained: Vec<PathBuf> = match self.fs_rename_paths.lock() {
            Ok(mut paths) => std::mem::take(&mut *paths),
            Err(_) => return,
        };
        // A mass rename (e.g. an external branch checkout) can't be paired
        // reliably; let the regular rescan handle it.
        if drained.is_empty() || drained.len() > MAX_PAIRED_RENAMES {
            return;
        }
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut appeared_files: Vec<PathBuf> = Vec::new();
        let mut appeared_dirs: Vec<PathBuf> = Vec::new();
        let mut gone: Vec<PathBuf> = Vec::new();
        for path in drained {
            if !seen.insert(path.clone()) {
                continue;
            }
            if path.is_file() {
                appeared_files.push(path);
            } else if path.is_dir() {
                appeared_dirs.push(path);
            } else {
                gone.push(path);
            }
        }
        let mut remaps: Vec<(PathBuf, PathBuf, bool)> = Vec::new();
        for old in &gone {
            let tab_on_old = self.viewer.tabs.iter().any(|t| t.file_path == *old);
            let tab_under_old = self
                .viewer
                .tabs
                .iter()
                .any(|t| t.file_path != *old && t.file_path.starts_with(old));
            if tab_on_old {
                if let Some(new_path) = find_rename_target(old, &appeared_files) {
                    remaps.push((old.clone(), new_path, false));
                }
            } else if tab_under_old && let Some(new_path) = find_rename_target(old, &appeared_dirs)
            {
                remaps.push((old.clone(), new_path, true));
            }
        }
        for (old, new_path, is_dir) in remaps {
            self.update_tabs_after_rename(&old, &new_path, is_dir);
            let old_name = old
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| old.display().to_string());
            let new_display = new_path
                .strip_prefix(&self.project_root)
                .unwrap_or(&new_path)
                .display();
            self.set_status_message(format!("Renamed: {} → {}", old_name, new_display));
        }
    }

    /// Reload content of all open tabs from disk, closing tabs for deleted files.
    pub(super) fn reload_open_tabs(&mut self) {
        let result = self.reload_open_tabs_and_notify_lsp();
        let mut stale_names: Vec<String> = Vec::new();
        let mut stale_indices: Vec<usize> = Vec::new();
        for (i, tab) in self.viewer.tabs.iter().enumerate() {
            if !tab.file_path.exists() {
                if let Some(name) = tab.file_path.file_name() {
                    stale_names.push(name.to_string_lossy().into_owned());
                }
                stale_indices.push(i);
            }
        }
        for &idx in stale_indices.iter().rev() {
            self.viewer.close_tab(idx);
        }
        let mut messages = Vec::new();
        if !stale_names.is_empty() {
            messages.push(format!("Closed (file deleted): {}", stale_names.join(", ")));
        }
        let still_existing_failures: Vec<_> =
            result.failed.iter().filter(|(p, _)| p.exists()).collect();
        if !still_existing_failures.is_empty() {
            let names: Vec<String> = still_existing_failures
                .iter()
                .map(|(p, e)| {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| p.display().to_string());
                    format!("{} ({})", name, e)
                })
                .collect();
            messages.push(format!("Failed to reload: {}", names.join(", ")));
        }
        if !messages.is_empty() {
            self.set_status_message(messages.join("; "));
        }
    }

    /// Poll background receivers for file tree, search, and go-to-definition results.
    pub(super) fn poll_background_results(&mut self) {
        if let Ok(tree) = self.file_tree_rx.try_recv() {
            self.file_tree = Some(tree);
            self.file_tree_scanning = false;
        }
        if let Ok(err_msg) = self.file_tree_error_rx.try_recv() {
            self.file_tree_scanning = false;
            self.set_status_message(err_msg);
        }
        if let Ok(results) = self.search.search_result_rx.try_recv() {
            self.search.in_files_results = results;
            self.search.in_files_searching = false;
        }
        if let Ok((generation, file_path, target_line, msg)) = self.goto_def_rx.try_recv() {
            self.apply_goto_def_result(generation, file_path, target_line, msg);
        }
    }

    /// Process LSP results: definition navigation, document symbol refresh.
    pub(super) fn process_lsp_results(&mut self) {
        self.handle_lsp_definition_result();
        self.update_lsp_document_symbols();
    }

    /// Navigate to an LSP definition result, or fall back to regex search.
    fn handle_lsp_definition_result(&mut self) {
        if let Some((def_path, def_line)) = self.lsp.definition_result.take() {
            self.lsp_goto_def_fallback_word = None;
            if !self.is_within_project_root(&def_path) {
                log::warn!(
                    "[lsp] rejecting definition outside project root: {:?}",
                    def_path
                );
                self.set_status_message("Definition is outside the project".to_string());
                return;
            }
            self.push_nav_history();
            self.load_file(def_path);
            self.viewer.scroll_to_line = Some(def_line);
            self.set_status_message(format!("LSP: definition at line {}", def_line));
            return;
        }
        // If definition completed with no result, fall back to regex
        if !self.lsp.definition_pending
            && let Some(word) = self.lsp_goto_def_fallback_word.take()
        {
            self.goto_definition(&word);
        }
    }

    /// Request and apply document symbols from the LSP for the active tab.
    fn update_lsp_document_symbols(&mut self) {
        if !self.settings.lsp_enabled {
            return;
        }
        let active_idx = match self.viewer.active_tab {
            Some(idx) if idx < self.viewer.tabs.len() => idx,
            _ => return,
        };
        let file_path = self.viewer.tabs[active_idx].file_path.clone();
        if !self.lsp.has_initialized_server_for(&file_path) {
            return;
        }
        if let Some(lsp_syms) = self.lsp.document_symbols.get(&file_path) {
            let converted = symbols::from_lsp_symbols(lsp_syms);
            if !converted.is_empty() {
                self.viewer.tabs[active_idx].symbols = converted;
            }
        } else {
            self.lsp.request_document_symbols(&file_path);
        }
    }

    /// Apply a go-to-definition result if it matches the current generation.
    pub(super) fn apply_goto_def_result(
        &mut self,
        generation: u64,
        file_path: PathBuf,
        target_line: usize,
        msg: String,
    ) {
        if generation != self.goto_def_gen {
            return;
        }
        if target_line > 0 {
            if !self.is_within_project_root(&file_path) {
                log::warn!(
                    "[goto-def] rejecting path outside project root: {:?}",
                    file_path
                );
                self.set_status_message("Definition is outside the project".to_string());
                return;
            }
            self.push_nav_history();
            self.load_file(file_path);
            self.viewer.scroll_to_line = Some(target_line);
        }
        self.set_status_message(msg);
    }

    /// Periodically sync running logs and clean up agent history.
    pub(super) fn sync_logs_and_cleanup(&mut self) {
        let has_active_logs = !self.claude.exec_ids.is_empty() || self.claude.show_log.is_some();
        if has_active_logs && self.claude.last_log_flush.elapsed() >= LOG_SYNC_INTERVAL {
            self.sync_running_logs();
        }
        if self.last_agent_cleanup.elapsed() >= Duration::from_secs(3600) {
            self.last_agent_cleanup = std::time::Instant::now();
            self.db_log(
                "clean up agent run history",
                self.db.cleanup_agent_runs(200, 65536),
            );
        }
    }

    /// Schedule repaint intervals based on current application state.
    pub(super) fn schedule_repaints(&self, ctx: &egui::Context) {
        // While a run is active the worker thread wakes the UI for new output
        // and for the result (see `spawn_provider_thread`); the slow tick only
        // keeps elapsed labels and panic reaping current.
        let has_running = self.cached_has_running_cue;
        if has_running || !self.run_queue.is_empty() {
            ctx.request_repaint_after(REPAINT_SLOW);
        } else if self.fs_changed.load(Ordering::Relaxed) {
            ctx.request_repaint_after(FS_RESCAN_DEBOUNCE);
        }
        if !self.scheduled_runs.is_empty() {
            ctx.request_repaint_after(ELAPSED_REPAINT);
        }
        let has_async_git = self.git.pr.import_op.in_flight()
            || self.git.push_op.in_flight()
            || self.git.pull_op.in_flight()
            || self.git.pr.create_op.in_flight()
            || self.git.pr.notify_op.in_flight();
        if has_async_git {
            ctx.request_repaint_after(REPAINT_SLOW);
        }
        if let Some(delay) = self.next_source_poll_delay() {
            ctx.request_repaint_after(delay);
        }
    }

    /// Compute the earliest next source poll delay.
    pub(super) fn next_source_poll_delay(&self) -> Option<Duration> {
        let mut min_delay = None::<Duration>;
        for s in &self.settings.sources {
            if !s.enabled || s.poll_interval_secs == 0 {
                continue;
            }
            let interval = Duration::from_secs(s.poll_interval_secs);
            let remaining = match self.sources.last_poll.get(&s.name) {
                Some(last) => interval.saturating_sub(last.elapsed()),
                None => Duration::ZERO,
            };
            let clamped = remaining.max(Duration::from_secs(1));
            min_delay = Some(match min_delay {
                Some(cur) => cur.min(clamped),
                None => clamped,
            });
        }
        min_delay
    }
}

#[cfg(test)]
mod tests {
    use super::find_rename_target;
    use std::path::{Path, PathBuf};

    fn paths(items: &[&str]) -> Vec<PathBuf> {
        items.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn rename_in_place_matches_same_parent() {
        let target = find_rename_target(Path::new("/repo/src/a.rs"), &paths(&["/repo/src/b.rs"]));
        assert_eq!(target, Some(PathBuf::from("/repo/src/b.rs")));
    }

    #[test]
    fn move_across_dirs_matches_same_name() {
        let target = find_rename_target(
            Path::new("/repo/src/a.rs"),
            &paths(&["/repo/lib/a.rs", "/repo/src/other.rs", "/repo/src/more.rs"]),
        );
        assert_eq!(target, Some(PathBuf::from("/repo/lib/a.rs")));
    }

    #[test]
    fn single_candidate_matches_as_fallback() {
        let target = find_rename_target(Path::new("/repo/src/a.rs"), &paths(&["/repo/lib/b.rs"]));
        assert_eq!(target, Some(PathBuf::from("/repo/lib/b.rs")));
    }

    #[test]
    fn ambiguous_candidates_match_nothing() {
        let target = find_rename_target(
            Path::new("/repo/src/a.rs"),
            &paths(&["/repo/lib/b.rs", "/repo/docs/c.rs"]),
        );
        assert_eq!(target, None);
    }

    #[test]
    fn old_path_itself_is_not_a_candidate() {
        // Atomic-save editors emit a rename event for a path that still exists.
        let target = find_rename_target(Path::new("/repo/src/a.rs"), &paths(&["/repo/src/a.rs"]));
        assert_eq!(target, None);
    }
}
