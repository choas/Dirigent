//! Headless energy / smoothness benchmark for the full `DirigentApp`.
//!
//! Drives the real app through `egui::Context::run_ui` with a scripted,
//! virtual-time session (idle, scrolling code, hovering the file tree, the
//! settings page, a running cue with its log view, a file-system change,
//! a rendered markdown file) and simulates the event loop the way eframe
//! does: a frame runs when there is input, when the app's own
//! `request_repaint_after` deadline arrives, or when a background thread
//! requests a repaint. Frames are capped at 60 Hz. Repaint intervals shorter
//! than 250 ms (animations) are paced in real time, so `Instant`-driven
//! animations in the app expire the way they do on screen; slower periodic
//! ticks are fast-forwarded.
//!
//! Four sessions run per measurement; frame counts are medians and time terms
//! take the best session (noise from other processes only ever adds time).
//!
//! The headline number is `energy_ms`: UI-thread CPU time spent inside
//! `App::ui` plus tessellation, plus a flat 1 ms per frame as a proxy for
//! the GPU upload / present / compositor work the harness cannot see, plus
//! the wall time by which individual frames overran one vsync (stalls), plus
//! the time `DirigentApp::new` blocks before the first frame (launch stall).
//!
//! Run with:
//! `cargo test --release bench::energy_session -- --ignored --nocapture`

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

use super::{DialogId, DirigentApp};
use crate::db::CueStatus;

const SCREEN: egui::Vec2 = egui::vec2(1200.0, 800.0);
const VSYNC: f64 = 1.0 / 60.0;
/// Flat per-frame cost (ms) standing in for GPU upload, present and compositing.
const PRESENT_TAX_MS: f64 = 1.0;
/// How long (real time) to wait for a background thread's repaint request.
const BG_WAIT: Duration = Duration::from_millis(400);
/// How soon the UI is woken after a worker thread delivered new run output.
const WORKER_WAKE: Duration = Duration::from_millis(100);
/// App-requested repaint intervals shorter than this are animations and run in
/// real time; longer periodic ticks are fast-forwarded in virtual time.
const ANIM_PACE_MAX_SECS: f64 = 0.25;

/// CPU time consumed by the calling (UI) thread, in microseconds. Immune to
/// other processes competing for cores, unlike wall-clock time.
fn thread_cpu_us() -> f64 {
    // SAFETY: `clock_gettime` only writes into the zero-initialised timespec.
    unsafe {
        let mut ts: libc::timespec = std::mem::zeroed();
        if libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) != 0 {
            return 0.0;
        }
        ts.tv_sec as f64 * 1_000_000.0 + ts.tv_nsec as f64 / 1000.0
    }
}

/// Whole-process CPU time (user + system) in milliseconds, so work moved to a
/// background thread still shows up somewhere.
fn process_cpu_ms() -> f64 {
    let tv = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
    let usage = |who: libc::c_int| {
        // SAFETY: `getrusage` only writes into the zero-initialised struct we pass.
        unsafe {
            let mut ru: libc::rusage = std::mem::zeroed();
            if libc::getrusage(who, &mut ru) != 0 {
                return 0.0;
            }
            tv(ru.ru_utime) + tv(ru.ru_stime)
        }
    };
    // Children: the `git` subprocesses the app shells out to and waits for.
    usage(libc::RUSAGE_SELF) + usage(libc::RUSAGE_CHILDREN)
}

/// A frame costs more than one vsync of wall time: the user sees a hitch.
const JANK_BUDGET_US: f64 = 16_667.0;

#[derive(Default, Clone)]
struct PhaseStats {
    name: &'static str,
    duration: f64,
    frames: usize,
    /// UI-thread CPU time (ms) spent in `App::ui` + tessellation.
    cpu_ms: f64,
    /// Wall-clock time (ms) of the same work.
    wall_ms: f64,
    /// Per-frame wall time in µs (for percentiles and the jank term).
    samples_us: Vec<f64>,
    causes: HashMap<String, usize>,
    /// Sums of the app's own per-frame timers (µs): polling, file panel,
    /// cue pool, central (code/diff/log) panel.
    poll_us: f64,
    tree_us: f64,
    pool_us: f64,
    code_us: f64,
}

