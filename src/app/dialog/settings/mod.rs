//! The Settings page.
//!
//! One page per category, picked from a left-hand list, rendered in the
//! central area so the cue pool stays visible while a provider or an agent
//! is being tested. Widgets bind to `self.settings` directly, so every edit
//! is live for the running app; **Save** writes `.Dirigent/settings.json`.
//! The snapshot taken when the page opens drives the dirty state, Discard,
//! the unsaved-changes prompt and the "changed on disk" bar.

mod advanced;
mod agents;
mod appearance;
mod commands;
mod connection_test;
mod fast_llm;
mod lsp;
mod playbook;
mod provider;
mod row;
mod runs;
#[cfg(test)]
mod screenshot;
mod security;
mod sources;
mod ssh;
mod vcs;

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;

use crate::agents::{AgentKind, AgentLanguage};
use crate::app::types::ConnectionTest;
use crate::app::{DialogId, DirigentApp, SPACE_MD, SPACE_SM, SPACE_XS, icon};
use crate::lsp::LspLanguage;
use crate::settings::{self, CliProvider, Settings, TrustCheck};

pub(crate) use row::ConfirmAction;

/// Below this central width (in font sizes; 520 px at 13 pt) the category
/// list turns into a combo box above the page: both side panels dragged
/// wide, or a small window.
const NARROW_LAYOUT_EM: f32 = 40.0;
/// Width of the category list in font sizes: "Language Servers  0/13" is 22
/// monospace characters, each about 0.6 em wide, plus the row padding.
const NAV_WIDTH_EM: f32 = 15.0;

/// The pages of the settings dialog, in navigation order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) enum SettingsCategory {
    #[default]
    Provider,
    Runs,
    FastLlm,
    Sources,
    Commands,
    Playbook,
    Agents,
    LanguageServers,
    VersionControl,
    Ssh,
    Appearance,
    Security,
    Advanced,
}

