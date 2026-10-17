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
(Update as experiments accumulate: wins, insights, discarded ideas and why.)

Baseline picture (per session, about 72 s virtual):
- `running_log` dominates: about 44 Hz because `HEARTBEAT_REPAINT_MS = 40`
  becomes about 23 ms once egui subtracts `predicted_dt` (16.7 ms) from every
  `request_repaint_after`; `REPAINT_FAST` (100 ms) polls the log on top.
- `status_fade`: `status_bar.rs:361` calls `request_repaint()` every frame for
  the 2 s fade, about 90 frames per status message; nothing wakes the app at
  the 4 s mark, so a fully idle app never starts the fade.
- `prompt_focus`: about 6 Hz for as long as the prompt has focus (egui
  text-cursor blink, `text_selection/visuals.rs`); focus normally stays there.
- `fs_change`: one frame of about 300 ms (git2 statuses twice, a `git diff`
  subprocess, settings reload, tab reload) on every debounced file change.
- Per-frame cost is small (0.3–0.6 ms); scrolling and hovering are input-bound
  at 60 Hz. `startup_ms` is about 340 on the fixture (synchronous
  `FileTree::scan`, git status, history).