impl PhaseStats {
    fn hz(&self) -> f64 {
        if self.duration > 0.0 {
            self.frames as f64 / self.duration
        } else {
            0.0
        }
    }

    fn percentile(&self, p: f64) -> f64 {
        if self.samples_us.is_empty() {
            return 0.0;
        }
        let mut v = self.samples_us.clone();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let idx = ((v.len() - 1) as f64 * p).round() as usize;
        v[idx.min(v.len() - 1)]
    }

    fn max_us(&self) -> f64 {
        self.samples_us.iter().cloned().fold(0.0, f64::max)
    }

    /// Wall time beyond one vsync per frame, summed (ms): visible stalls.
    fn jank_ms(&self) -> f64 {
        self.samples_us
            .iter()
            .map(|us| (us - JANK_BUDGET_US).max(0.0))
            .sum::<f64>()
            / 1000.0
    }

    fn top_causes(&self, n: usize) -> String {
        let mut v: Vec<(&String, &usize)> = self.causes.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        v.iter()
            .take(n)
            .map(|(k, c)| format!("{k}×{c}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

struct Session {
    ctx: egui::Context,
    app: DirigentApp,
    frame: eframe::Frame,
    /// Smallest repaint delay requested since the last frame ended
    /// (set from egui's request-repaint callback, also by background threads).
    pending: Arc<Mutex<Option<f64>>>,
    /// Virtual time in seconds.
    t: f64,
    /// Virtual time at which the app asked to be repainted (`INFINITY` = never).
    next_repaint_at: f64,
    /// Virtual time of the last frame (for the 60 Hz cap).
    last_frame_t: f64,
    /// Real time of the last frame (for pacing immediate-repaint streaks).
    last_frame_real: Instant,
    pointer: egui::Pos2,
    phases: Vec<PhaseStats>,
}

impl Session {
    fn new(root: &Path) -> (Self, f64) {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx.set_visuals(egui::Visuals::dark());
        // Mirror main.rs: the "Icons" family must exist before the first frame.
        {
            let mut fd = egui::FontDefinitions::default();
            let mono = fd
                .families
                .get(&egui::FontFamily::Monospace)
                .cloned()
                .unwrap_or_default();
            fd.families
                .insert(egui::FontFamily::Name("Icons".into()), mono);
            ctx.set_fonts(fd);
        }
        let pending: Arc<Mutex<Option<f64>>> = Arc::new(Mutex::new(None));
        {
            let pending = Arc::clone(&pending);
            ctx.set_request_repaint_callback(move |info| {
                let d = info.delay.as_secs_f64();
                if let Ok(mut p) = pending.lock() {
                    *p = Some(p.map_or(d, |x| x.min(d)));
                }
            });
        }

        let start = Instant::now();
        let mut app = DirigentApp::new(root.to_path_buf(), false);
        let startup_ms = start.elapsed().as_secs_f64() * 1000.0;
        // The watcher would turn the benchmark's own DB writes into real-time
        // rescans; the fs_change phase measures that path deterministically.
        app._fs_watcher = None;

        (
            Session {
                ctx,
                app,
                frame: eframe::Frame::_new_kittest(),
                pending,
                t: 0.0,
                next_repaint_at: 0.0,
                last_frame_t: -1.0,
                last_frame_real: Instant::now(),
                pointer: egui::pos2(120.0, 300.0),
                phases: Vec::new(),
            },
            startup_ms,
        )
    }

    fn raw_input(&self, events: Vec<egui::Event>) -> egui::RawInput {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(self.t),
            predicted_dt: VSYNC as f32,
            events,
            ..Default::default()
        };
        if let Some(info) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
            info.native_pixels_per_point = Some(2.0);
            info.inner_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN));
            info.focused = Some(true);
        }
        raw
    }