impl SettingsCategory {
    pub(crate) const ALL: [Self; 13] = [
        Self::Provider,
        Self::Runs,
        Self::FastLlm,
        Self::Sources,
        Self::Commands,
        Self::Playbook,
        Self::Agents,
        Self::LanguageServers,
        Self::VersionControl,
        Self::Ssh,
        Self::Appearance,
        Self::Security,
        Self::Advanced,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Provider => "Provider",
            Self::Runs => "Runs",
            Self::FastLlm => "Fast LLM",
            Self::Sources => "Sources",
            Self::Commands => "Commands",
            Self::Playbook => "Playbook",
            Self::Agents => "Agents",
            Self::LanguageServers => "Language Servers",
            Self::VersionControl => "Version Control",
            Self::Ssh => "SSH Servers",
            Self::Appearance => "Appearance",
            Self::Security => "Security & Trust",
            Self::Advanced => "Advanced",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Provider => "The coding-agent CLI that runs cues, and how it is invoked.",
            Self::Runs => "What goes into a run's prompt, and how a run continues.",
            Self::FastLlm => {
                "A lightweight, OpenAI-compatible model for helper calls such as summarizing \
                 a commit message. Defaults to a local Ollama endpoint."
            }
            Self::Sources => "External trackers and commands that feed cues into the Inbox.",
            Self::Commands => {
                "Prefix a cue with [name] to apply a command's prompt template; \
                 {task} stands for the cue text."
            }
            Self::Playbook => "Predefined prompts, available from the Playbook menu.",
            Self::Agents => {
                "Shell commands Dirigent runs around cues: formatters, linters, builds, tests."
            }
            Self::LanguageServers => {
                "Language servers for hover, go-to-definition and diagnostics in the code viewer."
            }
            Self::VersionControl => "Git or jj, and how commits are made.",
            Self::Ssh => "Remote hosts whose files can be browsed over SFTP.",
            Self::Appearance => {
                "Theme, fonts, animations and notifications. Changes preview immediately."
            }
            Self::Security => "Repository trust, agent permissions and the home-folder guard.",
            Self::Advanced => "Developer options and the settings file itself.",
        }
    }

    /// Navigation group; a separator is drawn where it changes.
    fn group(self) -> u8 {
        match self {
            Self::Provider | Self::Runs | Self::FastLlm => 0,
            Self::Sources | Self::Commands | Self::Playbook => 1,
            Self::Agents | Self::LanguageServers | Self::VersionControl | Self::Ssh => 2,
            Self::Appearance | Self::Security | Self::Advanced => 3,
        }
    }

    /// serde field names of [`Settings`] edited on this page. Every persisted
    /// field is on exactly one page (see the tests), so adding a field to
    /// `Settings` without giving it a UI fails the build's tests.
    pub(crate) fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Provider => &[
                "cli_provider",
                "claude_model",
                "claude_custom_models",
                "claude_cli_path",
                "claude_extra_args",
                "claude_env_vars",
                "claude_pre_run_script",
                "claude_post_run_script",
                "claude_use_pty",
                "opencode_model",
                "opencode_cli_path",
                "opencode_extra_args",
                "opencode_env_vars",
                "opencode_pre_run_script",
                "opencode_post_run_script",
                "gemini_model",
                "gemini_cli_path",
                "gemini_extra_args",
                "gemini_env_vars",
                "gemini_pre_run_script",
                "gemini_post_run_script",
                "codex_model",
                "codex_cli_path",
                "codex_extra_args",
                "codex_env_vars",
                "codex_pre_run_script",
                "codex_post_run_script",
                "acp_cli_path",
                "acp_extra_args",
                "acp_env_vars",
                "acp_pre_run_script",
                "acp_post_run_script",
                "herdr_cli_path",
            ],
            Self::Runs => &[
                "prompt_suggestions_enabled",
                "auto_context_file",
                "auto_context_git_diff",
                "auto_continue",
                "auto_continue_max",
                "dirigent_mcp_server_path",
                "dirigent_mcp_db_path",
            ],
            Self::FastLlm => &[
                "fast_llm_enabled",
                "fast_llm_provider",
                "fast_llm_base_url",
                "fast_llm_api_key",
                "fast_llm_model",
            ],
            Self::Sources => &["sources"],
            Self::Commands => &["commands"],
            Self::Playbook => &["playbook"],
            Self::Agents => &["agent_shell_init", "agents"],
            Self::LanguageServers => &["lsp_enabled", "lsp_servers"],
            Self::VersionControl => &[
                "vcs_backend",
                "jj_cli_path",
                "auto_commit",
                "commit_footer",
                "external_diff_tool",
            ],
            Self::Ssh => &["ssh_servers"],
            Self::Appearance => &[
                "theme",
                "custom_themes",
                "font_family",
                "font_size",
                "font_weight",
                "diff_color_scheme",
                "running_animation",
                "claude_code_display_name",
                "heartbeat_style",
                "custom_dock_icon_path",
                "notify_sound",
                "notify_popup",
            ],
            Self::Security => &[
                "allow_dangerous_skip_permissions",
                "allow_home_folder_access",
            ],
            Self::Advanced => &["show_frame_timing"],
        }
    }

    /// Synonyms for the navigation filter, on top of the label and field names.
    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Provider => &[
                "claude",
                "opencode",
                "gemini",
                "codex",
                "acp",
                "herdr",
                "model",
                "cli",
                "yolo",
                "pty",
                "path",
                "agent command",
                "test connection",
                "env",
            ],
            Self::Runs => &[
                "prompt",
                "context",
                "diff",
                "continue",
                "mcp",
                "suggestions",
            ],
            Self::FastLlm => &["ollama", "openai", "api key", "base url", "fast", "llm"],
            Self::Sources => &[
                "github",
                "issues",
                "slack",
                "notion",
                "trello",
                "asana",
                "sonarqube",
                "sentry",
                "mcp",
                "poll",
                "token",
                "inbox",
            ],
            Self::Commands => &[
                "plan", "test", "refactor", "review", "fix", "template", "cli args",
            ],
            Self::Playbook => &["play", "prompt", "template"],
            Self::Agents => &[
                "format",
                "lint",
                "build",
                "test",
                "trigger",
                "shell init",
                "timeout",
            ],
            Self::LanguageServers => {
                &["lsp", "rust-analyzer", "diagnostics", "hover", "definition"]
            }
            Self::VersionControl => &[
                "git",
                "jj",
                "jujutsu",
                "vcs",
                "commit",
                "footer",
                "auto-commit",
                "diff tool",
            ],
            Self::Ssh => &["sftp", "remote", "host", "key", "password"],
            Self::Appearance => &[
                "theme",
                "font",
                "size",
                "weight",
                "dark",
                "light",
                "lava lamp",
                "heartbeat",
                "animation",
                "diff colors",
                "dock icon",
                "notification",
                "sound",
                "popup",
            ],
            Self::Security => &[
                "trust",
                "permissions",
                "dangerously",
                "skip",
                "home",
                "guard",
                "hook",
            ],
            Self::Advanced => &["frame timing", "debug", "settings.json", "reload", "reveal"],
        }
    }

    fn matches(self, needle: &str) -> bool {
        self.label().to_lowercase().contains(needle)
            || self.fields().iter().any(|f| f.contains(needle))
            || self.keywords().iter().any(|k| k.contains(needle))
    }

    /// Every field on the page is execution-capable: the page carries one
    /// trust badge in its header instead of a glyph on every row.
    pub(crate) fn fully_gated(self) -> bool {
        !self.fields().is_empty()
            && self
                .fields()
                .iter()
                .all(|f| !settings::is_repo_safe_field(f))
    }

    /// The page has at least one execution-capable field (all but Advanced).
    fn has_gated_fields(self) -> bool {
        self.fields()
            .iter()
            .any(|f| !settings::is_repo_safe_field(f))
    }

    fn neighbour(self, step: isize) -> Self {
        let n = Self::ALL.len() as isize;
        let i = Self::ALL.iter().position(|c| *c == self).unwrap_or(0) as isize;
        Self::ALL[(i + step).rem_euclid(n) as usize]
    }
}

/// Models a CLI can enumerate (OpenCode, Gemini), fetched on a thread.
#[derive(Default)]
pub(crate) struct ModelList {
    pub(crate) models: Vec<String>,
    loading: bool,
    /// One-shot guard: the CLI returns an empty list on failure, so emptiness
    /// alone would respawn the fetch every frame.
    fetch_attempted: bool,
    rx: Option<mpsc::Receiver<Vec<String>>>,
}

impl ModelList {
    fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(models) => {
                self.models = models;
                self.loading = false;
                self.rx = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.loading = false;
                self.rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn needs_fetch(&self) -> bool {
        self.models.is_empty() && !self.loading && !self.fetch_attempted
    }

    fn start(
        &mut self,
        ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>,
        fetch: impl FnOnce() -> Vec<String> + Send + 'static,
    ) {
        self.loading = true;
        self.fetch_attempted = true;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(fetch());
            if let Some(c) = ctx.get() {
                c.request_repaint();
            }
        });
    }
}

