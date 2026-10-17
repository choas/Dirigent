mod agents_poll;
mod ansi;
mod async_op;
mod background;
#[cfg(test)]
mod bench;
mod change_set_analysis;
mod claude_code_name;
mod claude_run;
mod code_viewer;
mod cue_pool;
mod dialog;
mod dialog_registry;
mod dino;
mod file_navigation;
mod folder_compare;
mod git_operations;
mod graph_helpers;
mod hunk_staging;
mod jujutsu;
mod lava_lamp;
mod markdown_parser;
mod markdown_viewer;
mod mermaid;
mod notifications;
mod panels;
mod rendering;
mod repo_management;
mod search;
mod sources_poll;
mod split_cue;
mod ssh_operations;
pub(super) mod symbols;
mod tasks;
mod theme;
mod thunderdome;
mod types;
pub(crate) mod util;
mod vcs_dispatch;
mod workflow_graph;
mod workflow_run;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

type LinesWithCuesCache = Option<(String, u64, Arc<HashMap<usize, bool>>)>;

/// Result of a background VCS refresh after a file-system change: the project
/// it was computed for, dirty files, commits ahead of the remote, and the
/// per-file changed-line map for the code viewer gutter.
pub(crate) struct GitRefresh {
    /// Sequence number of the request that produced this result, so a slow
    /// older refresh cannot overwrite a newer one.
    seq: u64,
    root: PathBuf,
    dirty_files: HashMap<String, char>,
    ahead_of_remote: usize,
    diff_lines: HashMap<String, Arc<HashMap<usize, types::DiffLineKind>>>,
}

// -- Timing constants --
const FS_RESCAN_DEBOUNCE: Duration = Duration::from_secs(2);
const LOG_SYNC_INTERVAL: Duration = Duration::from_secs(3);
const REPAINT_SLOW: Duration = Duration::from_millis(500);
const ELAPSED_REPAINT: Duration = Duration::from_secs(1);

// -- Spacing scale (4/8/16/24 point grid) --
pub(crate) const SPACE_XS: f32 = 4.0;
pub(crate) const SPACE_SM: f32 = 8.0;
pub(crate) const SPACE_MD: f32 = 16.0;
pub(crate) const SPACE_LG: f32 = 24.0;

// -- UI dimension constants --
const FONT_SCALE_SMALL: f32 = 0.75;
const FONT_SCALE_LINE_NUM: f32 = 0.85;
const FONT_SCALE_SUBHEADING: f32 = 1.15;
const FONT_SCALE_HEADING: f32 = 1.4;
const SEARCH_PANEL_DEFAULT_WIDTH: f32 = 220.0;
const SEARCH_PANEL_MIN_WIDTH: f32 = 150.0;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use eframe::egui;

type WorkflowResult = Result<(crate::workflow::WorkflowPlan, Option<String>), String>;
type SplitCueResult = Result<Vec<SplitCueItem>, String>;

/// A single sub-cue produced by LLM analysis during cue splitting.
pub(super) struct SplitCueItem {
    pub text: String,
    pub reference: Option<String>,
}

