# Ideas backlog

- Heartbeat strip: compensate for egui subtracting `predicted_dt` (effective 43 Hz today); target ≤ 20 Hz, and stop requesting repaints when no beat is inside the window.
- `REPAINT_FAST` log polling: the PTY/provider thread could wake the UI via the stored egui context when a chunk arrives, so the 100 ms poll is only needed for the elapsed timer (1 s).
- Status fade: schedule a wake-up at the 4 s mark (`request_repaint_after(remaining)`), fade with `request_repaint_after(~50 ms)` instead of per-frame immediate.
- Text cursor blink: longer on/off or `Visuals::text_cursor.blink = false`; check why egui blinks at ~6 Hz rather than 2 Hz (does the style request repaint at both edges + a safety frame?).
- fs_change: `get_dirty_files` and `find_untracked_files` both run git2 `statuses` with recursive untracked; `compute_diff_lines` shells out to `git diff` and re-reads untracked files; `reload_settings_from_disk` serialises settings twice to compare. Share one status pass, diff only changed files, or move the git part onto the existing background git-status channel (`git_status_rx`).
- Dino (50 ms) / thunderdome (30 ms) / jujutsu (100 ms): make the requested interval consistent with intent (compensate predicted_dt) and consider a 60–100 ms floor.
- Startup: `FileTree::scan` is synchronous in `DirigentApp::new`; the tree could arrive through the existing `file_tree_rx` channel.
- First file open costs ~100 ms per process (syntect syntax set load): pre-warm on a background thread at startup.
- ~137 `on_hover_text` calls per frame in the code view each make egui request a repaint for 0.5 s after any scroll; gate tooltips on `hovered()` or attach them to fewer widgets.
- Per-frame allocations in the cue pool (`group_cues_by_status`, `std::mem::take(&mut self.cues)`), `build_diagnostic_lookup` per frame, `relative_path()` Strings — profile once per-frame cost becomes the bottleneck.
- Diff review / change-set view phases are not in the bench yet.