/// An SSH "Test Connection" in flight or finished, shown inline on its card.
pub(crate) struct SshTest {
    pub(crate) idx: usize,
    pub(crate) started: Instant,
    pub(crate) outcome: Option<(Result<String, String>, Duration)>,
}

/// A modal question the page asks before it does something irreversible.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SettingsPrompt {
    /// Close or Esc with unsaved changes: Save, Discard or keep editing.
    UnsavedChanges,
    /// Save in an untrusted repository would overwrite its withheld values.
    SaveUntrusted { close_after: bool },
}

/// The persisted settings when the page opened or last saved: the baseline
/// for the dirty state, Discard and external-change detection.
struct Snapshot {
    settings: Settings,
    json: String,
    disk_fingerprint: Option<String>,
}

/// Everything the settings page keeps between frames. Replaces the section
/// booleans, init languages, model caches and the connection test that used
/// to live directly on [`DirigentApp`].
pub(crate) struct SettingsPageState {
    pub(crate) category: SettingsCategory,
    /// `Some` while an editing session is active: the page is open, or was
    /// left with unsaved changes (see [`DirigentApp::on_settings_closed`]).
    snapshot: Option<Snapshot>,
    pub(crate) filter: String,
    filter_prev: String,
    /// `.Dirigent/settings.json` changed on disk while the page was open.
    pub(crate) disk_changed: bool,
    pub(crate) prompt: Option<SettingsPrompt>,
    /// Two-step confirmation armed for Reset Defaults / Initialize.
    pub(crate) confirm: Option<ConfirmAction>,
    pub(crate) agents_init_language: AgentLanguage,
    pub(crate) lsp_init_language: LspLanguage,
    /// Per-server-id warning when shlex fails to parse the arguments field.
    pub(crate) lsp_args_parse_warnings: HashMap<String, String>,
    pub(crate) opencode_models: ModelList,
    pub(crate) gemini_models: ModelList,
    pub(crate) connection_test: Option<ConnectionTest>,
    pub(crate) ssh_test: Option<SshTest>,
    /// Text buffer for the Claude custom-models editor (one model per line).
    claude_custom_models_text: String,
    /// Cached "found" check for the Dirigent MCP binary: (configured value, found).
    mcp_bin_check: Option<(String, bool)>,
    /// Trust status of the on-disk settings file, refreshed when the page
    /// opens and after Save / Reload.
    trust: Option<TrustCheck>,
}

impl Default for SettingsPageState {
    fn default() -> Self {
        Self {
            category: SettingsCategory::default(),
            snapshot: None,
            filter: String::new(),
            filter_prev: String::new(),
            disk_changed: false,
            prompt: None,
            confirm: None,
            agents_init_language: AgentLanguage::Rust,
            lsp_init_language: LspLanguage::Rust,
            lsp_args_parse_warnings: HashMap::new(),
            opencode_models: ModelList::default(),
            gemini_models: ModelList::default(),
            connection_test: None,
            ssh_test: None,
            claude_custom_models_text: String::new(),
            mcp_bin_check: None,
            trust: None,
        }
    }
}

impl SettingsPageState {
    /// Number of execution-capable fields the repository's file sets.
    fn withheld_field_count(&self) -> usize {
        self.trust.as_ref().map_or(0, |t| t.fields.len())
    }
}

/// What the page asked for this frame; applied after rendering so no widget
/// closure needs `&mut self` for anything beyond its own field.
#[derive(Default)]
struct SettingsActions {
    save: bool,
    discard: bool,
    close: bool,
    refresh_models: Option<CliProvider>,
    fetch_source: Option<usize>,
    view_agent_log: Option<AgentKind>,
    reload_from_disk: bool,
    keep_mine: bool,
    review_trust: bool,
    init_jj: bool,
}

// ---------------------------------------------------------------------------
// Session: open, snapshot, dirty state, close
// ---------------------------------------------------------------------------

impl DirigentApp {
    /// Single entry point for showing the page: the menus, ⌘, and the
    /// agent-log round trip all come through here.
    pub(in crate::app) fn open_settings(&mut self, category: SettingsCategory) {
        if self.settings_page.snapshot.is_none() {
            // Not editing: pick up external edits first, then take the baseline.
            self.reload_settings_from_disk();
            self.begin_settings_session();
        }
        self.dismiss_central_overlays_except_settings();
        self.settings_page.category = category;
        self.dialogs.open(DialogId::Settings);
    }

    /// Whether an editing session is active. Disk reloads are suppressed
    /// meanwhile and surfaced as the "changed on disk" bar instead, so an
    /// agent writing settings.json can no longer silently drop the user's
    /// unsaved edits.
    pub(in crate::app) fn settings_editing(&self) -> bool {
        self.settings_page.snapshot.is_some() || self.dialogs.is_open(DialogId::Settings)
    }

    pub(in crate::app) fn settings_dirty(&self) -> bool {
        self.settings_page
            .snapshot
            .as_ref()
            .is_some_and(|s| s.json != self.settings.persisted_json())
    }

    fn begin_settings_session(&mut self) {
        let fingerprint = settings::settings_file_fingerprint(&self.project_root);
        let trust = settings::evaluate_repo_trust(&self.project_root);
        let page = &mut self.settings_page;
        page.snapshot = Some(Snapshot {
            settings: self.settings.clone(),
            json: self.settings.persisted_json(),
            disk_fingerprint: fingerprint,
        });
        page.disk_changed = false;
        page.claude_custom_models_text = self.settings.claude_custom_models.join("\n");
        page.trust = Some(trust);
    }