/// Truncate a string to at most `max_bytes` without panicking on UTF-8 boundaries.
/// Returns a slice that ends at or before `max_bytes` on a valid char boundary.
pub(crate) fn truncate_str(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

type NotionObjectsReceiver = (
    usize,
    mpsc::Receiver<Result<Vec<crate::sources::NotionObject>, String>>,
);

use crate::agents::AgentRunState;
use crate::db::{Cue, CueStatus, Database};
use crate::file_tree::FileTree;
use crate::git;
use crate::jj;
use crate::lsp::LspManager;
use crate::settings::{self, CustomTheme, SemanticColors, Settings, VcsBackend};
use crate::ssh;

// Re-export items from submodules so existing sibling modules can use `super::icon` etc.
use async_op::{AsyncOp, AsyncPoll};
use claude_run::ClaudeRunState;
pub(crate) use dialog_registry::DialogId;
use dialog_registry::DialogRegistry;
use sources_poll::SourceState;
use tasks::TaskHandle;
use theme::{icon, icon_small};

struct InitialProjectState {
    file_tree: Option<FileTree>,
    cues: Vec<Cue>,
    archived_cue_count: usize,
    git_info: Option<git::GitInfo>,
    dirty_files: HashMap<String, char>,
    ahead_of_remote: usize,
    commit_history: Vec<git::CommitInfo>,
    commit_history_total: usize,
    worktrees: Vec<git::WorktreeInfo>,
}
use types::{
    CodeViewerState, ConnectionTest, CueAction, DiffReview, EditingCue, GitState, GitViewDiffMode,
    NavigationHistory, PendingPlay, PrState, SearchState, StagingState, create_tab_state,
};

/// Set the macOS Dock label and menu bar title to the given project name.
#[cfg(target_os = "macos")]
pub(crate) fn set_macos_dock_name(name: &str) {
    use objc::runtime::{Class, Object};
    use objc::{msg_send, sel, sel_impl};
    use std::ffi::CString;

    let c_name = match CString::new(name) {
        Ok(s) => s,
        Err(_) => return,
    };

    unsafe {
        let ns_string = Class::get("NSString").unwrap();
        let ns_name: *mut Object = msg_send![ns_string, stringWithUTF8String: c_name.as_ptr()];

        let ns_process_info = Class::get("NSProcessInfo").unwrap();
        let process_info: *mut Object = msg_send![ns_process_info, processInfo];
        let _: () = msg_send![process_info, setProcessName: ns_name];

        let ns_app = Class::get("NSApplication").unwrap();
        let app: *mut Object = msg_send![ns_app, sharedApplication];
        let main_menu: *mut Object = msg_send![app, mainMenu];
        if !main_menu.is_null() {
            let first_item: *mut Object = msg_send![main_menu, itemAtIndex: 0isize];
            if !first_item.is_null() {
                let sub_menu: *mut Object = msg_send![first_item, submenu];
                if !sub_menu.is_null() {
                    let _: () = msg_send![sub_menu, setTitle: ns_name];
                }
            }
        }
    }
}

/// Search for a project-local `logo.png` in well-known locations.
/// Returns the first path that exists, or `None`.
fn resolve_project_logo(project_root: &Path) -> Option<PathBuf> {
    let candidates = [
        project_root.join("logo.png"),
        project_root.join("assets/logo.png"),
        project_root.join(".Dirigent/logo.png"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Update the macOS Dock icon at runtime from a custom PNG path.
/// Falls back to a project-local logo.png, then to the built-in logo.
#[cfg(target_os = "macos")]
pub(crate) fn update_macos_dock_icon(custom_path: &str, project_root: &Path) {
    let png_bytes: Vec<u8> = if !custom_path.is_empty() {
        std::fs::read(custom_path).ok()
    } else {
        None
    }
    .or_else(|| resolve_project_logo(project_root).and_then(|p| std::fs::read(p).ok()))
    .unwrap_or_else(|| include_bytes!("../../assets/logo.png").to_vec());
    unsafe {
        use objc::runtime::{Class, Object};
        use objc::{msg_send, sel, sel_impl};

        let ns_data = Class::get("NSData").unwrap();
        let ns_image_class = Class::get("NSImage").unwrap();

        let data: *mut Object =
            msg_send![ns_data, dataWithBytes:png_bytes.as_ptr() length:png_bytes.len()];
        let image: *mut Object = msg_send![ns_image_class, alloc];
        let image: *mut Object = msg_send![image, initWithData:data];

        let image: *mut Object = if image.is_null() {
            let fallback = include_bytes!("../../assets/logo.png");
            let fb_data: *mut Object =
                msg_send![ns_data, dataWithBytes:fallback.as_ptr() length:fallback.len()];
            let fb_image: *mut Object = msg_send![ns_image_class, alloc];
            msg_send![fb_image, initWithData:fb_data]
        } else {
            image
        };

        let ns_app = Class::get("NSApplication").unwrap();
        let app: *mut Object = msg_send![ns_app, sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage:image];
    }
}

/// The on-disk database could not be opened; the app is running on an
/// in-memory fallback. See `app::dialog::db_error`.
#[derive(Clone, Debug)]
pub(crate) struct DbOpenError {
    pub message: String,
}

pub struct DirigentApp {
    project_root: PathBuf,
    db: Database,
    /// Set when the on-disk database could not be opened at startup and `db`
    /// is a throwaway in-memory fallback. Drives the recovery dialog; nothing
    /// is persisted while this is `Some`.
    db_open_error: Option<DbOpenError>,

    // File tree
    file_tree: Option<FileTree>,
    expanded_dirs: HashSet<PathBuf>,
    file_tree_tx: mpsc::Sender<FileTree>,
    file_tree_rx: mpsc::Receiver<FileTree>,
    file_tree_error_tx: mpsc::Sender<String>,
    file_tree_error_rx: mpsc::Receiver<String>,
    file_tree_scanning: bool,

    // Code viewer
    pub(super) viewer: CodeViewerState,

    // Mermaid diagram render cache (for the Markdown viewer)
    mermaid: mermaid::MermaidCache,
    // Enlarged Mermaid diagram viewer (opened by clicking a diagram)
    mermaid_dialog: Option<mermaid::MermaidDialog>,

    // Cue pool
    cues: Vec<Cue>,
    archived_cue_count: usize,
    archived_cue_limit: usize,
    /// Cached archived count for current source filter (avoids DB query per frame).
    cached_filtered_archived_count: usize,
    confirm_delete_archived: bool,

    // Claude execution & running logs
    pub(super) claude: ClaudeRunState,

    // Diff review modal
    diff_review: Option<DiffReview>,

    // Git state
    pub(super) git: GitState,
    git_status_rx: mpsc::Receiver<GitRefresh>,
    git_status_tx: mpsc::Sender<GitRefresh>,
    /// Sequence numbers for background VCS refreshes: last spawned, last applied.
    git_refresh_seq: std::cell::Cell<u64>,
    git_refresh_applied: u64,

    /// Single source of truth for open dialogs: rendering, modal detection
    /// and Esc/backdrop dismissal all derive from this one registry.
    pub dialogs: DialogRegistry,

    // Settings & theme
    settings: Settings,
    pub(super) semantic: SemanticColors,
    needs_theme_apply: bool,
    playbook_expanded: bool,
    sources_expanded: bool,
    agents_expanded: bool,
    commands_expanded: bool,
    lsp_expanded: bool,
    /// Per-server-id warning when shlex fails to parse the arguments field.
    lsp_args_parse_warnings: std::collections::HashMap<String, String>,
    ssh_expanded: bool,
    agents_init_language: crate::agents::AgentLanguage,
    lsp_init_language: crate::lsp::LspLanguage,

    // Global prompt
    global_prompt_input: String,
    global_prompt_images: Vec<PathBuf>,

    // Repo picker
    repo_path_input: String,
    cached_existing_repos: Vec<String>,

    // Inline cue editing
    pub(super) editing_cue: Option<EditingCue>,

    // Reply inputs for Review cues (cue_id -> text)
    pub(super) reply_inputs: HashMap<i64, String>,

    // Reply input for the conversation log view (per cue_id, preserved across log switches)
    pub(super) conversation_replies: HashMap<i64, String>,
    pub(super) conversation_reply_images: HashMap<i64, Vec<PathBuf>>,

    // Log viewer
    log_viewer_filter: log::LevelFilter,
    log_viewer_auto_scroll: bool,
    logo_texture: Option<egui::TextureHandle>,

    // File-system watcher
    _fs_watcher: Option<RecommendedWatcher>,
    fs_changed: Arc<AtomicBool>,
    // Paths from rename events, collected so external renames (e.g. `mv` in a
    // terminal) can be matched to open tabs instead of closing them as deleted.
    pub(super) fs_rename_paths: Arc<Mutex<Vec<PathBuf>>>,
    last_fs_rescan: Instant,
    egui_ctx: Arc<OnceLock<egui::Context>>,

    // Status bar message (auto-dismisses after a few seconds)
    status_message: Option<(String, Instant)>,

    // Source integration
    pub(super) sources: SourceState,

    // Search
    pub(super) search: SearchState,

    // Task lifecycle management
    task_handles: Vec<TaskHandle>,

    // Agent system (format, lint, build, test)
    pub(super) agent_state: AgentRunState,

    // LSP integration
    pub(super) lsp: LspManager,
    /// Fallback word for LSP go-to-definition (used when LSP returns no result).
    pub(super) lsp_goto_def_fallback_word: Option<String>,

    // Animation: highlight flash when cue moves between kanban columns
    cue_move_flash: HashMap<i64, Instant>,

    // Cue cards with fully expanded text (for long cues)
    cue_text_expanded: HashSet<i64>,

    // Expanded activity logbooks (cue IDs with open logbook)
    logbook_expanded: HashSet<i64>,
    /// Last rendered height of each cue card, so cards scrolled out of view
    /// can reserve their space without being laid out.
    cue_card_heights: HashMap<i64, f32>,

    // Cached activity logbook data (avoids DB queries every frame for expanded cues)
    activity_cache: HashMap<i64, (Vec<crate::db::ActivityEntry>, Vec<crate::db::AgentRunEntry>)>,

    // Expanded agent output entries in activity logbook, keyed by
    // (cue ID, timestamp + event text)
    agent_output_expanded: HashSet<(i64, String)>,

    // Per-cue agent runs viewer (cue ID whose agent runs to show in central panel)
    show_agent_runs_for_cue: Option<i64>,
    cached_agent_runs_for_cue: (Option<i64>, Vec<crate::db::AgentRunEntry>),

    // OpenCode models (cached from CLI)
    pub(super) opencode_models: Vec<String>,
    opencode_models_loading: bool,
    // One-shot guard: the CLI returns an empty Vec on failure, so an
    // is_empty() check alone would respawn the fetch every frame.
    pub(super) opencode_models_fetch_attempted: bool,
    opencode_models_rx: mpsc::Receiver<Vec<String>>,

    // Gemini models (cached from CLI)
    pub(super) gemini_models: Vec<String>,
    gemini_models_loading: bool,
    pub(super) gemini_models_fetch_attempted: bool,
    gemini_models_rx: mpsc::Receiver<Vec<String>>,

    // Agent run history cleanup tracking
    last_agent_cleanup: Instant,

    // Run queue: cues waiting to run after all running cues finish (FIFO order)
    run_queue: Vec<i64>,

    // Follow-up prompts queued for currently running cues (cue_id -> FIFO list of prompts)
    follow_up_queue: HashMap<i64, Vec<String>>,

    // Most recent follow-up prompt text actually sent for a cue (cue_id -> text).
    // Used as the basis for the commit message so the commit reflects the latest
    // instruction rather than the original cue.
    last_follow_up: HashMap<i64, String>,

    // Scheduled runs: cue_id -> when to trigger (wall-clock so sleep doesn't delay)
    scheduled_runs: HashMap<i64, SystemTime>,

    // Schedule input text per cue (visible when toggled)
    schedule_inputs: HashMap<i64, String>,

    // Tag input per cue (visible when toggled via overflow menu)
    tag_inputs: HashMap<i64, String>,

    // Tag input for "Tag All Review" (visible when toggled)
    tag_all_review_input: Option<String>,

    // Inbox folder files (cached, rescanned on fs change)
    inbox_files: Vec<PathBuf>,

    // Lava lamp enlarged toggle
    lava_lamp_big: bool,

    // Pending play with template variables awaiting user input
    pending_play: Option<PendingPlay>,

    // "git init" confirmation: path that is a directory but not a git repo
    git_init_confirm: Option<PathBuf>,

    // Execution-capable .Dirigent/settings.json fields awaiting user approval
    pending_trust: Option<crate::settings::PendingTrust>,

    // Trust hash the user declined this session (suppresses re-prompting
    // until the settings file changes again or the repo is switched)
    declined_trust_hash: Option<String>,

    // Go-to-definition background search
    goto_def_tx: mpsc::Sender<(u64, PathBuf, usize, String)>,
    goto_def_rx: mpsc::Receiver<(u64, PathBuf, usize, String)>,
    goto_def_gen: u64,
    goto_def_cancel: Arc<AtomicBool>,

    // Cached prompt analysis (avoids re-analysis every frame when input unchanged)
    cached_prompt_input: String,
    cached_prompt_hints: Vec<crate::prompt_hints::PromptHint>,
    cached_prompt_suggestions: Vec<crate::prompt_suggestions::PromptSuggestion>,

    // Cached cue-derived data (recomputed only in reload_cues, not every frame)
    cached_has_running_cue: bool,
    cached_heading_text: String,
    cached_unique_labels: Vec<String>,
    /// Generation counter bumped on reload_cues; used to invalidate lines_with_cues cache.
    cue_generation: u64,
    /// Cached lines_with_cues for the code viewer (file path + cue generation → map).
    cached_lines_with_cues: LinesWithCuesCache,

    // Prompt history search
    prompt_history_query: String,
    prompt_history_results: Vec<crate::db::CueHistoryRow>,
    prompt_history_active: bool,

    // Cached total cost (refreshed when executions complete, avoids SQL aggregate per frame)
    cached_total_cost: f64,

    // Cached latest execution metrics per cue (avoids DB reads during repaint)
    latest_exec_cache: HashMap<i64, crate::db::ExecutionMetrics>,

    // Per-cue warning messages (e.g. rate limit hit), shown on the cue card
    cue_warnings: HashMap<i64, String>,

    // Pending file/directory delete confirmation (path, is_dir)
    pending_file_delete: Option<(PathBuf, bool)>,
    /// A hunk discard awaiting confirmation (see `hunk_staging`).
    pending_hunk_discard: Option<hunk_staging::PendingHunkDiscard>,

    // Inline rename in file tree
    rename_target: Option<PathBuf>,
    rename_buffer: String,
    rename_focus_requested: bool,

    // Notion "mark done" async state
    notion_done_op: AsyncOp<Result<i64, String>>,

    // Cache of cue IDs that have been marked done in Notion (avoids DB reads during repaint)
    notion_done_cache: HashSet<i64>,

    // Notion object listing for settings dropdown (source index → objects).
    // Raw receivers rather than AsyncOps: the source index travels alongside
    // the channel so a result can be attributed even if the worker dies.
    notion_objects: HashMap<usize, Vec<crate::sources::NotionObject>>,
    notion_objects_rx: Option<NotionObjectsReceiver>,
    notion_objects_error: HashMap<usize, String>,

    // Result of the last manual "Fetch Now" per source (settings dialog).
    // `Ok(count)` on success, `Err(message)` on failure — shown inline next to
    // the button so the user sees feedback without hunting in the status bar.
    source_fetch_rx: Option<(usize, mpsc::Receiver<Result<usize, String>>)>,
    source_fetch_status: HashMap<usize, Result<usize, String>>,

    // Workflow plan state
    workflow_plan: Option<crate::workflow::WorkflowPlan>,
    workflow_op: AsyncOp<WorkflowResult>,
    /// Warning from workflow plan parsing (e.g. missing cues, fallback).
    workflow_warning: Option<String>,
    /// Whether the workflow graph overlay is visible (separate from plan existence).
    show_workflow_graph: bool,
    /// Snapshot of Inbox cue IDs when the workflow plan was created, for change detection.
    workflow_inbox_snapshot: Vec<i64>,

    // Split cue async state
    split_cue_source_id: Option<i64>,
    split_cue_op: AsyncOp<SplitCueResult>,
    split_cue_cancel: Arc<AtomicBool>,

    // Split-commit grouping async state: the "Commit Changes" button groups the
    // working tree into logical change sets via the CLI, then feeds them to the
    // commit dialog's queue.
    change_set_op: AsyncOp<change_set_analysis::ChangeSetResult>,
    /// A queued change-set group being committed. `Ok` carries the paths whose
    /// hunk mapping failed and were committed whole.
    partial_commit_op: AsyncOp<Result<Vec<String>, String>>,
    /// Cancellation flag for the in-flight change-set CLI run.
    change_set_cancel: Arc<AtomicBool>,

    // "Analyze Changes over" (read-only cross-branch range analysis)
    analyze_over_base: String,
    analyze_over_head: String,
    analyze_over_op: AsyncOp<change_set_analysis::AnalyzeOverResult>,
    analyze_over_cancel: Arc<AtomicBool>,
    analyze_over_result: Option<change_set_analysis::AnalyzeOver>,

    // Folder "Compare to…" async state. A raw receiver rather than an
    // AsyncOp: the worker streams multiple progress messages per run.
    folder_compare_rx: Option<mpsc::Receiver<folder_compare::FolderCompareMsg>>,

    // Custom theme editor dialog
    custom_theme_edit: Option<CustomThemeEdit>,

    // Settings "Test Connection" probe of the selected CLI provider
    connection_test: Option<ConnectionTest>,

    // Deferred auto-commit: cue IDs waiting for AfterRun agents to finish
    pending_auto_commits: Vec<i64>,
    // Cue IDs where the user was viewing the log when auto-commit was deferred;
    // closing the log without explicitly accepting should skip the auto-commit.
    user_reviewed_auto_commits: HashSet<i64>,
    // Cues that need an auto-continue reply after tracking state is flushed
    pending_auto_continues: Vec<i64>,

    // SSH remote connections (dedicated worker thread)
    ssh_worker: Option<ssh::SshWorkerHandle>,
    ssh_remote_entries: Vec<ssh::RemoteEntry>,
    ssh_remote_path: String,
    ssh_connect_op: AsyncOp<Result<ssh::SshWorkerHandle, String>>,
    ssh_expanded_dirs: HashSet<String>,
    ssh_listing: bool,
    ssh_reading_file: Option<String>,
    show_ssh_panel: bool,
    ssh_test_op: AsyncOp<Result<String, String>>,

    // Frame timing for status bar display
    last_frame_time: Duration,
    last_poll_time: Duration,
    last_render_time: Duration,
    last_render_file_tree_time: Duration,
    last_render_cue_pool_time: Duration,
    last_render_code_viewer_time: Duration,
}

/// State for the custom theme editor dialog.
pub(super) struct CustomThemeEdit {
    pub theme: CustomTheme,
    /// Index into `settings.custom_themes` when editing; `None` for a new theme.
    pub editing_index: Option<usize>,
    /// AI prompt text for generating theme colors.
    pub ai_prompt: String,
    /// In-flight AI theme generation.
    pub ai_op: AsyncOp<Result<CustomTheme, String>>,
    /// Last error from AI generation.
    pub ai_error: Option<String>,
    /// Cancellation token for in-flight AI generation.
    pub ai_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl CustomThemeEdit {
    pub(crate) fn new(theme: CustomTheme, editing_index: Option<usize>) -> Self {
        Self {
            theme,
            editing_index,
            ai_prompt: String::new(),
            ai_op: AsyncOp::default(),
            ai_error: None,
            ai_cancel: Default::default(),
        }
    }
}

/// Try to detect a PR number for the current branch using `gh pr view`.
fn detect_pr_number_from_branch(project_root: &std::path::Path, _branch: &str) -> Option<u32> {
    let output = std::process::Command::new("gh")
        .args(["pr", "view", "--json", "number", "-q", ".number"])
        .current_dir(project_root)
        .output()
        .ok()?;
    if output.status.success() {
        let s = String::from_utf8_lossy(&output.stdout);
        s.trim().parse().ok()
    } else {
        None
    }
}

/// Detect the PR number and URL for the current branch using `gh pr view`.
fn detect_pr_info(project_root: &std::path::Path) -> Option<(u32, String)> {
    let output = std::process::Command::new("gh")
        .args([
            "pr",
            "view",
            "--json",
            "number,url",
            "-q",
            "[.number, .url] | @tsv",
        ])
        .current_dir(project_root)
        .output()
        .ok()?;
    if output.status.success() {
        let s = String::from_utf8_lossy(&output.stdout);
        let s = s.trim();
        let mut parts = s.splitn(2, '\t');
        let number: u32 = parts.next()?.parse().ok()?;
        let url = parts.next()?.to_string();
        Some((number, url))
    } else {
        None
    }
}

/// Upper bound on buffered rename-event paths; beyond this a mass rename
/// (e.g. an external branch checkout) is in progress and pairing individual
/// renames is unreliable, so further paths are dropped.
const FS_RENAME_BUFFER_CAP: usize = 256;

fn start_fs_watcher(
    root: &Path,
    changed: &Arc<AtomicBool>,
    rename_paths: &Arc<Mutex<Vec<PathBuf>>>,
    egui_ctx: &Arc<OnceLock<egui::Context>>,
) -> Option<RecommendedWatcher> {
    let flag = Arc::clone(changed);
    let renames = Arc::clone(rename_paths);
    let ctx = Arc::clone(egui_ctx);
    let mut watcher =
        notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
            if let Ok(event) = res {
                use notify::EventKind;
                use notify::event::ModifyKind;
                match event.kind {
                    EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_) => {
                        if matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)))
                            && let Ok(mut paths) = renames.lock()
                            && paths.len() < FS_RENAME_BUFFER_CAP
                        {
                            paths.extend(event.paths.iter().cloned());
                        }
                        flag.store(true, Ordering::Relaxed);
                        if let Some(ctx) = ctx.get() {
                            ctx.request_repaint();
                        }
                    }
                    _ => {}
                }
            }
        })
        .ok()?;
    watcher.watch(root, RecursiveMode::Recursive).ok()?;
    Some(watcher)
}

