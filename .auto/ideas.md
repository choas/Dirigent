# Ideas backlog

- Startup: `FileTree::scan` (2 ms on the fixture, more on big trees with gitignore checks per entry) could arrive via `file_tree_rx`; `Database::open` + migrations is 3-4 ms; cold settings load 7 ms (five `which` lookups + trust store).
- Side-by-side diff rows (Grid per hunk) are not culled; the inline path is.
- Tooltip spam: measured and discarded as ~1% (see prompt.md); the patch `expG_hover_gate.patch` in the session scratchpad applies cleanly if the settings page or large cue pools ever become hot.
- `REPAINT_SLOW` (500 ms) while running could become 1 s now that the worker wakes the UI; unmeasurable with the lava lamp on (also 500 ms), benefits users with the animation off.
- Dino (50 ms) / thunderdome (30 ms) / jujutsu (100 ms) request intervals ignore the predicted_dt subtraction like the heartbeat did; compensate or raise floors.
- First file open per process costs ~100 ms (syntect syntax set load): pre-warm on a background thread at startup.
- Status bar clones `GitInfo` and formats the status summary every frame; menu/repo/status/prompt panels plus egui overhead are ~80 us of every frame.
- `prompt_typing`: 3 frames per keystroke (egui); nothing app-side found.
- Diff review: fold in `expB_diff_no_clone.patch` (no per-frame clone of the parsed diff) when large diffs are benchmarked.
- Heartbeat strip at 16 Hz is the largest remaining by-design frame source while a run's log is open (132 frames per 8 s); 10 Hz would save another ~3% at the cost of a visibly steppier scroll.
- `git worktree list` and `git diff` are still subprocesses on the background refresh; git2 equivalents would cut process spawns (proc_cpu), not UI time.