    /// The in-memory settings were just written to disk (Save, the theme
    /// editor, trust approval): re-baseline so nothing shows as unsaved.
    pub(in crate::app) fn note_settings_persisted(&mut self) {
        if self.settings_page.snapshot.is_some() {
            self.begin_settings_session();
        }
    }

    /// Called from the filesystem-change path instead of a reload while editing.
    pub(in crate::app) fn note_settings_disk_change(&mut self) {
        let Some(snapshot) = &self.settings_page.snapshot else {
            return;
        };
        if settings::settings_file_fingerprint(&self.project_root) != snapshot.disk_fingerprint {
            self.settings_page.disk_changed = true;
        }
    }

    /// Forget the baseline and any transient page state. Dropping the
    /// connection test cancels its CLI process.
    pub(in crate::app) fn end_settings_session(&mut self) {
        let page = &mut self.settings_page;
        page.snapshot = None;
        page.filter.clear();
        page.filter_prev.clear();
        page.disk_changed = false;
        page.prompt = None;
        page.confirm = None;
        page.connection_test = None;
        page.ssh_test = None;
        page.trust = None;
    }

    /// Cleanup for `close_dialog(DialogId::Settings)`. A clean session ends;
    /// a dirty one survives invisibly (its edits are live anyway), so a later
    /// reopen shows the dirty dot instead of a disk reload silently losing the
    /// edits. Explicit exits (✕, Esc) ask first, see
    /// [`Self::request_close_settings`].
    pub(in crate::app) fn on_settings_closed(&mut self) {
        if self.settings_dirty() {
            self.settings_page.prompt = None;
            self.settings_page.confirm = None;
        } else {
            self.end_settings_session();
        }
    }

    /// The in-memory settings are the stripped ones of an untrusted
    /// repository (the user kept it restricted, or has not answered yet).
    fn repo_untrusted(&self) -> bool {
        !self.settings.hooks_trusted
    }

    fn request_close_settings(&mut self) {
        if self.settings_dirty() {
            self.settings_page.prompt = Some(SettingsPrompt::UnsavedChanges);
        } else {
            self.close_dialog(DialogId::Settings);
        }
    }

    fn request_save_settings(&mut self, close_after: bool) {
        if self.repo_untrusted() {
            self.settings_page.prompt = Some(SettingsPrompt::SaveUntrusted { close_after });
            return;
        }
        self.save_settings_from_page();
        if close_after {
            self.close_dialog(DialogId::Settings);
        }
    }

    /// Write the settings and apply what only takes effect on Save: the
    /// Fast-LLM key→origin approval, the home-guard hook, the dock icon, the
    /// VCS caches and (for jj) the colocated repository.
    fn save_settings_from_page(&mut self) {
        let mut errors = Vec::new();
        if let Err(e) = settings::save_settings(&self.project_root, &self.settings) {
            errors.push(format!("save settings: {e:#}"));
        }
        // Saving the page is the user's explicit approval of the Fast LLM
        // API-key → endpoint pairing; a repository-shipped settings file
        // never gets this, so a pulled base_url change cannot capture the key.
        crate::fast_llm::approve_configured_key_host(&self.settings);
        if let Err(e) = settings::sync_home_guard_hook(
            &self.project_root,
            self.settings.allow_home_folder_access,
        ) {
            errors.push(format!(
                "sync guard hook (home_access={}): {e:#}",
                self.settings.allow_home_folder_access
            ));
        }
        let backend_changed = self
            .settings_page
            .snapshot
            .as_ref()
            .is_some_and(|s| s.settings.vcs_backend != self.settings.vcs_backend);
        if backend_changed {
            self.git.history_cache_key = (String::new(), 0);
            self.reload_git_info();
            self.reload_commit_history();
            self.reload_worktrees();
        }
        // No-op unless the backend is jj and the repository is not colocated yet.
        self.ensure_jj_colocated();
        if errors.is_empty() {
            self.set_status_message("Settings saved".to_string());
        } else {
            self.set_status_message(format!(
                "Settings errors for {}: {}",
                self.project_root.display(),
                errors.join("; ")
            ));
        }
        self.needs_theme_apply = true;
        self.logo_texture = None;
        #[cfg(target_os = "macos")]
        crate::app::update_macos_dock_icon(
            &self.settings.custom_dock_icon_path,
            &self.project_root,
        );
        self.note_settings_persisted();
    }

    /// A confirmed Save in an untrusted repository: the user replaced the
    /// repository's withheld values with the ones on screen and approved
    /// them, so the configuration is trusted by construction from here on.
    fn save_settings_over_untrusted(&mut self, close_after: bool) {
        self.settings.hooks_trusted = true;
        self.pending_trust = None;
        self.declined_trust_hash = None;
        self.save_settings_from_page();
        if close_after {
            self.close_dialog(DialogId::Settings);
        }
    }

    /// Restore the baseline. Edits were live, so undo their side effects too.
    fn discard_settings_edits(&mut self) {
        let Some(snapshot) = &self.settings_page.snapshot else {
            return;
        };
        let recent_repos = std::mem::take(&mut self.settings.recent_repos);
        let old_backend = self.settings.vcs_backend.clone();
        let old_lsp_enabled = self.settings.lsp_enabled;
        self.settings = snapshot.settings.clone();
        self.settings.recent_repos = recent_repos;
        self.settings_page.claude_custom_models_text =
            self.settings.claude_custom_models.join("\n");
        self.settings_page.confirm = None;
        self.needs_theme_apply = true;
        if self.settings.vcs_backend != old_backend {
            self.git.history_cache_key = (String::new(), 0);
            self.reload_git_info();
            self.reload_commit_history();
            self.reload_worktrees();
        }
        if self.settings.lsp_enabled != old_lsp_enabled {
            if self.settings.lsp_enabled {
                let result = self.lsp.start_servers(&self.settings.lsp_servers);
                self.log_lsp_error(result);
            } else {
                self.lsp.stop_all();
            }
        }
    }