fn load_initial_project_state(
    skip_scan: bool,
    project_root: &Path,
    db: &Database,
    settings: &Settings,
) -> InitialProjectState {
    if skip_scan {
        return InitialProjectState::empty();
    }
    let file_tree = FileTree::scan(project_root).ok();
    let cues = db.all_cues_limited_archived(10).unwrap_or_default();
    let archived_cue_count = db.archived_cue_count().unwrap_or(0);
    let (git_info, dirty_files, ahead_of_remote) = initial_vcs_state(project_root, settings);
    let limit = 10_usize.max(ahead_of_remote);
    let (commit_history, commit_history_total) =
        initial_commit_history(project_root, settings, limit);
    let worktrees = initial_worktrees(project_root, settings);
    InitialProjectState {
        file_tree,
        cues,
        archived_cue_count,
        git_info,
        dirty_files,
        ahead_of_remote,
        commit_history,
        commit_history_total,
        worktrees,
    }
}

impl InitialProjectState {
    fn empty() -> Self {
        Self {
            file_tree: None,
            cues: Vec::new(),
            archived_cue_count: 0,
            git_info: None,
            dirty_files: HashMap::new(),
            ahead_of_remote: 0,
            commit_history: Vec::new(),
            commit_history_total: 0,
            worktrees: Vec::new(),
        }
    }
}