    /// Run one frame at the current virtual time and record its cost.
    fn run_frame(&mut self, events: Vec<egui::Event>, stats: &mut PhaseStats) {
        let raw = self.raw_input(events);
        let start = Instant::now();
        let cpu_start = thread_cpu_us();
        let app = &mut self.app;
        let frame = &mut self.frame;
        let out = self.ctx.run_ui(raw, |ui| {
            eframe::App::ui(app, ui, frame);
        });
        let _ = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let cpu_us = thread_cpu_us() - cpu_start;
        let us = start.elapsed().as_secs_f64() * 1_000_000.0;

        stats.frames += 1;
        stats.cpu_ms += cpu_us / 1000.0;
        stats.wall_ms += us / 1000.0;
        stats.samples_us.push(us);
        stats.poll_us += self.app.last_poll_time.as_secs_f64() * 1e6;
        stats.tree_us += self.app.last_render_file_tree_time.as_secs_f64() * 1e6;
        stats.pool_us += self.app.last_render_cue_pool_time.as_secs_f64() * 1e6;
        stats.code_us += self.app.last_render_code_viewer_time.as_secs_f64() * 1e6;
        // `repaint_causes` reports the previous pass; one frame of lag is fine
        // for a per-phase summary.
        for cause in self.ctx.repaint_causes() {
            let file = cause.file.rsplit("src/").next().unwrap_or(cause.file);
            *stats
                .causes
                .entry(format!("{}:{}", file, cause.line))
                .or_default() += 1;
        }
        self.last_frame_t = self.t;
        self.last_frame_real = Instant::now();

        let delay = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        self.next_repaint_at = if delay == Duration::MAX {
            f64::INFINITY
        } else {
            self.t + delay.as_secs_f64()
        };
        if let Ok(mut p) = self.pending.lock() {
            *p = None;
        }
    }

    /// A repaint request that arrived after the last frame ended (background
    /// thread, or the harness itself), as a virtual deadline.
    fn out_of_band_deadline(&self) -> Option<f64> {
        self.pending
            .lock()
            .ok()
            .and_then(|p| *p)
            .map(|d| self.last_frame_t.max(self.t) + d)
    }

    /// Run a repaint-triggered frame at virtual time `at`. Short intervals
    /// (animations: immediate repaints, fades, the heartbeat strip) are paced
    /// in real time so the app's `Instant`-based animations expire as they
    /// would on screen; long periodic ticks are fast-forwarded.
    fn repaint_frame_at(&mut self, at: f64, stats: &mut PhaseStats) {
        let interval = at - self.last_frame_t;
        if interval < ANIM_PACE_MAX_SECS {
            let due = self.last_frame_real + Duration::from_secs_f64(interval.max(VSYNC));
            let now = Instant::now();
            if due > now {
                std::thread::sleep(due - now);
            }
        }
        self.t = at;
        self.run_frame(Vec::new(), stats);
    }