    /// Replace the page's values with the file's (the "changed on disk" bar,
    /// the Advanced page) and take a fresh baseline.
    fn reload_settings_page_from_disk(&mut self) {
        self.reload_settings_from_disk();
        self.begin_settings_session();
    }

    /// Dismiss the "changed on disk" bar: keep editing these values; Save
    /// overwrites the file.
    fn keep_settings_over_disk(&mut self) {
        let fingerprint = settings::settings_file_fingerprint(&self.project_root);
        if let Some(snapshot) = &mut self.settings_page.snapshot {
            snapshot.disk_fingerprint = fingerprint;
        }
        self.settings_page.disk_changed = false;
    }

    /// Re-raise the trust prompt for a repository the user kept restricted.
    fn review_repository_trust(&mut self) {
        let load = settings::load_settings(&self.project_root);
        match load.pending_trust {
            Some(pending) => {
                self.declined_trust_hash = None;
                self.pending_trust = Some(pending);
            }
            None => {
                self.set_status_message("This repository is already trusted".to_string());
                self.settings_page.trust = Some(settings::evaluate_repo_trust(&self.project_root));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

impl DirigentApp {
    pub(in crate::app) fn render_settings_panel(&mut self, ui: &mut egui::Ui) {
        let mut actions = SettingsActions::default();
        let fs = self.settings.font_size;

        self.poll_settings_page_async();
        self.handle_settings_shortcuts(ui.ctx(), &mut actions);
        let dirty = self.settings_dirty();

        egui::CentralPanel::default().show_inside(ui, |ui| {
            self.render_settings_header(ui, fs, dirty, &mut actions);
            if self.settings_page.disk_changed {
                self.render_disk_changed_bar(ui, &mut actions);
            }
            ui.add_space(SPACE_XS);
            ui.separator();

            if ui.available_width() < fs * NARROW_LAYOUT_EM {
                self.render_settings_nav_combo(ui);
            } else {
                egui::Panel::left("settings_nav")
                    .resizable(false)
                    .exact_size(fs * NAV_WIDTH_EM)
                    .show_inside(ui, |ui| self.render_settings_nav(ui));
            }

            egui::CentralPanel::default().show_inside(ui, |ui| {
                let cat = self.settings_page.category;
                self.render_settings_page_header(ui, fs, cat, &mut actions);
                egui::ScrollArea::vertical()
                    .id_salt(("settings_body", cat))
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        ui.add_space(SPACE_SM);
                        self.render_settings_category(ui, fs, cat, &mut actions);
                        ui.add_space(SPACE_MD);
                    });
            });
        });

        self.handle_settings_actions(actions);
    }

    fn poll_settings_page_async(&mut self) {
        self.settings_page.opencode_models.poll();
        self.settings_page.gemini_models.poll();
        self.poll_connection_test();
        let provider = self.settings.cli_provider.clone();
        let first_visit = match provider {
            CliProvider::OpenCode => self.settings_page.opencode_models.needs_fetch(),
            CliProvider::Gemini => self.settings_page.gemini_models.needs_fetch(),
            _ => false,
        };
        if first_visit {
            self.start_provider_model_fetch(&provider);
        }
    }

    /// ⌘S saves, Esc asks to close, ⌘⇧[ / ⌘⇧] step through the categories.
    /// Suppressed while a modal (including the page's own prompts) is open;
    /// Esc is left to a focused text field, which uses it to drop focus.
    fn handle_settings_shortcuts(&mut self, ctx: &egui::Context, actions: &mut SettingsActions) {
        if self.has_modal_open() {
            return;
        }
        let typing = ctx.text_edit_focused();
        let cmd_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        let (save, prev, next, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                i.consume_key(cmd_shift, egui::Key::OpenBracket)
                    || i.consume_key(cmd_shift, egui::Key::OpenCurlyBracket),
                i.consume_key(cmd_shift, egui::Key::CloseBracket)
                    || i.consume_key(cmd_shift, egui::Key::CloseCurlyBracket),
                !typing && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        });
        if save {
            actions.save = true;
        }
        if prev {
            self.settings_page.category = self.settings_page.category.neighbour(-1);
        }
        if next {
            self.settings_page.category = self.settings_page.category.neighbour(1);
        }
        if esc {
            actions.close = true;
        }
    }

    fn render_settings_header(
        &mut self,
        ui: &mut egui::Ui,
        fs: f32,
        dirty: bool,
        actions: &mut SettingsActions,
    ) {
        ui.horizontal(|ui| {
            ui.strong("Settings");
            let project = self
                .project_root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.project_root.display().to_string());
            ui.label(
                egui::RichText::new(format!("{project}  \u{00B7}  .Dirigent/settings.json"))
                    .small()
                    .color(self.semantic.secondary_text),
            )
            .on_hover_text(self.project_root.display().to_string());
            if dirty {
                ui.label(egui::RichText::new("\u{25CF}").color(self.semantic.accent))
                    .on_hover_text("Unsaved changes");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(icon("\u{2715}", fs))
                    .on_hover_text("Close settings (Esc)")
                    .clicked()
                {
                    actions.close = true;
                }
                if ui
                    .button("Save")
                    .on_hover_text("Write these settings to .Dirigent/settings.json (\u{2318}S)")
                    .clicked()
                {
                    actions.save = true;
                }
                if ui
                    .add_enabled(dirty, egui::Button::new("Discard"))
                    .on_hover_text("Revert to the settings as they were when the page opened")
                    .clicked()
                {
                    actions.discard = true;
                }
            });
        });
        ui.label(
            egui::RichText::new(
                "Changes apply to this session immediately; Save writes them to the project.",
            )
            .small()
            .color(self.semantic.tertiary_text),
        );
    }

    fn render_disk_changed_bar(&mut self, ui: &mut egui::Ui, actions: &mut SettingsActions) {
        ui.add_space(SPACE_XS);
        self.semantic.card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(
                        "\u{26A0} settings.json changed on disk while this page was open.",
                    )
                    .color(self.semantic.warning),
                );
                if ui
                    .small_button("Reload")
                    .on_hover_text(
                        "Replace the page's values with the file; unsaved edits are lost",
                    )
                    .clicked()
                {
                    actions.reload_from_disk = true;
                }
                if ui
                    .small_button("Keep mine")
                    .on_hover_text("Keep editing these values; Save overwrites the file")
                    .clicked()
                {
                    actions.keep_mine = true;
                }
            });
        });
    }

    fn render_settings_nav(&mut self, ui: &mut egui::Ui) {
        ui.add_space(SPACE_SM);
        ui.add(
            egui::TextEdit::singleline(&mut self.settings_page.filter)
                .hint_text("Filter")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(SPACE_SM);

        let needle = self.settings_page.filter.trim().to_lowercase();
        // A new filter jumps to its first match, so typing "lsp" lands on
        // Language Servers without a click.
        if self.settings_page.filter != self.settings_page.filter_prev {
            self.settings_page.filter_prev = self.settings_page.filter.clone();
            if !needle.is_empty()
                && !self.settings_page.category.matches(&needle)
                && let Some(first) = SettingsCategory::ALL.iter().find(|c| c.matches(&needle))
            {
                self.settings_page.category = *first;
            }
        }

        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            let mut last_group = None;
            for cat in SettingsCategory::ALL {
                if last_group.is_some_and(|g| g != cat.group()) {
                    ui.separator();
                }
                last_group = Some(cat.group());
                let hit = needle.is_empty() || cat.matches(&needle);
                let summary = self.category_summary(cat);
                let label = if summary.is_empty() {
                    cat.label().to_string()
                } else {
                    format!("{}  {}", cat.label(), summary)
                };
                let mut text = egui::RichText::new(label);
                if !hit {
                    text = text.weak();
                }
                let selected = self.settings_page.category == cat;
                if ui
                    .add(
                        egui::Button::selectable(selected, text)
                            .wrap_mode(egui::TextWrapMode::Truncate),
                    )
                    .clicked()
                {
                    self.settings_page.category = cat;
                }
            }
        });
    }

    /// Narrow layout: the category list as a combo box above the page.
    fn render_settings_nav_combo(&mut self, ui: &mut egui::Ui) {
        ui.add_space(SPACE_XS);
        egui::ComboBox::from_id_salt("settings_nav_combo")
            .selected_text(self.settings_page.category.label())
            .width(ui.available_width() - SPACE_SM)
            .show_ui(ui, |ui| {
                for cat in SettingsCategory::ALL {
                    ui.selectable_value(&mut self.settings_page.category, cat, cat.label());
                }
            });
        ui.add_space(SPACE_XS);
        ui.separator();
    }

    /// "enabled/total" for the lists with an enabled flag, "total" for the
    /// others, nothing for the plain pages.
    fn category_summary(&self, cat: SettingsCategory) -> String {
        fn enabled_total(enabled: usize, total: usize) -> String {
            format!("{enabled}/{total}")
        }
        match cat {
            SettingsCategory::Sources => enabled_total(
                self.settings.sources.iter().filter(|s| s.enabled).count(),
                self.settings.sources.len(),
            ),
            SettingsCategory::Agents => enabled_total(
                self.settings.agents.iter().filter(|a| a.enabled).count(),
                self.settings.agents.len(),
            ),
            SettingsCategory::LanguageServers => enabled_total(
                self.settings
                    .lsp_servers
                    .iter()
                    .filter(|s| s.enabled)
                    .count(),
                self.settings.lsp_servers.len(),
            ),
            SettingsCategory::Commands => self.settings.commands.len().to_string(),
            SettingsCategory::Playbook => self.settings.playbook.len().to_string(),
            SettingsCategory::Ssh => self.settings.ssh_servers.len().to_string(),
            _ => String::new(),
        }
    }

    /// Title, description, trust badge / banner and the page's toolbar. Fixed
    /// above the scrolling body so "Add" is always reachable.
    fn render_settings_page_header(
        &mut self,
        ui: &mut egui::Ui,
        fs: f32,
        cat: SettingsCategory,
        actions: &mut SettingsActions,
    ) {
        ui.add_space(SPACE_SM);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(cat.label()).strong().size(fs + 3.0));
            if cat.fully_gated() {
                row::lock_glyph(ui, &self.semantic, fs);
            }
        });
        ui.label(
            egui::RichText::new(cat.description())
                .small()
                .color(self.semantic.secondary_text),
        );
        if cat.has_gated_fields() && self.repo_untrusted() {
            self.render_untrusted_banner(ui, actions);
        }
        self.render_settings_page_toolbar(ui, cat);
        ui.add_space(SPACE_XS);
        ui.separator();
    }

    fn render_untrusted_banner(&mut self, ui: &mut egui::Ui, actions: &mut SettingsActions) {
        let withheld = self.settings_page.withheld_field_count();
        ui.add_space(SPACE_XS);
        self.semantic.card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let text = if withheld == 0 {
                    "This repository is not trusted: agents run restricted and pre/post-run \
                     scripts are skipped."
                        .to_string()
                } else {
                    format!(
                        "This repository is not trusted. The values below are defaults; its \
                         settings file sets {withheld} execution-capable field(s) that stay \
                         disabled."
                    )
                };
                ui.label(egui::RichText::new(text).color(self.semantic.warning));
                if ui
                    .small_button("Review\u{2026}")
                    .on_hover_text("Show the withheld fields and decide whether to trust them")
                    .clicked()
                {
                    actions.review_trust = true;
                }
            });
        });
    }

    fn render_settings_page_toolbar(&mut self, ui: &mut egui::Ui, cat: SettingsCategory) {
        match cat {
            SettingsCategory::Sources => self.render_sources_toolbar(ui),
            SettingsCategory::Commands => self.render_commands_toolbar(ui),
            SettingsCategory::Playbook => self.render_playbook_toolbar(ui),
            SettingsCategory::Agents => self.render_agents_toolbar(ui),
            SettingsCategory::LanguageServers => self.render_lsp_toolbar(ui),
            SettingsCategory::Ssh => self.render_ssh_toolbar(ui),
            SettingsCategory::Provider
            | SettingsCategory::Runs
            | SettingsCategory::FastLlm
            | SettingsCategory::VersionControl
            | SettingsCategory::Appearance
            | SettingsCategory::Security
            | SettingsCategory::Advanced => {}
        }
    }

    fn render_settings_category(
        &mut self,
        ui: &mut egui::Ui,
        fs: f32,
        cat: SettingsCategory,
        actions: &mut SettingsActions,
    ) {
        match cat {
            SettingsCategory::Provider => self.render_settings_provider(ui, fs, actions),
            SettingsCategory::Runs => self.render_settings_runs(ui, fs),
            SettingsCategory::FastLlm => self.render_settings_fast_llm(ui, fs),
            SettingsCategory::Sources => self.render_settings_sources(ui, fs, actions),
            SettingsCategory::Commands => self.render_settings_commands(ui, fs),
            SettingsCategory::Playbook => self.render_settings_playbook(ui, fs),
            SettingsCategory::Agents => self.render_settings_agents(ui, actions),
            SettingsCategory::LanguageServers => self.render_settings_lsp(ui),
            SettingsCategory::VersionControl => self.render_settings_vcs(ui, fs, actions),
            SettingsCategory::Ssh => self.render_settings_ssh(ui, fs),
            SettingsCategory::Appearance => self.render_settings_appearance(ui, fs),
            SettingsCategory::Security => self.render_settings_security(ui, fs, actions),
            SettingsCategory::Advanced => self.render_settings_advanced(ui, fs, actions),
        }
    }

    fn handle_settings_actions(&mut self, actions: SettingsActions) {
        if let Some(provider) = actions.refresh_models {
            self.refresh_provider_models(&provider);
        }
        if let Some(idx) = actions.fetch_source {
            self.trigger_source_fetch(idx);
        }
        if let Some(kind) = actions.view_agent_log {
            // Hide the page without ending the session; the log's close
            // button brings it back on the Agents category, edits intact.
            self.agent_state.show_output = Some(kind);
            self.agent_state.return_to_settings = true;
            self.dialogs.close(DialogId::Settings);
        }
        if actions.reload_from_disk {
            self.reload_settings_page_from_disk();
        }
        if actions.keep_mine {
            self.keep_settings_over_disk();
        }
        if actions.review_trust {
            self.review_repository_trust();
        }
        if actions.init_jj {
            self.ensure_jj_colocated();
        }
        if actions.discard {
            self.discard_settings_edits();
        }
        if actions.save {
            self.request_save_settings(false);
        }
        if actions.close {
            self.request_close_settings();
        }
    }

    /// The page's modal questions (unsaved changes, Save while untrusted).
    /// Enumerated as a `PendingConfirmation`, so Esc and backdrop clicks
    /// dismiss them like every other confirmation.
    pub(in crate::app) fn render_settings_prompt_dialog(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.settings_page.prompt else {
            return;
        };
        let mut choice: Option<PromptChoice> = None;
        let title = match prompt {
            SettingsPrompt::UnsavedChanges => "Unsaved Settings",
            SettingsPrompt::SaveUntrusted { .. } => "Overwrite Restricted Settings?",
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(self.semantic.dialog_frame())
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                match prompt {
                    SettingsPrompt::UnsavedChanges => {
                        ui.label(
                            "The settings have unsaved changes. They stay in effect for this \
                             session either way; Save also writes them to \
                             .Dirigent/settings.json.",
                        );
                        ui.add_space(SPACE_SM);
                        ui.horizontal(|ui| {
                            if ui.button("Save").clicked() {
                                choice = Some(PromptChoice::Save);
                            }
                            if ui.button("Discard").clicked() {
                                choice = Some(PromptChoice::Discard);
                            }
                            if ui.button("Keep editing").clicked() {
                                choice = Some(PromptChoice::Cancel);
                            }
                        });
                    }
                    SettingsPrompt::SaveUntrusted { .. } => {
                        ui.label(
                            "This repository is not trusted, so the page shows defaults for its \
                             execution-capable fields. Saving replaces the repository's withheld \
                             values in .Dirigent/settings.json with the values shown here and \
                             marks the result as trusted.",
                        );
                        ui.add_space(SPACE_SM);
                        ui.horizontal(|ui| {
                            if ui.button("Save anyway").clicked() {
                                choice = Some(PromptChoice::Save);
                            }
                            if ui.button("Cancel").clicked() {
                                choice = Some(PromptChoice::Cancel);
                            }
                        });
                    }
                }
            });

        let Some(choice) = choice else {
            return;
        };
        self.settings_page.prompt = None;
        match (prompt, choice) {
            (_, PromptChoice::Cancel) => {}
            (SettingsPrompt::UnsavedChanges, PromptChoice::Save) => {
                self.request_save_settings(true);
            }
            (SettingsPrompt::UnsavedChanges, PromptChoice::Discard) => {
                self.discard_settings_edits();
                self.close_dialog(DialogId::Settings);
            }
            (SettingsPrompt::SaveUntrusted { close_after }, PromptChoice::Save) => {
                self.save_settings_over_untrusted(close_after);
            }
            (SettingsPrompt::SaveUntrusted { .. }, PromptChoice::Discard) => {}
        }
    }
}