/// Branch info and the ahead-of-remote count for the first frame. The dirty
/// file set is left empty: it is filled by the background refresh spawned at
/// the end of `DirigentApp::new`, so startup does not wait for `git status`.
fn initial_vcs_state(
    project_root: &Path,
    settings: &Settings,
) -> (Option<git::GitInfo>, HashMap<String, char>, usize) {
    match settings.vcs_backend {
        VcsBackend::Jj => {
            let jj_path = &settings.jj_cli_path;
            (
                jj::jj_read_info(project_root, jj_path),
                HashMap::new(),
                jj::jj_get_ahead_of_remote(project_root, jj_path),
            )
        }
        VcsBackend::Git => (
            git::read_git_info(project_root),
            HashMap::new(),
            git::get_ahead_of_remote(project_root),
        ),
    }
}

fn initial_commit_history(
    project_root: &Path,
    settings: &Settings,
    limit: usize,
) -> (Vec<git::CommitInfo>, usize) {
    match settings.vcs_backend {
        VcsBackend::Jj => {
            let jj_path = &settings.jj_cli_path;
            (
                jj::jj_read_commit_history(project_root, limit, jj_path),
                jj::jj_count_commits(project_root, jj_path),
            )
        }
        VcsBackend::Git => (
            git::read_commit_history(project_root, limit),
            git::count_commits(project_root),
        ),
    }
}

fn initial_worktrees(project_root: &Path, settings: &Settings) -> Vec<git::WorktreeInfo> {
    match settings.vcs_backend {
        VcsBackend::Jj => {
            jj::jj_list_workspaces(project_root, &settings.jj_cli_path).unwrap_or_default()
        }
        VcsBackend::Git => git::list_worktrees(project_root).unwrap_or_default(),
    }
}