    /// Advance virtual time to `target`, pausing (real time) for background
    /// threads when `bg_wait` is set, running the frames the app asks for.
    fn idle_until(&mut self, target: f64, bg_wait: bool, stats: &mut PhaseStats) {
        loop {
            let mut next = self.next_repaint_at;
            if let Some(d) = self.out_of_band_deadline() {
                next = next.min(d);
            }
            if bg_wait && next > target {
                // Give background work a chance to request a repaint.
                let deadline = Instant::now() + BG_WAIT;
                while Instant::now() < deadline {
                    if let Some(d) = self.out_of_band_deadline() {
                        next = next.min(d);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            if next > target {
                self.t = target;
                return;
            }
            // 60 Hz cap: an immediate repaint still waits for the next vsync.
            let at = next.max(self.last_frame_t + VSYNC);
            if at > target {
                self.t = target;
                return;
            }
            self.repaint_frame_at(at, stats);
        }
    }

    /// Feed one input event per vsync for `duration` seconds, letting the
    /// app's own repaint requests interleave.
    fn drive(
        &mut self,
        duration: f64,
        mut make_events: impl FnMut(&mut Self, usize) -> Vec<egui::Event>,
        stats: &mut PhaseStats,
    ) {
        let end = self.t + duration;
        let mut tick = 0usize;
        while self.t + VSYNC <= end + 1e-9 {
            let next_input = self.t + VSYNC;
            let mut next = self.next_repaint_at;
            if let Some(d) = self.out_of_band_deadline() {
                next = next.min(d);
            }
            if next < next_input {
                let at = next.max(self.last_frame_t + VSYNC);
                if at < next_input {
                    self.t = at;
                    self.run_frame(Vec::new(), stats);
                    continue;
                }
            }
            self.t = next_input;
            let events = make_events(self, tick);
            if !events.is_empty() {
                self.run_frame(events, stats);
            }
            tick += 1;
        }
        self.t = end;
    }

    fn phase(&mut self, name: &'static str, duration: f64) -> PhaseStats {
        PhaseStats {
            name,
            duration,
            ..Default::default()
        }
    }

    fn finish(&mut self, stats: PhaseStats) {
        let n = stats.frames.max(1) as f64;
        eprintln!(
            "PHASE {:<15} dur={:>4.1}s frames={:>4} hz={:>6.2} cpu_ms={:>7.2} wall_ms={:>7.2} p50_us={:>6.0} p95_us={:>7.0} max_us={:>7.0}  avg_us poll={:.0} tree={:.0} pool={:.0} center={:.0}  causes: {}",
            stats.name,
            stats.duration,
            stats.frames,
            stats.hz(),
            stats.cpu_ms,
            stats.wall_ms,
            stats.percentile(0.5),
            stats.percentile(0.95),
            stats.max_us(),
            stats.poll_us / n,
            stats.tree_us / n,
            stats.pool_us / n,
            stats.code_us / n,
            stats.top_causes(4),
        );
        self.phases.push(stats);
    }

    fn move_pointer(&mut self, pos: egui::Pos2) -> Vec<egui::Event> {
        self.pointer = pos;
        vec![egui::Event::PointerMoved(pos)]
    }

    /// The widest clickable widget in the bottom strip of the window: the
    /// prompt field's multiline `TextEdit`.
    fn prompt_text_edit(&self) -> Option<(egui::Id, egui::Pos2)> {
        self.ctx.viewport(|vp| {
            vp.prev_pass
                .widgets
                .layers()
                .flat_map(|(_, rects)| rects.iter())
                .filter(|w| w.enabled && w.sense.senses_click() && w.rect.min.y > SCREEN.y * 0.8)
                .max_by(|a, b| {
                    a.rect
                        .width()
                        .partial_cmp(&b.rect.width())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|w| (w.id, w.rect.center()))
        })
    }

    fn wheel(dy: f32) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            modifiers: egui::Modifiers::default(),
            phase: egui::TouchPhase::Move,
        }
    }
}

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create fixture dir");
    for entry in std::fs::read_dir(from).expect("read fixture source") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let name = entry.file_name();
        let dest = to.join(&name);
        if path.is_dir() {
            copy_tree(&path, &dest);
        } else {
            std::fs::copy(&path, &dest).expect("copy fixture file");
        }
    }
}

fn git(root: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "bench")
        .env("GIT_AUTHOR_EMAIL", "bench@example.com")
        .env("GIT_COMMITTER_NAME", "bench")
        .env("GIT_COMMITTER_EMAIL", "bench@example.com")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("run git");
    assert!(status.success(), "git {args:?} failed");
}

/// Build a realistic project: this repository's `src/` tree (≈190 files),
/// README and Cargo.toml, committed once in a fresh git repo.
fn build_fixture() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = std::env::temp_dir().join("dirigent-bench-fixture");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create fixture root");
    copy_tree(&manifest.join("src"), &root.join("src"));
    for name in ["README.md", "Cargo.toml", "CHANGELOG.md"] {
        let _ = std::fs::copy(manifest.join(name), root.join(name));
    }
    std::fs::write(root.join(".gitignore"), "/target\n.Dirigent/\n").expect("write .gitignore");
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "bench fixture"]);
    root
}