#[derive(Clone, Copy)]
enum PromptChoice {
    Save,
    Discard,
    Cancel,
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// Every persisted `Settings` field is on exactly one page. `recent_repos`
    /// is maintained by the repo picker; `hooks_trusted` is runtime-only and
    /// not serialized.
    #[test]
    fn category_fields_cover_every_setting_once() {
        let value = serde_json::to_value(Settings::default()).unwrap();
        let mut expected: BTreeSet<String> = value.as_object().unwrap().keys().cloned().collect();
        expected.remove("recent_repos");

        let mut placed = BTreeSet::new();
        for cat in SettingsCategory::ALL {
            for field in cat.fields() {
                assert!(
                    placed.insert(field.to_string()),
                    "{field} is on two pages ({})",
                    cat.label()
                );
                assert!(
                    expected.contains(*field),
                    "{field} ({}) is not a Settings field",
                    cat.label()
                );
            }
        }
        let missing: Vec<_> = expected.difference(&placed).collect();
        assert!(missing.is_empty(), "settings without a page: {missing:?}");
    }

    #[test]
    fn page_gating_matches_the_trust_safe_list() {
        use SettingsCategory as C;
        let fully: Vec<_> = C::ALL.into_iter().filter(|c| c.fully_gated()).collect();
        assert_eq!(
            fully,
            [
                C::Provider,
                C::FastLlm,
                C::Sources,
                C::Commands,
                C::Playbook,
                C::Agents,
                C::LanguageServers,
                C::Ssh,
                C::Security,
            ]
        );
        for mixed in [C::Runs, C::VersionControl, C::Appearance] {
            let safe = mixed
                .fields()
                .iter()
                .filter(|f| settings::is_repo_safe_field(f))
                .count();
            assert!(
                safe > 0 && safe < mixed.fields().len(),
                "{} is not mixed",
                mixed.label()
            );
            assert!(mixed.has_gated_fields());
        }
        assert!(!C::Advanced.has_gated_fields());
    }