impl DirigentApp {
    pub fn new(project_root: PathBuf, skip_scan: bool) -> Self {
        // A locked, corrupt or permission-denied database used to panic here,
        // killing the app before any UI existed to explain why. Fall back to an
        // in-memory database so the window opens, and surface a recovery dialog
        // (see `render_db_error_dialog`). If even that fails the process is
        // unusable and panicking is the honest outcome.
        let (db, db_open_error) = match Database::open(&project_root) {
            Ok(db) => (db, None),
            Err(e) => {
                let message = format!("{e:#}");
                log::error!("Failed to open database at {project_root:?}: {message}");
                let db = Database::open_in_memory()
                    .expect("in-memory database fallback must be constructible");
                (db, Some(DbOpenError { message }))
            }
        };
        let settings_load = settings::load_settings(&project_root);
        let pending_trust = settings_load.pending_trust;
        let settings_warning = settings_load.warning;
        let mut settings = settings_load.settings;
        // Apply one-time settings migrations (e.g. updated default plays).
        if db.migrate_settings(&mut settings).unwrap_or_else(|e| {
            log::warn!("settings migration error: {e:#}");
            false
        }) {
            // While the repo's settings await trust approval, skip the
            // write-back so the unapproved file is not clobbered.
            if pending_trust.is_none()
                && let Err(e) = settings::save_settings(&project_root, &settings)
            {
                log::warn!("Failed to save migrated settings: {e}");
            }
        }
        // Seed the in-session recent_repos from the global list so the repo
        // picker always shows previously opened projects, even on first launch.
        settings.recent_repos = settings::load_global_recent_projects();

        // When launched from Finder without a project (skip_scan=true), the
        // project_root is $HOME.  Scanning $HOME recursively touches ~/Music,
        // ~/Movies, and ~/Library which triggers the macOS TCC "would like to
        // access Apple Music" permission dialog.  Skip everything that walks
        // the file system until the user picks a real repo.
        let InitialProjectState {
            file_tree,
            cues,
            archived_cue_count,
            git_info,
            dirty_files,
            ahead_of_remote,
            commit_history,
            commit_history_total,
            worktrees,
        } = load_initial_project_state(skip_scan, &project_root, &db, &settings);
        let mut _fs_watcher = None;

        let fs_changed = Arc::new(AtomicBool::new(false));
        let fs_rename_paths = Arc::new(Mutex::new(Vec::new()));
        let egui_ctx = Arc::new(OnceLock::new());

        // Start the watcher using the same Arcs the app will store,
        // so the watcher can actually signal changes to the app.
        if !skip_scan {
            _fs_watcher = start_fs_watcher(&project_root, &fs_changed, &fs_rename_paths, &egui_ctx);
            split_cue::cleanup_stale_split_references(&project_root, &db);
        }

        let (file_tree_tx, file_tree_rx) = mpsc::channel();
        let (file_tree_error_tx, file_tree_error_rx) = mpsc::channel();
        let (search_result_tx, search_result_rx) = mpsc::channel();
        let (goto_def_tx, goto_def_rx) = mpsc::channel();
        let (git_status_tx, git_status_rx) = mpsc::channel();

        let syntax_theme = if settings.theme.is_dark() {
            egui_extras::syntax_highlighting::CodeTheme::dark(12.0)
        } else {
            egui_extras::syntax_highlighting::CodeTheme::light(12.0)
        };

        let semantic = settings
            .theme
            .semantic_colors_with_diff_scheme(settings.diff_color_scheme.clone());
        let initial_total_cost = db.total_cost().unwrap_or(0.0);
        let initial_exec_cache = db.get_all_latest_execution_metrics().unwrap_or_default();

        let (graph_rows, graph_max_lanes) = git::graph::compute_graph(&commit_history);

        let initial_has_running = cues.iter().any(|c| c.status == CueStatus::Ready);
        let initial_heading = cue_pool::helpers::build_heading_text(&cues);
        let initial_labels = cue_pool::helpers::collect_unique_labels(&cues, &settings.sources);
        let initial_inbox_files: Vec<PathBuf> = scan_inbox_folder(&project_root)
            .into_iter()
            .filter(|path| should_keep_inbox_file(&db, path))
            .collect();

        let mut lsp_manager = LspManager::new(project_root.clone(), &settings.agent_shell_init);
        if settings.lsp_enabled
            && let Err(e) = lsp_manager.start_servers(&settings.lsp_servers)
        {
            log::error!("[lsp] Failed to start servers: {}", e);
            lsp_manager.log(e);
        }

        // Dirty files and changed-line markers arrive from the first
        // background VCS refresh (spawned below) instead of blocking the
        // first frame on `git status` plus a `git diff` subprocess.
        let initial_diff_lines = HashMap::new();

        let mut app = DirigentApp {
            project_root,
            db,
            db_open_error,
            file_tree,
            expanded_dirs: HashSet::new(),
            file_tree_tx,
            file_tree_rx,
            file_tree_error_tx,
            file_tree_error_rx,
            file_tree_scanning: false,
            viewer: CodeViewerState {
                tabs: Vec::new(),
                active_tab: None,
                scroll_to_line: None,
                syntax_theme,
                nav_history: NavigationHistory::new(),
                quick_open_active: false,
                quick_open_query: String::new(),
                quick_open_selected: 0,
                quick_open_show_ignored: false,
                show_outline: true,
                scroll_to_heading: None,
            },
            cues,
            archived_cue_count,
            cached_filtered_archived_count: archived_cue_count,
            archived_cue_limit: 10,
            confirm_delete_archived: false,
            claude: ClaudeRunState::new(),
            diff_review: None,
            git_status_tx,
            git_status_rx,
            git_refresh_seq: std::cell::Cell::new(0),
            git_refresh_applied: 0,
            git: GitState {
                info: git_info,
                diff_lines: initial_diff_lines,
                dirty_files,
                dirty_dirs: HashSet::new(),
                show_git_view: false,
                git_view_diff_mode: GitViewDiffMode::DiffOnly,
                git_view_expanded_dirs: HashSet::new(),
                ahead_of_remote,
                commit_history,
                commit_history_total,
                commit_history_limit: 10,
                show_log: false,
                graph_rows,
                graph_max_lanes,
                history_cache_key: (String::new(), 0),
                worktrees,
                new_worktree_name: String::new(),
                available_branches: Vec::new(),
                own_branches: HashSet::new(),
                bookmark_push_statuses: HashMap::new(),
                push_op: AsyncOp::default(),
                push_error_message: String::new(),
                pr: PrState::default(),
                pull_op: AsyncOp::default(),
                merge_operation: None,
                conflict_files: Vec::new(),
                new_branch_name: String::new(),
                archived_dbs: Vec::new(),
                show_archived_dbs: false,
                pending_force_remove: None,
                pending_archive_msg: None,
                pending_delete_archive: None,
                hovered_graph_row: None,
                selected_files: HashSet::new(),
                move_to_branch_needs_focus: false,
                move_to_branch_name: String::new(),
                move_to_branch_op: AsyncOp::default(),
                move_to_branch_error_message: String::new(),
                create_bookmark_name: String::new(),
                create_bookmark_needs_focus: false,
                create_bookmark_op: AsyncOp::default(),
                suspicious_bookmarks: Vec::new(),
                cleanup_bookmark_op: AsyncOp::default(),
                squash_op: AsyncOp::default(),
                undo_op: AsyncOp::default(),
                abandon_empty_op: AsyncOp::default(),
                delete_bookmark_op: AsyncOp::default(),
                merged_bookmarks: Vec::new(),
                trunk_bookmarks: Vec::new(),
                merge_bookmark_op: AsyncOp::default(),
                commit_message_input: String::new(),
                commit_needs_focus: false,
                commit_review_cue_id: None,
                commit_queue: Vec::new(),
                commit_queue_pos: 0,
                commit_op: AsyncOp::default(),
                commit_pending_cue_id: None,
                commit_suggest_op: AsyncOp::default(),
                commit_files: Vec::new(),
                commit_in_background: false,
                commit_suggest_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                    false,
                )),
                active_bookmark: None,
                pr_number: None,
                pr_url: None,
                pr_detect_op: AsyncOp::default(),
                pr_detect_branch: String::new(),
                show_graph_view: false,
                graph_view_commits: Vec::new(),
                graph_view_rows: Vec::new(),
                graph_view_max_lanes: 0,
                graph_view_limit: 100,
                graph_view_exhausted: false,
                graph_view_last_load: None,
                graph_view_hovered_row: None,
            },
            settings,
            semantic,
            dialogs: DialogRegistry::default(),
            needs_theme_apply: true,
            playbook_expanded: false,
            sources_expanded: false,
            agents_expanded: false,
            commands_expanded: false,
            lsp_expanded: false,
            lsp_args_parse_warnings: std::collections::HashMap::new(),
            ssh_expanded: false,
            agents_init_language: crate::agents::AgentLanguage::Rust,
            lsp_init_language: crate::lsp::LspLanguage::Rust,
            global_prompt_input: String::new(),
            global_prompt_images: Vec::new(),
            repo_path_input: String::new(),
            cached_existing_repos: Vec::new(),
            editing_cue: None,
            reply_inputs: HashMap::new(),
            conversation_replies: HashMap::new(),
            conversation_reply_images: HashMap::new(),
            log_viewer_filter: log::LevelFilter::Trace,
            log_viewer_auto_scroll: true,
            logo_texture: None,
            _fs_watcher,
            fs_changed,
            fs_rename_paths,
            last_fs_rescan: Instant::now(),
            egui_ctx,
            status_message: None,
            sources: SourceState::new(),
            search: SearchState {
                in_file_query: String::new(),
                in_file_active: false,
                in_file_matches: Vec::new(),
                in_file_current: None,
                in_file_nav_flash: None,
                in_files_query: String::new(),
                in_files_active: false,
                in_files_results: Vec::new(),
                in_files_searching: false,
                search_result_tx,
                search_result_rx,
            },
            task_handles: Vec::new(),
            agent_state: AgentRunState::new(),
            lsp: lsp_manager,
            lsp_goto_def_fallback_word: None,
            cue_move_flash: HashMap::new(),
            cue_text_expanded: HashSet::new(),
            logbook_expanded: HashSet::new(),
            cue_card_heights: HashMap::new(),
            activity_cache: HashMap::new(),
            agent_output_expanded: HashSet::new(),
            show_agent_runs_for_cue: None,
            cached_agent_runs_for_cue: (None, Vec::new()),
            opencode_models: Vec::new(),
            opencode_models_loading: false,
            opencode_models_fetch_attempted: false,
            opencode_models_rx: mpsc::channel().1,