fn seed_cues(app: &mut DirigentApp) -> i64 {
    let texts = [
        "Add unit tests for the diff parser edge cases",
        "Refactor the settings dialog into tabs; the general grid is far too long and mixes provider configuration with cosmetic options",
        "Investigate why the file tree flickers after a rename",
        "Security audit of the hook execution path",
        "Update README with the new herdr backend instructions",
        "Rename `Comment` leftovers to `Cue` in the docs",
    ];
    let mut running = 0;
    for i in 0..24 {
        let text = texts[i % texts.len()];
        let (file, line) = if i % 3 == 0 {
            ("src/app/mod.rs", 20 + i * 30)
        } else {
            ("", 0)
        };
        let id = app
            .db
            .insert_cue(text, file, line, None, &[])
            .expect("insert cue");
        let status = match i % 6 {
            0 | 1 => CueStatus::Inbox,
            2 => CueStatus::Review,
            3 => CueStatus::Done,
            4 => CueStatus::Archived,
            _ => CueStatus::Inbox,
        };
        if status != CueStatus::Inbox {
            app.db.update_cue_status(id, status).expect("set status");
        }
        if i == 1 {
            running = id;
        }
    }
    app.reload_cues();
    running
}

const LOG_CHUNK: &str = "\u{1b}[32m⏺\u{1b}[0m Read(src/app/mod.rs)\n  ⎿  Read 120 lines\n\u{1b}[32m⏺\u{1b}[0m Searching for callers of schedule_repaints…\n  ⎿  Found 3 matches in src/app/background.rs\n";

/// A log the size of a run that has been going for a while (~48 KB).
fn prefilled_log() -> String {
    let mut s = String::new();
    while s.len() < 48 * 1024 {
        s.push_str(LOG_CHUNK);
    }
    s
}

// ---------------------------------------------------------------------------
// The scripted session
// ---------------------------------------------------------------------------

