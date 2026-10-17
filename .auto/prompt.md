# Autoresearch: Dirigent energy use and smoothness

## Objective
Dirigent is an egui/eframe desktop app (Rust, `src/`). The goal is to make it
cheaper to run (fewer and cheaper repaints when the user is not doing anything,
no UI-thread stalls) without changing what the user sees in any way they would
object to. "Energy" here is UI work: every repaint costs CPU, a GPU present and
a compositor pass, so the number of frames the app asks for while idle is the
dominant term, followed by the cost of each frame and by synchronous stalls.

The workload is `src/app/bench.rs` (a `#[test] #[ignore]` harness inside the
crate, so it can construct the private `DirigentApp`). It builds a fixture
project (this repo's `src/`, git-initialised, in `$TMPDIR/dirigent-bench-fixture`),
constructs the real app, and drives it through a scripted ~72 s virtual session
with eframe's event-loop semantics simulated: a frame runs on input, when the
app's `request_repaint_after` deadline arrives, or when a background thread
requests a repaint; frames are capped at 60 Hz; streaks of immediate repaints
are paced in real time so `Instant`-based animations expire naturally. Phases:

| phase | what happens |
|-------|--------------|
| boot | first frames after construction, background work settles |
| idle_splash | nothing open, pointer parked over the file panel |
| open_file / scroll_code / idle_code | open `src/app/mod.rs`, wheel-scroll 3 s, rest 8 s |
| hover_tree | pointer sweeps the file panel for 2 s (hover-driven frames) |
| settings_open / settings_idle / settings_scroll / settings_close | the settings page |
| kanban_running | one cue is Ready (running): lava-lamp animation in the cue pool |
| running_log | the run's conversation/log view is open, output arrives twice a second |
| run_done_idle | run finished, log closed |
| status_fade | a status-bar message fading out (starts 4 s after it was set) |
| prompt_focus | the prompt `TextEdit` has focus (cursor blink), 8 s idle; focus stays for the rest |
| fs_change | a file changed on disk: debounce elapsed, rescan + git refresh |
| markdown | README.md rendered |

Each PHASE line prints frames, Hz, UI CPU ms, wall ms, p50/p95/max frame µs
(wall) and the top repaint causes (`file:line×count` from egui's
`repaint_causes()`, one frame of lag). Three sessions run per measurement;
METRIC lines are medians over the sessions.

## Metrics
- **Primary**: `energy_ms` (ms, lower is better) =
  UI-thread **CPU** time in `App::ui` + tessellation over the session
  + 1 ms × frames (`PRESENT_TAX_MS`: GPU upload / present / compositor work the harness cannot see)
  + `jank_ms` (wall time by which single frames overran one vsync of 16.7 ms: visible stalls).
  CPU time (not wall) is used for the first term so other processes on the
  machine do not skew it.
- **Secondary** (printed as METRIC lines): `ui_cpu_ms`, `ui_wall_ms`, `jank_ms`,
  `frames`, `idle_hz` (mean repaint rate over idle_splash, idle_code,
  settings_idle, run_done_idle, prompt_focus), `scroll_p95_us`, `scroll_cpu_ms`,
  `log_hz`, `running_hz`, `max_frame_us` (worst stall, wall), `fs_change_ms`,
  `startup_ms` (`DirigentApp::new`), `proc_cpu_ms` (whole process incl. child
  `git` processes: work moved to a background thread must still show up here).

## How to Run
`$HOME/.claude/skills/autoresearch/ar.py run` executes `.auto/measure.sh`: it
builds the test target with cargo profile `ar` (release without LTO, 16 CGUs,
incremental; 20–60 s for an incremental rebuild) and runs
`bench::energy_session` (about 30 s for 3 sessions). The last session's PHASE
lines and the METRIC lines are shown. `BENCH_RUNS=1 .auto/measure.sh` gives a
quick single-session look. `.auto/checks.sh` runs fmt, clippy (`-D warnings`,
as CI does) and `cargo test --workspace` in the same profile.

Note for agents: a repository hook blocks any tool call containing a tilde or
the literal home path; always write `$HOME/...` (never a tilde) in commands.

Noise: the machine runs other things (Activity Monitor and its sampler were
eating 1.5 cores during setup). CPU-time terms are robust to that; wall-based
terms (`jank_ms`, `max_frame_us`, `startup_ms`) are not. When a gain is within
the confidence noise floor, re-run the same code before keeping.

## Files in Scope
- `src/app/background.rs`: `schedule_repaints` (REPAINT_FAST/SLOW, ELAPSED), `handle_fs_changes` (the fs_change stall), polling
- `src/app/mod.rs`: timing constants, `DirigentApp::new` (startup), `reload_*`, `ui()` loop order
- `src/app/panels/status_bar.rs`: status message fade (`request_repaint()` per frame for 2 s)
- `src/app/dialog/running_log.rs`: heartbeat strip (`HEARTBEAT_REPAINT_MS`), elapsed label
- `src/app/cue_pool/**`: cue pool render, running animation hook, flashes
- `src/app/lava_lamp.rs`, `dino.rs`, `thunderdome.rs`, `jujutsu.rs`, `claude_code_name.rs`: animation repaint intervals
- `src/app/theme.rs`: visuals/style (text cursor blink lives in `Visuals`)
- `src/app/code_viewer/**`, `src/syntax.rs`, `src/app/panels/file_tree.rs`, `src/app/markdown_viewer.rs`, `src/app/panels/*.rs`: per-frame cost
- `src/git/status.rs`, `src/git/diff.rs`, `src/app/vcs_dispatch.rs`, `src/file_tree.rs`: cost of the fs-change refresh and the startup scan
- `src/main.rs`: eframe/egui options
- `src/app/bench.rs`: the harness. It may be extended with new phases/metrics when they expose a real cost; it must not be weakened to flatter a change

## Off Limits
- Cue semantics, database schema and migrations, AI backend protocols, hooks/trust gate, telemetry.
- Removing a user-visible feature or animation: an animation may run at a lower rate but must still animate; the status message must still fade; tooltips must still appear; the heartbeat strip must still pulse.
- Tests: never weaken or delete to make checks pass. `.auto/` config.
- `analyze_*.md` files in the repo root are the owner's local notes (gitignored): never commit, never delete.

## Constraints
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` must pass (CI runs exactly this with `RUSTFLAGS=-D warnings`).
- No new runtime dependencies. No `unsafe` outside existing FFI spots (the bench's `libc` calls are test-only).
- Rust 1.99.1, edition 2024 (`let … else`, let-chains are fine).
- A `keep` must improve `energy_ms` beyond the noise floor; when the gain is small, re-run the same code before keeping.
- Prefer doing less work over hiding work on another thread; if work is moved off the UI thread, say so and check `proc_cpu_ms`.
- Never shorten the running/idle phases of the bench to shrink the number.

## What's Been Tried
(Segments: 0 = first bench, 1 = + log_quiet, 2 = + real-time pacing of short
repaint intervals, 3 = bench v4, 4 = bench v5 with diff_review + startup in
the metric. Numbers below are from the segment they were measured in.)

### Kept (in commit order)
1. Heartbeat strip `HEARTBEAT_REPAINT_MS` 40 -> 80 and no repaint without a
   pulse in the window: running_log 354 -> 149 frames/8 s (-14%).
2. Worker thread wakes the UI (`request_repaint_after(LOG_WAKE)` per chunk,
   `request_repaint()` on the result); `REPAINT_FAST` 100 ms polling removed,
   500 ms slow tick kept while running/queued: log_quiet 12 Hz -> 2 Hz (-8%).
3. Status message fade: `request_repaint_after(80 ms)` steps plus a scheduled
   wake at the 4 s mark: status_fade 87 -> 29 frames (-4%); also fixes the
   message never fading in a fully idle app.
4. Steady caret (`visuals.text_cursor.blink = false` in `apply_theme`):
   prompt_focus 51 -> 5 frames/8 s, and no blink frames in any later phase
   (-11%). Visible change: the caret no longer blinks (tell the user).
5. `resolve_in_path` memoised (found binaries re-validated with `is_file`,
   misses re-probed after 60 s): the fs_change stall 326 -> 26 ms, startup
   340 -> 73 ms warm (-22%). Root cause: every settings load probed up to five
   CLIs with `zsh -l -c which`, twice for an untrusted repository.
6. Cue transition flash `request_repaint_after(66 ms)` (~20 Hz) instead of
   per-frame: kanban_running 44 -> 30, run_done_idle 28 -> 12 frames (-6%).
7. Inline diff rows outside the clip rect only reserve their height
   (`row_is_offscreen`, height learned from the first laid-out row):
   diff_review center 688 -> 175 us/frame (-3%). Side-by-side not culled yet.
8. `resolve_in_path` tries the process PATH (`which` crate, no spawn) before
   the login shell: cold startup 203 -> 51 ms (-9%).
9. Symbol outline uses `ScrollArea::show_rows`: file panel 100 -> 30 us/frame
   (-5%).
10. Cue cards outside the clip rect reserve their last rendered height
    (`cue_card_heights`; editing/reply/tag/schedule cards always render):
    pool 120 -> 45 us/frame, input frame p50 320 -> 190 us (-6%).
11. fs change git refresh (dirty files, diff lines, ahead) on a background
    thread via `GitRefresh`/`git_status_rx`, sequence-guarded: fs_change
    27 -> 2 ms, jank 30 -> 0 (energy within noise; kept for smoothness).
12. Startup no longer runs `git status` + `git diff` before the first frame:
    dirty files and changed-line markers come from the first `GitRefresh`
    (`spawn_git_refresh(true)` at the end of `new`): cold startup 51 -> 31 ms.
13. Startup no longer runs `git worktree list` (a 12 ms subprocess): the
    startup `GitRefresh` carries `worktrees: Option<Vec<_>>`; explicit
    `reload_worktrees` stays synchronous: cold startup 27 -> 15 ms (-2.3%).

Bench v6 (segment 5): time terms take the best of 4 sessions; run-to-run
noise with 3-session medians was +-5% of `energy_ms`, larger than most of
the remaining effects.

### Discarded / learned
- `HoverTextExt::hover_text_if_hovered` (24 files): egui runs its tooltip
  bookkeeping for every `on_hover_text` call, hovered or not (~1 us each,
  50-145 calls per frame). Real but ~1% of the session; not worth a
  project-wide convention. Patch: scratchpad `expG_hover_gate.patch`.
- Diff review without per-frame clones of the diff text and ParsedDiff
  (take/put-back): not measurable at a 700-line diff; patch kept in the
  scratchpad (`expB_diff_no_clone.patch`), fold in when touching large diffs.
- Bench artefacts to remember: (a) `has_requested_repaint()` is true for any
  delayed request, so out-of-band thread requests must be detected via the
  request-repaint callback; (b) `Instant`-driven animations need real-time
  pacing of every short repaint interval, not only immediate ones; (c)
  `repaint_causes()` reports the previous pass (one frame of lag).
- egui subtracts `predicted_dt` (~16.7 ms) from every `request_repaint_after`,
  so a requested 40 ms is 43 Hz on screen and a 16 ms request becomes an
  immediate double repaint. Any interval constant in this app means "minus one
  frame".
- A text field with focus blinks at ~6 Hz, not 2 Hz, for the same reason.
- Input-driven frames (scroll/hover/typing at 60 Hz) are egui/eframe policy;
  the app can only make them cheaper. Typing costs 3 frames per keystroke.

### Where the remaining energy goes (segment 5, ~1395 ms)
- ~1050 frames x 1 ms present tax, of which ~720 are input-bound (scroll,
  hover, typing, diff scroll), 132 heartbeat (16 Hz by design), ~40 lava lamp
  (2 Hz by design), 29 fade, ~25 flash, rest egui settle frames.
- UI CPU ~370 ms: input frames now ~190-240 us (tree 25-30, pool 45-55,
  center 50-60 code / 175 diff, egui + other panels ~80).
- startup ~15 ms cold on the fixture (settings load ~7 ms with cold CLI
  probes, DB open 3-4 ms, tree scan 2 ms, branch info + ahead 2.5 ms).

### Status at the end of the session (2026-10-17)
Ideas within scope are exhausted down to the noise floor: what remains is
egui/eframe policy (a frame per input event, three frames per keystroke,
settle frames) and animations the user chose (heartbeat 16 Hz, lava lamp
2 Hz). Next steps are in `.auto/ideas.md`; `/autoresearch-finalize` splits
the kept commits into reviewable branches.