            gemini_models: Vec::new(),
            gemini_models_loading: false,
            gemini_models_fetch_attempted: false,
            gemini_models_rx: mpsc::channel().1,
            last_agent_cleanup: Instant::now(),
            run_queue: Vec::new(),
            follow_up_queue: HashMap::new(),
            last_follow_up: HashMap::new(),
            scheduled_runs: HashMap::new(),
            schedule_inputs: HashMap::new(),
            tag_inputs: HashMap::new(),
            tag_all_review_input: None,
            inbox_files: initial_inbox_files,
            lava_lamp_big: false,
            pending_play: None,
            git_init_confirm: None,
            pending_trust,
            declined_trust_hash: None,
            goto_def_tx,
            goto_def_rx,
            goto_def_gen: 0,
            goto_def_cancel: Arc::new(AtomicBool::new(false)),

            cached_prompt_input: String::new(),
            cached_prompt_hints: Vec::new(),
            cached_prompt_suggestions: Vec::new(),

            cached_has_running_cue: initial_has_running,
            cached_heading_text: initial_heading,
            cached_unique_labels: initial_labels,
            cue_generation: 0,
            cached_lines_with_cues: None,

            prompt_history_query: String::new(),
            prompt_history_results: Vec::new(),
            prompt_history_active: false,

            cached_total_cost: initial_total_cost,
            latest_exec_cache: initial_exec_cache,

            cue_warnings: HashMap::new(),

            pending_file_delete: None,
            pending_hunk_discard: None,

            rename_target: None,
            rename_buffer: String::new(),
            rename_focus_requested: false,
            notion_done_op: AsyncOp::default(),
            notion_done_cache: HashSet::new(),
            notion_objects: HashMap::new(),
            notion_objects_rx: None,
            notion_objects_error: HashMap::new(),
            source_fetch_rx: None,
            source_fetch_status: HashMap::new(),

            workflow_plan: None,
            workflow_op: AsyncOp::default(),
            workflow_warning: None,
            show_workflow_graph: false,
            workflow_inbox_snapshot: Vec::new(),

            split_cue_source_id: None,
            split_cue_op: AsyncOp::default(),
            split_cue_cancel: Arc::new(AtomicBool::new(false)),

            change_set_op: AsyncOp::default(),
            partial_commit_op: AsyncOp::default(),
            change_set_cancel: Arc::new(AtomicBool::new(false)),

            analyze_over_base: String::new(),
            analyze_over_head: String::new(),
            analyze_over_op: AsyncOp::default(),
            analyze_over_cancel: Arc::new(AtomicBool::new(false)),
            analyze_over_result: None,

            folder_compare_rx: None,

            custom_theme_edit: None,
            connection_test: None,

            pending_auto_commits: Vec::new(),
            user_reviewed_auto_commits: HashSet::new(),
            pending_auto_continues: Vec::new(),