fn run_session(root: &Path) -> (Vec<PhaseStats>, f64, f64) {
    // Each session is a fresh app launch: no memoised CLI probes.
    crate::settings::clear_resolve_cache();
    let (mut s, startup_ms) = Session::new(root);
    let cpu_start = process_cpu_ms();
    let running_id = seed_cues(&mut s.app);
    let code_pos = egui::pos2(600.0, 400.0);
    let tree_pos = egui::pos2(120.0, 300.0);

    // 1. Boot: first frames (theme + fonts + initial layout), background work.
    let mut st = s.phase("boot", 2.0);
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 2.0, true, &mut st);
    s.finish(st);

    // 2. Idle on the splash screen, pointer parked over the file tree.
    let mut st = s.phase("idle_splash", 8.0);
    let ev = s.move_pointer(tree_pos);
    s.run_frame(ev, &mut st);
    s.idle_until(s.t + 8.0, false, &mut st);
    s.finish(st);

    // 3. Open a large source file.
    let mut st = s.phase("open_file", 0.5);
    s.app.load_file(root.join("src/app/mod.rs"));
    s.run_frame(Vec::new(), &mut st);
    let ev = s.move_pointer(code_pos);
    s.run_frame(ev, &mut st);
    s.idle_until(s.t + 0.5, true, &mut st);
    s.finish(st);

    // 4. Scroll through the code for 3 s (trackpad-style wheel events).
    let mut st = s.phase("scroll_code", 3.0);
    s.drive(3.0, |_, _| vec![Session::wheel(-40.0)], &mut st);
    s.finish(st);

    // 5. Idle with the file open and the pointer resting over the code.
    let mut st = s.phase("idle_code", 8.0);
    s.idle_until(s.t + 8.0, false, &mut st);
    s.finish(st);

    // 6. Sweep the pointer down the file tree (hover-driven repaints).
    let mut st = s.phase("hover_tree", 2.0);
    s.drive(
        2.0,
        |s, tick| {
            let y = 150.0 + (tick as f32 * 3.0) % 400.0;
            s.move_pointer(egui::pos2(120.0, y))
        },
        &mut st,
    );
    s.finish(st);

    // 7. Settings page: open, idle, scroll, close.
    let mut st = s.phase("settings_open", 0.5);
    s.app.dialogs.open(DialogId::Settings);
    let ev = s.move_pointer(code_pos);
    s.run_frame(ev, &mut st);
    s.idle_until(s.t + 0.5, true, &mut st);
    s.finish(st);

    let mut st = s.phase("settings_idle", 6.0);
    s.idle_until(s.t + 6.0, false, &mut st);
    s.finish(st);

    let mut st = s.phase("settings_scroll", 2.0);
    s.drive(2.0, |_, _| vec![Session::wheel(-30.0)], &mut st);
    s.finish(st);

    let mut st = s.phase("settings_close", 1.0);
    s.app.close_dialog(DialogId::Settings);
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 1.0, false, &mut st);
    s.finish(st);

    // 8. A cue starts running: kanban shows the running animation.
    let mut st = s.phase("kanban_running", 8.0);
    s.app
        .db
        .update_cue_status(running_id, CueStatus::Ready)
        .expect("start cue");
    s.app.cue_move_flash.insert(running_id, Instant::now());
    s.app.claude.expand_running = true;
    s.app.reload_cues();
    s.app.claude.start_times.insert(running_id, Instant::now());
    s.app.claude.running_logs.insert(
        running_id,
        (prefilled_log(), s.app.settings.cli_provider.clone()),
    );
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 8.0, false, &mut st);
    s.finish(st);

    // 9. The running log view, with output arriving twice a second.
    let mut st = s.phase("running_log", 8.0);
    s.app.claude.show_log = Some(running_id);
    s.run_frame(Vec::new(), &mut st);
    for _ in 0..16 {
        {
            let app = &mut s.app;
            if let Some((buf, _)) = app.claude.running_logs.get_mut(&running_id) {
                buf.push_str(LOG_CHUNK);
            }
            let now = Instant::now();
            app.claude.last_message_times.insert(running_id, now);
            let beats = app.claude.log_heartbeats.entry(running_id).or_default();
            beats.push_back(now);
            beats.push_back(now);
        }
        // The worker thread wakes the UI for every chunk.
        s.ctx.request_repaint_after(WORKER_WAKE);
        s.idle_until(s.t + 0.5, false, &mut st);
    }
    s.finish(st);

    // 9b. Same view, but the run is quiet (model thinking / long tool call):
    // the pulses have left the heartbeat window and no output arrives.
    let mut st = s.phase("log_quiet", 8.0);
    s.app.claude.log_heartbeats.remove(&running_id);
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 8.0, false, &mut st);
    s.finish(st);

    // 10. Run finished: close the log, cue moves to Review, back to idle.
    let mut st = s.phase("run_done_idle", 4.0);
    s.app.claude.show_log = None;
    s.app.claude.running_logs.remove(&running_id);
    s.app.claude.start_times.remove(&running_id);
    s.app
        .db
        .update_cue_status(running_id, CueStatus::Review)
        .expect("finish cue");
    s.app.cue_move_flash.insert(running_id, Instant::now());
    s.app.reload_cues();
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 4.0, false, &mut st);
    s.finish(st);

    // 10a. Review the run's diff: two modified files, inline view, idle then scroll.
    let mut st = s.phase("diff_review", 6.0);
    {
        let edit = |rel: &str| {
            let path = root.join(rel);
            let text = std::fs::read_to_string(&path).expect("read fixture file");
            let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
            for (i, line) in lines.iter_mut().enumerate() {
                if i % 23 == 7 {
                    line.push_str(" // reviewed");
                }
            }
            lines.push("// appended by the benchmark".to_string());
            std::fs::write(&path, lines.join("\n") + "\n").expect("write fixture file");
        };
        edit("src/app/mod.rs");
        edit("src/app/background.rs");
    }
    let diff = crate::git::get_working_diff(root, &[]).expect("working diff");
    let parsed = crate::diff_view::parse_unified_diff(&diff);
    s.app.diff_review = Some(super::DiffReview {
        cue_id: running_id,
        diff,
        cue_text: "Refactor the settings dialog into tabs".to_string(),
        commit_hash: None,
        commit_author: None,
        parsed,
        view_mode: crate::diff_view::DiffViewMode::Inline,
        read_only: false,
        collapsed_files: std::collections::HashSet::new(),
        prompt_expanded: false,
        reply_text: String::new(),
        search_active: false,
        search_query: String::new(),
        search_matches: Vec::new(),
        search_current: None,
        staging: None,
    });
    let ev = s.move_pointer(code_pos);
    s.run_frame(ev, &mut st);
    s.idle_until(s.t + 4.0, true, &mut st);
    s.drive(2.0, |_, _| vec![Session::wheel(-40.0)], &mut st);
    s.finish(st);

    let mut st = s.phase("diff_close", 1.0);
    s.app.diff_review = None;
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 1.0, false, &mut st);
    s.finish(st);

    // 10b. Pointer sweeps down the cue cards (hover-driven frames).
    let mut st = s.phase("hover_cards", 2.0);
    s.drive(
        2.0,
        |s, tick| {
            let y = 120.0 + (tick as f32 * 4.0) % 560.0;
            s.move_pointer(egui::pos2(1080.0, y))
        },
        &mut st,
    );
    s.finish(st);

    // 11. A transient status message fading out (4 s after it was set).
    let mut st = s.phase("status_fade", 7.0);
    s.app.status_message = Some((
        "Settings saved".to_string(),
        Instant::now()
            .checked_sub(Duration::from_millis(4050))
            .expect("instant arithmetic"),
    ));
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 7.0, false, &mut st);
    s.finish(st);

    // 12. Click into the prompt field, type, and leave the cursor there.
    let mut st = s.phase("prompt_focus", 8.0);
    if let Some((id, center)) = s.prompt_text_edit() {
        let ev = s.move_pointer(center);
        s.run_frame(ev, &mut st);
        s.ctx.memory_mut(|m| m.request_focus(id));
        s.run_frame(Vec::new(), &mut st);
        s.run_frame(
            vec![egui::Event::Text("fix the flaky test".to_string())],
            &mut st,
        );
        if s.ctx.memory(|m| m.focused()) != Some(id) {
            eprintln!("WARN prompt_focus: the prompt text edit did not take focus");
        }
    } else {
        eprintln!("WARN prompt_focus: prompt text edit not found");
    }
    s.idle_until(s.t + 8.0, false, &mut st);
    s.finish(st);

    // 12b. Typing into the prompt at 10 characters per second.
    let mut st = s.phase("prompt_typing", 3.0);
    s.drive(
        3.0,
        |_, tick| {
            if tick % 6 == 0 {
                let ch = b"refactor the settings page into tabs"[(tick / 6) % 36] as char;
                vec![egui::Event::Text(ch.to_string())]
            } else {
                Vec::new()
            }
        },
        &mut st,
    );
    s.finish(st);

    // 13. A file changed on disk (an editor save): debounce elapsed, rescan.
    let mut st = s.phase("fs_change", 3.0);
    std::fs::write(
        root.join("src/touched.rs"),
        "// touched by the benchmark\npub fn touched() {}\n",
    )
    .expect("touch file");
    s.app.fs_changed.store(true, Ordering::Relaxed);
    s.app.last_fs_rescan = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .expect("instant arithmetic");
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 3.0, true, &mut st);
    s.finish(st);

    // 14. Rendered markdown.
    let mut st = s.phase("markdown", 4.0);
    s.app.load_file(root.join("README.md"));
    s.run_frame(Vec::new(), &mut st);
    s.idle_until(s.t + 4.0, true, &mut st);
    s.finish(st);

    let proc_cpu_ms = process_cpu_ms() - cpu_start;
    (s.phases, startup_ms, proc_cpu_ms)
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[v.len() / 2]
}