    #[test]
    fn filter_matches_labels_fields_and_synonyms() {
        assert!(SettingsCategory::LanguageServers.matches("lsp"));
        assert!(
            SettingsCategory::Security.matches("yolo")
                || SettingsCategory::Provider.matches("yolo")
        );
        assert!(SettingsCategory::Appearance.matches("font_size"));
        assert!(!SettingsCategory::Playbook.matches("sftp"));
    }

    #[test]
    fn neighbour_wraps_around() {
        assert_eq!(
            SettingsCategory::Provider.neighbour(-1),
            SettingsCategory::Advanced
        );
        assert_eq!(
            SettingsCategory::Advanced.neighbour(1),
            SettingsCategory::Provider
        );
        assert_eq!(
            SettingsCategory::Runs.neighbour(1),
            SettingsCategory::FastLlm
        );
    }

    /// Renders every category twice in a headless egui context on a fresh
    /// (untrusted) repository: catches panics such as unbound fonts or egui
    /// assertions, and borrow slips that only show at run time.
    #[test]
    fn every_category_renders_headless() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let mut app = DirigentApp::new(root, true);
        let ctx = egui::Context::default();
        app.apply_theme(&ctx);
        app.open_settings(SettingsCategory::Provider);
        assert!(app.dialogs.is_open(DialogId::Settings));
        assert!(!app.settings_dirty());

        for cat in SettingsCategory::ALL {
            app.settings_page.category = cat;
            for _ in 0..2 {
                let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                    app.render_settings_panel(ui)
                });
            }
        }
        // Rendering alone changes nothing.
        assert!(!app.settings_dirty());

        // An edit shows up as dirty; Discard restores the baseline.
        app.settings.font_size += 1.0;
        assert!(app.settings_dirty());
        app.discard_settings_edits();
        assert!(!app.settings_dirty());

        // Closing a clean page ends the session; a dirty one keeps it.
        app.close_dialog(DialogId::Settings);
        assert!(!app.settings_editing());
        app.open_settings(SettingsCategory::Appearance);
        app.settings.font_size += 1.0;
        app.close_dialog(DialogId::Settings);
        assert!(
            app.settings_editing(),
            "dirty session survives an implicit close"
        );
        app.open_settings(SettingsCategory::Runs);
        assert!(app.settings_dirty(), "edits are intact after reopening");
    }
}