            ssh_worker: None,
            ssh_remote_entries: Vec::new(),
            ssh_remote_path: String::new(),
            ssh_connect_op: AsyncOp::default(),
            ssh_expanded_dirs: HashSet::new(),
            ssh_listing: false,
            ssh_reading_file: None,
            show_ssh_panel: false,
            ssh_test_op: AsyncOp::default(),
            last_frame_time: Duration::ZERO,
            last_poll_time: Duration::ZERO,
            last_render_time: Duration::ZERO,
            last_render_file_tree_time: Duration::ZERO,
            last_render_cue_pool_time: Duration::ZERO,
            last_render_code_viewer_time: Duration::ZERO,
            mermaid: mermaid::MermaidCache::default(),
            mermaid_dialog: None,
        };
        app.git.recompute_dirty_dirs(&app.project_root);
        if let Some(warning) = settings_warning {
            app.set_status_message(warning);
        }
        if !skip_scan {
            app.maybe_detect_pr();
            app.spawn_git_refresh();
        }
        #[cfg(target_os = "macos")]
        update_macos_dock_icon(&app.settings.custom_dock_icon_path, &app.project_root);
        app
    }

    /// Return the project directory name (for telemetry and display).
    pub(crate) fn project_name(&self) -> String {
        self.project_root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    /// Return a short preview of a cue's text (first few words).
    fn cue_preview(&self, cue_id: i64) -> String {
        self.cues
            .iter()
            .find(|c| c.id == cue_id)
            .map(|c| {
                let words: Vec<&str> = c.text.split_whitespace().take(6).collect();
                let mut preview = words.join(" ");
                if c.text.split_whitespace().count() > 6 {
                    preview.push('\u{2026}');
                }
                preview
            })
            .unwrap_or_else(|| format!("Cue #{}", cue_id))
    }

    /// Ensure the logo texture is loaded (lazy, called once).
    fn ensure_logo_texture(&mut self, ctx: &egui::Context) {
        if self.logo_texture.is_none() {
            let img = if !self.settings.custom_dock_icon_path.is_empty() {
                image::open(&self.settings.custom_dock_icon_path)
                    .ok()
                    .map(|i| i.into_rgba8())
            } else {
                resolve_project_logo(&self.project_root)
                    .and_then(|p| image::open(p).ok())
                    .map(|i| i.into_rgba8())
            }
            .unwrap_or_else(|| {
                let png_bytes = include_bytes!("../../assets/logo.png");
                image::load_from_memory_with_format(png_bytes, image::ImageFormat::Png)
                    .expect("failed to decode logo.png")
                    .into_rgba8()
            });
            let size = [img.width() as usize, img.height() as usize];
            let pixels = img.into_raw();
            let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
            self.logo_texture =
                Some(ctx.load_texture("dirigent_logo", color_image, egui::TextureOptions::LINEAR));
        }
    }

    fn set_status_message(&mut self, msg: String) {
        self.status_message = Some((msg, Instant::now()));
    }

    /// Record the outcome of a database write whose failure would otherwise be
    /// invisible. `what` names the operation in past tense ("log activity",
    /// "update execution log"). Returns `true` when the write succeeded.
    ///
    /// Use this for bookkeeping writes (activity log entries, execution
    /// telemetry) where a failure is worth a log line but does not leave the UI
    /// showing state that was never persisted. For writes the user *can* see
    /// the effect of — status transitions, cue creation, execution records —
    /// use [`Self::db_report`] instead so the failure also reaches the status
    /// bar.
    fn db_log<T>(&self, what: &str, result: anyhow::Result<T>) -> bool {
        match result {
            Ok(_) => true,
            Err(e) => {
                log::error!("[db] {} failed: {:#}", what, e);
                false
            }
        }
    }

    /// Append an entry to a cue's activity log (the per-cue logbook).
    ///
    /// A failure is logged but not surfaced: the logbook records what happened,
    /// it is not state the rest of the UI reads back.
    fn log_cue_activity(&self, cue_id: i64, event: &str) {
        self.db_log("log activity", self.db.log_activity(cue_id, event));
    }

    /// Like [`Self::db_log`], but also surfaces the failure as a status
    /// message. Use for writes backing something the user just saw happen, so
    /// a DB hiccup cannot leave the cue pool showing a state that was never
    /// persisted. Returns `true` when the write succeeded.
    fn db_report<T>(&mut self, what: &str, result: anyhow::Result<T>) -> bool {
        if self.db_log(what, result) {
            return true;
        }
        self.set_status_message(format!("Database error: could not {} — not saved", what));
        false
    }

    fn format_elapsed(&self, cue_id: i64) -> String {
        if let Some(start) = self.claude.start_times.get(&cue_id) {
            let secs = start.elapsed().as_secs();
            if secs < 60 {
                format!("{}s", secs)
            } else {
                format!("{}:{:02}", secs / 60, secs % 60)
            }
        } else {
            String::new()
        }
    }

    /// How long ago the CLI/PTY last sent a log line ("ping") for this cue,
    /// formatted as a short "Ns ago" / "M:SS ago" string. Empty if nothing has
    /// arrived yet.
    fn format_last_message(&self, cue_id: i64) -> String {
        if let Some(last) = self.claude.last_message_times.get(&cue_id) {
            let secs = last.elapsed().as_secs();
            if secs < 60 {
                format!("{}s ago", secs)
            } else {
                format!("{}:{:02} ago", secs / 60, secs % 60)
            }
        } else {
            String::new()
        }
    }

    fn reload_file_tree(&mut self) {
        if self.file_tree_scanning {
            return;
        }
        self.file_tree_scanning = true;
        let root = self.project_root.clone();
        let tx = self.file_tree_tx.clone();
        let status_tx = self.file_tree_error_tx.clone();
        std::thread::spawn(move || match FileTree::scan(&root) {
            Ok(tree) => {
                let _ = tx.send(tree);
            }
            Err(e) => {
                let _ = status_tx.send(format!("File tree scan failed: {}", e));
            }
        });
    }

    fn reload_cues(&mut self) {
        let was_ready: std::collections::HashSet<i64> = self
            .cues
            .iter()
            .filter(|c| c.status == CueStatus::Ready)
            .map(|c| c.id)
            .collect();
        self.cues = self
            .db
            .all_cues_limited_archived(self.archived_cue_limit)
            .unwrap_or_default();
        self.archived_cue_count = self.db.archived_cue_count().unwrap_or(0);
        self.cached_filtered_archived_count = match &self.sources.filter {
            Some(label) => self.db.archived_cue_count_by_source(label).unwrap_or(0),
            None => self.archived_cue_count,
        };
        self.latest_exec_cache = self
            .db
            .get_all_latest_execution_metrics()
            .unwrap_or_default();
        self.notion_done_cache = self
            .db
            .get_cue_ids_with_activity_prefix("Marked done in Notion")
            .unwrap_or_default();
        // Prune per-cue maps for cues that are no longer loaded.
        let live_ids: std::collections::HashSet<i64> = self.cues.iter().map(|c| c.id).collect();
        self.conversation_replies
            .retain(|id, _| live_ids.contains(id));
        self.conversation_reply_images
            .retain(|id, _| live_ids.contains(id));
        self.reply_inputs.retain(|id, _| live_ids.contains(id));
        self.tag_inputs.retain(|id, _| live_ids.contains(id));
        self.cue_warnings.retain(|id, _| live_ids.contains(id));
        self.cue_text_expanded.retain(|id| live_ids.contains(id));
        self.logbook_expanded.retain(|id| live_ids.contains(id));
        self.cue_card_heights.retain(|id, _| live_ids.contains(id));
        self.agent_output_expanded
            .retain(|(cue_id, _)| live_ids.contains(cue_id));
        self.activity_cache.retain(|id, _| {
            self.cues
                .iter()
                .any(|c| c.id == *id && c.status != CueStatus::Ready)
                && !was_ready.contains(id)
        });
        // Recompute cue-derived caches (avoids scanning all cues every frame).
        self.cached_has_running_cue = self.cues.iter().any(|c| c.status == CueStatus::Ready);
        self.cached_heading_text = crate::app::cue_pool::helpers::build_heading_text(&self.cues);
        self.cached_unique_labels = crate::app::cue_pool::helpers::collect_unique_labels(
            &self.cues,
            &self.settings.sources,
        );
        self.cue_generation = self.cue_generation.wrapping_add(1);
    }

    /// Activate an Inbox cue: move to Ready, log activity, and trigger Claude.
    /// Returns `true` if the cue was activated.
    fn activate_inbox_cue(&mut self, id: i64, activity: &str) -> bool {
        if self
            .cues
            .iter()
            .any(|c| c.id == id && c.status == CueStatus::Inbox)
        {
            // If the cue cannot be moved to Ready it stays Inbox in the DB;
            // bail out rather than start a run the pool will never show.
            if !self.db_report(
                "move cue to Ready",
                self.db.update_cue_status(id, CueStatus::Ready),
            ) {
                return false;
            }
            self.db_log("log activity", self.db.log_activity(id, activity));
            self.cue_move_flash.insert(id, Instant::now());
            self.claude.expand_running = true;
            self.reload_cues();
            self.trigger_claude(id);
            // Verify the run actually started — trigger_claude may bail out
            // (e.g. home guard sync failure) leaving the cue stuck in Ready.
            if !self.claude.running_logs.contains_key(&id) {
                self.db_report(
                    "move cue back to Inbox",
                    self.db.update_cue_status(id, CueStatus::Inbox),
                );
                self.reload_cues();
                return false;
            }
            true
        } else {
            false
        }
    }

    /// Process scheduled runs: trigger any cue whose scheduled time has arrived.
    fn process_scheduled_runs(&mut self) {
        let now = SystemTime::now();
        let ready: Vec<i64> = self
            .scheduled_runs
            .iter()
            .filter(|&(_, &when)| now >= when)
            .map(|(&id, _)| id)
            .collect();
        for id in ready {
            self.scheduled_runs.remove(&id);
            self.activate_inbox_cue(id, "Scheduled run started");
        }
    }

    /// Process the run queue: start the next queued cue when no cues are currently running.
    fn process_run_queue(&mut self) {
        if self.run_queue.is_empty() {
            return;
        }
        let any_running = self.cached_has_running_cue;
        if !any_running {
            let id = self.run_queue.remove(0);
            self.activate_inbox_cue(id, "Queued run started");
        }
    }

    fn scan_and_filter_inbox(&self) -> Vec<PathBuf> {
        scan_inbox_folder(&self.project_root)
            .into_iter()
            .filter(|path| should_keep_inbox_file(&self.db, path))
            .collect()
    }

    /// Dismiss any overlay that occupies the central panel (settings, diff review, running log)
    /// so the code viewer becomes visible.
    fn dismiss_central_overlays(&mut self) {
        self.close_dialog(DialogId::Settings);
        self.diff_review = None;
        // Only clear conversation history when dismissing the log overlay, not
        // when opening it (process_show_running_log loads history first).
        if self.claude.show_log.is_some() {
            self.claude.conversation_history.clear();
        }
        self.claude.show_log = None;
        self.agent_state.show_output = None;
        self.show_agent_runs_for_cue = None;
        // workflow_plan is NOT cleared here — it stays until explicitly cancelled.
        // But the graph overlay is dismissed so the code viewer becomes visible.
        self.show_workflow_graph = false;
    }
}