/// Time terms use the best session: other processes on the machine can only
/// add to a session's CPU or wall time, never subtract from it, so the
/// minimum is the least noisy estimate of the app's own cost.
fn min_of(v: &[f64]) -> f64 {
    v.iter().cloned().fold(f64::INFINITY, f64::min)
}

#[test]
#[ignore = "benchmark: run explicitly with --ignored --nocapture"]
fn energy_session() {
    let root = build_fixture();
    let runs: usize = std::env::var("BENCH_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);

    let mut energy = Vec::new();
    let mut ui_cpu = Vec::new();
    let mut ui_wall = Vec::new();
    let mut jank = Vec::new();
    let mut frames = Vec::new();
    let mut idle_hz = Vec::new();
    let mut scroll_p95 = Vec::new();
    let mut scroll_cpu = Vec::new();
    let mut log_hz = Vec::new();
    let mut log_quiet_hz = Vec::new();
    let mut running_hz = Vec::new();
    let mut max_frame = Vec::new();
    let mut fs_change_ms = Vec::new();
    let mut startup = Vec::new();
    let mut proc_cpu = Vec::new();

    for run in 0..runs {
        eprintln!("--- session {} ---", run + 1);
        let _ = std::fs::remove_dir_all(root.join(".Dirigent"));
        let _ = std::fs::remove_file(root.join("src/touched.rs"));
        git(&root, &["checkout", "-q", "--", "."]);
        let (phases, startup_ms, proc_cpu_ms) = run_session(&root);

        let total_cpu: f64 = phases.iter().map(|p| p.cpu_ms).sum();
        let total_wall: f64 = phases.iter().map(|p| p.wall_ms).sum();
        let total_jank: f64 = phases.iter().map(|p| p.jank_ms()).sum();
        let total_frames: usize = phases.iter().map(|p| p.frames).sum();
        let find = |name: &str| {
            phases
                .iter()
                .find(|p| p.name == name)
                .cloned()
                .unwrap_or_default()
        };
        let idle_phases = [
            "idle_splash",
            "idle_code",
            "settings_idle",
            "run_done_idle",
            "prompt_focus",
        ];
        let (idle_frames, idle_dur) = idle_phases.iter().fold((0usize, 0.0), |acc, n| {
            let p = find(n);
            (acc.0 + p.frames, acc.1 + p.duration)
        });

        energy.push(total_cpu + total_frames as f64 * PRESENT_TAX_MS + total_jank + startup_ms);
        ui_cpu.push(total_cpu);
        ui_wall.push(total_wall);
        jank.push(total_jank);
        frames.push(total_frames as f64);
        idle_hz.push(idle_frames as f64 / idle_dur);
        scroll_p95.push(find("scroll_code").percentile(0.95));
        scroll_cpu.push(find("scroll_code").cpu_ms);
        log_hz.push(find("running_log").hz());
        log_quiet_hz.push(find("log_quiet").hz());
        running_hz.push(find("kanban_running").hz());
        max_frame.push(phases.iter().map(|p| p.max_us()).fold(0.0, f64::max));
        fs_change_ms.push(find("fs_change").max_us() / 1000.0);
        startup.push(startup_ms);
        proc_cpu.push(proc_cpu_ms);
    }

    println!("METRIC energy_ms={:.1}", min_of(&energy));
    println!("METRIC ui_cpu_ms={:.1}", min_of(&ui_cpu));
    println!("METRIC ui_wall_ms={:.1}", min_of(&ui_wall));
    println!("METRIC jank_ms={:.1}", min_of(&jank));
    println!("METRIC frames={:.0}", median(&mut frames));
    println!("METRIC idle_hz={:.3}", median(&mut idle_hz));
    println!("METRIC scroll_p95_us={:.0}", median(&mut scroll_p95));
    println!("METRIC scroll_cpu_ms={:.1}", median(&mut scroll_cpu));
    println!("METRIC log_hz={:.2}", median(&mut log_hz));
    println!("METRIC log_quiet_hz={:.2}", median(&mut log_quiet_hz));
    println!("METRIC running_hz={:.2}", median(&mut running_hz));
    println!("METRIC max_frame_us={:.0}", min_of(&max_frame));
    println!("METRIC fs_change_ms={:.1}", min_of(&fs_change_ms));
    println!("METRIC startup_ms={:.1}", min_of(&startup));
    println!("METRIC proc_cpu_ms={:.1}", min_of(&proc_cpu));
}
