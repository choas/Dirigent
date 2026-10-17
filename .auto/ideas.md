# Ideas backlog

- Startup: compute dirty files / diff lines / ahead through `spawn_git_refresh` right after construction instead of synchronously in `load_initial_project_state` (the `git diff` subprocess alone is ~20 ms); `FileTree::scan` could also arrive via `file_tree_rx`.
- Side-by-side diff rows (Grid per hunk) are not culled; the inline path is.
- Tooltip spam: ~50-140 `on_hover_text` calls per frame in the code view make egui request a repaint for 0.5 s after any scroll and cost per-frame CPU; attach tooltips only to the hovered row.
- `REPAINT_SLOW` (500 ms) while running could become 1 s now that the worker wakes the UI; unmeasurable with the lava lamp on (also 500 ms), benefits users with the animation off.
- Dino (50 ms) / thunderdome (30 ms) / jujutsu (100 ms) request intervals ignore the predicted_dt subtraction like the heartbeat did; compensate or raise floors.
- First file open per process costs ~100 ms (syntect syntax set load): pre-warm on a background thread at startup.
- Status bar clones `GitInfo` and formats the status summary every frame; menu/repo/status/prompt panels plus egui overhead are ~80 us of every frame.
- `prompt_typing`: 3 frames per keystroke (egui); nothing app-side found.
- Diff review: fold in `expB_diff_no_clone.patch` (no per-frame clone of the parsed diff) when large diffs are benchmarked.