fn should_keep_inbox_file(db: &Database, path: &Path) -> bool {
    let Ok(content) = std::fs::read_to_string(path) else {
        return true;
    };
    let checksum = compute_file_checksum(content.trim());
    let source_ref = format!("inbox#{}", path.display());
    match db.get_source_id_by_source_ref(&source_ref) {
        Ok(Some(stored)) => stored != checksum,
        _ => true,
    }
}

fn compute_file_checksum(content: &str) -> String {
    blake3::hash(content.as_bytes()).to_hex().to_string()
}

fn scan_inbox_folder(project_root: &Path) -> Vec<PathBuf> {
    let inbox_dir = project_root.join(".Dirigent").join("inbox");
    let Ok(entries) = std::fs::read_dir(&inbox_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
}

impl eframe::App for DirigentApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let frame_start = Instant::now();
        let ctx = ui.ctx();
        // Store egui context so the file watcher can request repaints
        let _ = self.egui_ctx.set(ctx.clone());

        // Apply theme if needed
        self.apply_theme(ctx);

        // Check for filesystem changes and rescan file tree (debounced)
        self.handle_fs_changes();

        // Reap finished/panicked worker threads
        self.reap_tasks();

        // Poll background results (file tree, search, go-to-definition)
        self.poll_background_results();

        // Poll for finished Mermaid diagram renders
        self.mermaid.poll(ctx);

        // Poll for Claude results
        self.process_claude_results();

        // Process scheduled runs (trigger when their time arrives)
        self.process_scheduled_runs();

        // Process run queue (start next queued cue when no cues are running)
        self.process_run_queue();

        // Poll for workflow analysis results
        self.process_workflow_result();

        // Poll for split cue results
        self.process_split_cue_result();

        // Poll for change-set analysis results
        self.process_change_set_result();
        self.process_partial_commit_result();

        // Poll for cross-branch range analysis results
        self.process_analyze_over_result();

        // Poll for folder comparison results
        self.process_folder_compare_result();

        // Poll for git push/pull/PR results
        self.process_push_result();
        self.process_pull_result();
        self.process_pr_result();
        self.process_pr_prefill_result();
        self.process_import_pr_result();
        self.process_pr_notify_result();
        self.process_move_to_branch_result();
        self.process_create_bookmark_result();
        self.process_cleanup_bookmark_result();
        self.process_squash_result();
        self.process_undo_result();
        self.process_commit_result();
        self.process_commit_suggestion();
        self.process_merge_bookmark_result();
        self.process_delete_bookmark_result();
        self.process_abandon_empty_result();

        // Poll for Notion done result
        self.process_notion_done_result();

        // Poll for Notion objects listing result (settings dropdown)
        self.process_notion_objects_result();

        // Poll for agent results (format, lint, build, test)
        self.process_agent_results();

        // Poll LSP servers for responses and notifications
        self.lsp.poll();

        // Poll SSH connection result
        self.process_ssh_connect_result();

        // Poll SSH worker responses (list_dir, read_file)
        self.process_ssh_responses();

        // Poll SSH test connection result
        self.process_ssh_test_result();

        // Process LSP results (definition, document symbols)
        self.process_lsp_results();

        // Poll external sources for new cues
        self.poll_sources();
        self.process_source_results();
        self.process_source_fetch_status();

        // Sync logs and periodic cleanup
        self.sync_logs_and_cleanup();

        // Schedule repaint intervals
        self.schedule_repaints(ctx);

        self.last_poll_time = frame_start.elapsed();

        // Handle drag & drop of files onto the window
        self.handle_drag_and_drop(ctx);

        // Handle keyboard shortcuts
        self.handle_global_shortcuts(ctx);

        // Render all panels and dialogs
        let render_start = Instant::now();
        self.render_panels_and_dialogs(ui);
        self.last_render_time = render_start.elapsed();

        self.last_frame_time = frame_start.elapsed();
    }
}

impl Drop for DirigentApp {
    fn drop(&mut self) {
        self.split_cue_cancel.store(true, Ordering::SeqCst);
        self.change_set_cancel.store(true, Ordering::SeqCst);
        self.analyze_over_cancel.store(true, Ordering::SeqCst);
        self.shutdown_tasks();
        // Agents run on their own threads with their own process groups; without
        // this, quitting mid-run orphaned the whole tree.
        self.agent_state.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_str_short_string() {
        assert_eq!(truncate_str("hello", 10), "hello");
    }

    #[test]
    fn truncate_str_exact_boundary() {
        assert_eq!(truncate_str("hello", 5), "hello");
    }

    #[test]
    fn truncate_str_ascii_truncation() {
        assert_eq!(truncate_str("hello world", 5), "hello");
    }

    #[test]
    fn truncate_str_empty_string() {
        assert_eq!(truncate_str("", 0), "");
        assert_eq!(truncate_str("", 10), "");
    }

    #[test]
    fn truncate_str_zero_max() {
        assert_eq!(truncate_str("hello", 0), "");
    }

    #[test]
    fn truncate_str_utf8_boundary() {
        // 'é' is 2 bytes (0xC3 0xA9), so "café" is 5 bytes
        let s = "café";
        assert_eq!(s.len(), 5);
        assert_eq!(truncate_str(s, 4), "caf");
        assert_eq!(truncate_str(s, 5), "café");
    }

    #[test]
    fn truncate_str_cjk_boundary() {
        let s = "日本語";
        assert_eq!(s.len(), 9);
        assert_eq!(truncate_str(s, 4), "日");
        assert_eq!(truncate_str(s, 6), "日本");
    }

    #[test]
    fn truncate_str_emoji_boundary() {
        let s = "a🚀b";
        assert_eq!(s.len(), 6);
        assert_eq!(truncate_str(s, 3), "a");
        assert_eq!(truncate_str(s, 5), "a🚀");
    }
}
