use serde::{Deserialize, Serialize};

use crate::agents::{AgentConfig, default_agents};
use crate::lsp::{LspServerConfig, default_lsp_servers};

use super::commands::{CueCommand, default_commands};
use super::playbook::{Play, default_playbook};
use super::providers::{CliProvider, SourceConfig, SshServer, VcsBackend};
use super::theme::{CustomTheme, ThemeChoice};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum DiffColorScheme {
    #[default]
    RedGreen,
    RedBlue,
    YellowBlue,
}

impl DiffColorScheme {
    pub(crate) fn display_name(&self) -> &str {
        match self {
            DiffColorScheme::RedGreen => "Red \u{2013} Green",
            DiffColorScheme::RedBlue => "Red \u{2013} Blue",
            DiffColorScheme::YellowBlue => "Yellow \u{2013} Blue",
        }
    }

    pub(crate) fn all() -> &'static [DiffColorScheme] {
        &[
            DiffColorScheme::RedGreen,
            DiffColorScheme::RedBlue,
            DiffColorScheme::YellowBlue,
        ]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum HeartbeatStyle {
    #[default]
    Heartbeat,
    #[serde(alias = "Curve")]
    Wave,
    GabbaPeak,
    MorseCode,
    Off,
}

impl HeartbeatStyle {
    pub(crate) fn display_name(&self) -> &str {
        match self {
            HeartbeatStyle::Heartbeat => "Heartbeat",
            HeartbeatStyle::Wave => "Wave",
            HeartbeatStyle::GabbaPeak => "Gabba Peak",
            HeartbeatStyle::MorseCode => "Morse Code",
            HeartbeatStyle::Off => "Off",
        }
    }

    pub(crate) fn all() -> &'static [HeartbeatStyle] {
        &[
            HeartbeatStyle::Heartbeat,
            HeartbeatStyle::Wave,
            HeartbeatStyle::GabbaPeak,
            HeartbeatStyle::MorseCode,
            HeartbeatStyle::Off,
        ]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum RunningAnimation {
    Off,
    #[default]
    LavaLamp,
    ClaudeCodeName,
    Dino,
    Jujutsu,
    Thunderdome,
}

impl RunningAnimation {
    pub(crate) fn display_name(&self) -> &str {
        match self {
            RunningAnimation::Off => "Off",
            RunningAnimation::LavaLamp => "Lava Lamp",
            RunningAnimation::ClaudeCodeName => "Claude Code",
            RunningAnimation::Dino => "Desert Dino",
            RunningAnimation::Jujutsu => "Jujutsu",
            RunningAnimation::Thunderdome => "Thunderdome",
        }
    }

    pub(crate) fn all() -> &'static [RunningAnimation] {
        &[
            RunningAnimation::Off,
            RunningAnimation::LavaLamp,
            RunningAnimation::ClaudeCodeName,
            RunningAnimation::Dino,
            RunningAnimation::Jujutsu,
            RunningAnimation::Thunderdome,
        ]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) enum FontWeight {
    Light,
    #[default]
    Regular,
    Medium,
    SemiBold,
    Bold,
}

impl FontWeight {
    pub(crate) fn display_name(&self) -> &str {
        match self {
            FontWeight::Light => "Light",
            FontWeight::Regular => "Regular",
            FontWeight::Medium => "Medium",
            FontWeight::SemiBold => "SemiBold",
            FontWeight::Bold => "Bold",
        }
    }

    pub(crate) fn all() -> &'static [FontWeight] {
        &[
            FontWeight::Light,
            FontWeight::Regular,
            FontWeight::Medium,
            FontWeight::SemiBold,
            FontWeight::Bold,
        ]
    }

    /// File-name suffix used when searching for weight-specific font files
    /// (e.g. "JetBrains Mono-Bold.ttf").
    pub(crate) fn file_suffix(&self) -> &str {
        match self {
            FontWeight::Light => "Light",
            FontWeight::Regular => "Regular",
            FontWeight::Medium => "Medium",
            FontWeight::SemiBold => "SemiBold",
            FontWeight::Bold => "Bold",
        }
    }

    /// Whether this weight maps to a bold face in .ttc collections.
    pub(crate) fn is_bold(&self) -> bool {
        matches!(self, FontWeight::SemiBold | FontWeight::Bold)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    /// Runtime-only: whether this repository's execution-capable settings were
    /// approved by the user (see `settings::trust`).
    ///
    /// Never serialized — a repository could otherwise declare itself trusted.
    /// Set by `settings::load_settings`; consumed as
    /// [`crate::ai_backend::HookScriptTrust`] when running pre/post-run hooks.
    /// Defaults to trusted so settings built in code (tests, defaults) behave
    /// as before; only the untrusted-repository load path clears it.
    #[serde(skip, default = "default_true")]
    pub hooks_trusted: bool,
    pub theme: ThemeChoice,
    /// User-defined custom themes.
    #[serde(default)]
    pub custom_themes: Vec<CustomTheme>,
    pub cli_provider: CliProvider,
    pub claude_model: String,
    /// Extra model identifiers to show in the Claude model dropdown.
    /// Add new model IDs here (in settings JSON) so they appear without a code change.
    #[serde(default)]
    pub claude_custom_models: Vec<String>,
    #[serde(default)]
    pub claude_cli_path: String,
    #[serde(default)]
    pub claude_extra_args: String,
    /// Environment variable **names** to forward to the CLI process (one per line).
    /// Values are resolved from the current environment at runtime — never stored.
    #[serde(default)]
    pub claude_env_vars: String,
    #[serde(default)]
    pub claude_pre_run_script: String,
    #[serde(default)]
    pub claude_post_run_script: String,
    pub opencode_model: String,
    #[serde(default)]
    pub opencode_cli_path: String,
    #[serde(default)]
    pub opencode_extra_args: String,
    /// Environment variable **names** to forward to the CLI process (one per line).
    /// Values are resolved from the current environment at runtime — never stored.
    #[serde(default)]
    pub opencode_env_vars: String,
    #[serde(default)]
    pub opencode_pre_run_script: String,
    #[serde(default)]
    pub opencode_post_run_script: String,
    pub gemini_model: String,
    #[serde(default)]
    pub gemini_cli_path: String,
    #[serde(default)]
    pub gemini_extra_args: String,
    /// Environment variable **names** to forward to the CLI process (one per line).
    /// Values are resolved from the current environment at runtime — never stored.
    #[serde(default)]
    pub gemini_env_vars: String,
    #[serde(default)]
    pub gemini_pre_run_script: String,
    #[serde(default)]
    pub gemini_post_run_script: String,
    pub codex_model: String,
    #[serde(default)]
    pub codex_cli_path: String,
    #[serde(default)]
    pub codex_extra_args: String,
    #[serde(default)]
    pub codex_env_vars: String,
    #[serde(default)]
    pub codex_pre_run_script: String,
    #[serde(default)]
    pub codex_post_run_script: String,
    /// ACP agent command, e.g. `claude-code-acp` or `gemini` (+ `--experimental-acp`).
    #[serde(default)]
    pub acp_cli_path: String,
    #[serde(default)]
    pub acp_extra_args: String,
    #[serde(default)]
    pub acp_env_vars: String,
    #[serde(default)]
    pub acp_pre_run_script: String,
    #[serde(default)]
    pub acp_post_run_script: String,
    /// Path to the `herdr` CLI (auto-detected on first launch). The Herdr
    /// provider runs Claude Code in a herdr pane and otherwise uses the
    /// Claude settings above (CLI path, model, args, env vars, scripts).
    #[serde(default)]
    pub herdr_cli_path: String,
    pub recent_repos: Vec<String>,
    #[serde(default = "default_true")]
    pub notify_sound: bool,
    #[serde(default = "default_true")]
    pub notify_popup: bool,
    #[serde(default)]
    pub running_animation: RunningAnimation,
    #[serde(default)]
    pub heartbeat_style: HeartbeatStyle,
    #[serde(default)]
    pub claude_code_display_name: String,
    #[serde(default)]
    pub diff_color_scheme: DiffColorScheme,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default)]
    pub font_weight: FontWeight,
    #[serde(default)]
    pub sources: Vec<SourceConfig>,
    #[serde(default = "default_playbook")]
    pub playbook: Vec<Play>,
    /// Allow running Claude/OpenCode when the project root is the user's home folder.
    /// Disabled by default to prevent the AI from reading personal folders like
    /// Documents, Desktop, Photos, etc.
    #[serde(default)]
    pub allow_home_folder_access: bool,
    /// Shell init snippet prepended to every agent command (e.g. `source ~/.zprofile`).
    /// Solves the macOS GUI-app problem where PATH / JAVA_HOME etc. are not set.
    #[serde(default)]
    pub agent_shell_init: String,
    #[serde(default = "default_agents")]
    pub agents: Vec<AgentConfig>,
    /// Command modes triggered by `[name]` prefix in cue text.
    #[serde(default = "default_commands")]
    pub commands: Vec<CueCommand>,
    /// Language server configurations for LSP integration.
    #[serde(default = "default_lsp_servers")]
    pub lsp_servers: Vec<LspServerConfig>,
    /// SSH remote server configurations.
    #[serde(default)]
    pub ssh_servers: Vec<SshServer>,
    /// Version control backend: Git (default) or jj (Jujutsu).
    #[serde(default)]
    pub vcs_backend: VcsBackend,
    /// Path to the `jj` CLI binary (auto-detected on first launch).
    #[serde(default)]
    pub jj_cli_path: String,
    /// Optional external diff tool for folder comparison. When set, "Compare to…"
    /// launches it with the two folder paths instead of the built-in view.
    #[serde(default)]
    pub external_diff_tool: String,
    /// Master toggle for LSP support.
    #[serde(default)]
    pub lsp_enabled: bool,
    /// Show heuristic prompt-refinement suggestions below the prompt field.
    #[serde(default)]
    pub prompt_suggestions_enabled: bool,
    /// Automatically include file content (±50 lines) around the cue location in the prompt.
    #[serde(default)]
    pub auto_context_file: bool,
    /// Automatically include the git diff in the prompt.
    #[serde(default)]
    pub auto_context_git_diff: bool,
    /// Automatically commit each cue when it moves to Review.
    #[serde(default)]
    pub auto_commit: bool,
    /// Append the `Dirigent: <url>` footer to each generated commit message.
    #[serde(default = "default_true")]
    pub commit_footer: bool,
    /// Automatically send "continue" when a run stops mid-task.
    #[serde(default)]
    pub auto_continue: bool,
    /// Maximum consecutive auto-continues per cue (prevents infinite loops).
    #[serde(default = "default_auto_continue_max")]
    pub auto_continue_max: u32,
    /// Append `--dangerously-skip-permissions` to the Claude CLI invocation.
    /// Enabled by default — without this flag, non-interactive `-p` mode
    /// cannot get tool permissions and Claude will only describe changes
    /// instead of actually editing files.
    #[serde(default = "default_true")]
    pub allow_dangerous_skip_permissions: bool,
    /// Run Claude Code under a PTY (default) so the interactive TUI is used.
    /// When disabled, Claude is invoked in headless `-p <prompt>` mode with
    /// stdout/stderr piped directly — no TUI, no auto-accepted dialogs.
    #[serde(default = "default_true")]
    pub claude_use_pty: bool,
    /// Show frame timing breakdown and memory usage in the status bar.
    #[serde(default)]
    pub show_frame_timing: bool,
    /// Path to a custom PNG icon used for the macOS Dock and in-app logo.
    /// When empty, the built-in logo.png is used.
    #[serde(default)]
    pub custom_dock_icon_path: String,
    /// Path to the Dirigent MCP server binary (e.g. `dirigent-mcp` or full path).
    /// When empty, defaults to `dirigent-mcp` on $PATH.
    #[serde(default)]
    pub dirigent_mcp_server_path: String,
    /// Fallback database path for cross-project MCP use.
    /// When a prompt mentions "Dirigent" but the current project has no
    /// `.Dirigent/Dirigent.db`, this path is used instead.
    #[serde(default)]
    pub dirigent_mcp_db_path: String,
    /// Enable the Fast LLM for lightweight, local helper calls (e.g. summarizing
    /// a commit message). Independent of the main coding-agent CLI provider.
    #[serde(default)]
    pub fast_llm_enabled: bool,
    /// Display name of the Fast LLM provider (e.g. "Ollama", "OpenAI").
    /// Purely cosmetic — the [`fast_llm_base_url`](Self::fast_llm_base_url)
    /// determines the actual endpoint.
    #[serde(default = "default_fast_llm_provider")]
    pub fast_llm_provider: String,
    /// OpenAI-compatible base URL for the Fast LLM. Defaults to the local
    /// Ollama endpoint. `/chat/completions` is appended at call time.
    /// Execution-capable (calls send working diffs): gated behind repository
    /// trust, and must be https unless the host is local/private-network.
    #[serde(default = "default_fast_llm_base_url")]
    pub fast_llm_base_url: String,
    /// API key sent as a Bearer token to the Fast LLM. Optional — local
    /// providers such as Ollama ignore it. Only ever sent to an origin the
    /// user approved for this key via the settings UI (see `settings::trust`).
    #[serde(default)]
    pub fast_llm_api_key: String,
    /// Model identifier passed to the Fast LLM (e.g. `gemma4:26b-mlx`).
    #[serde(default = "default_fast_llm_model")]
    pub fast_llm_model: String,
}

/// Common per-provider fields extracted from [`Settings`].
pub(crate) struct ProviderFields<'a> {
    pub model: &'a str,
    pub cli_path: &'a str,
    pub extra_args: &'a str,
    pub env_vars: &'a str,
    pub pre_run_script: &'a str,
    pub post_run_script: &'a str,
}

/// Mutable twin of [`ProviderFields`], so the settings page renders every
/// provider through one panel. `model` is `None` for ACP: the agent picks.
pub(crate) struct ProviderFieldsMut<'a> {
    pub model: Option<&'a mut String>,
    pub cli_path: &'a mut String,
    pub extra_args: &'a mut String,
    pub env_vars: &'a mut String,
    pub pre_run_script: &'a mut String,
    pub post_run_script: &'a mut String,
}

impl Settings {
    /// The settings as they are persisted, as canonical JSON, with the
    /// in-memory-only `recent_repos` blanked. Two configurations with equal
    /// `persisted_json` write the same file; the settings page derives its
    /// dirty state from it and `reload_settings_from_disk` skips no-op reloads.
    pub(crate) fn persisted_json(&self) -> String {
        let mut cmp = self.clone();
        cmp.recent_repos = Vec::new();
        serde_json::to_string(&cmp).unwrap_or_default()
    }

    /// Mutable access to the provider-specific fields, see [`Self::provider_fields`].
    pub(crate) fn provider_fields_mut(&mut self, provider: &CliProvider) -> ProviderFieldsMut<'_> {
        match provider {
            // Herdr runs Claude Code itself, so it edits Claude's fields.
            CliProvider::Claude | CliProvider::Herdr => ProviderFieldsMut {
                model: Some(&mut self.claude_model),
                cli_path: &mut self.claude_cli_path,
                extra_args: &mut self.claude_extra_args,
                env_vars: &mut self.claude_env_vars,
                pre_run_script: &mut self.claude_pre_run_script,
                post_run_script: &mut self.claude_post_run_script,
            },
            CliProvider::OpenCode => ProviderFieldsMut {
                model: Some(&mut self.opencode_model),
                cli_path: &mut self.opencode_cli_path,
                extra_args: &mut self.opencode_extra_args,
                env_vars: &mut self.opencode_env_vars,
                pre_run_script: &mut self.opencode_pre_run_script,
                post_run_script: &mut self.opencode_post_run_script,
            },
            CliProvider::Gemini => ProviderFieldsMut {
                model: Some(&mut self.gemini_model),
                cli_path: &mut self.gemini_cli_path,
                extra_args: &mut self.gemini_extra_args,
                env_vars: &mut self.gemini_env_vars,
                pre_run_script: &mut self.gemini_pre_run_script,
                post_run_script: &mut self.gemini_post_run_script,
            },
            CliProvider::Codex => ProviderFieldsMut {
                model: Some(&mut self.codex_model),
                cli_path: &mut self.codex_cli_path,
                extra_args: &mut self.codex_extra_args,
                env_vars: &mut self.codex_env_vars,
                pre_run_script: &mut self.codex_pre_run_script,
                post_run_script: &mut self.codex_post_run_script,
            },
            CliProvider::Acp => ProviderFieldsMut {
                model: None,
                cli_path: &mut self.acp_cli_path,
                extra_args: &mut self.acp_extra_args,
                env_vars: &mut self.acp_env_vars,
                pre_run_script: &mut self.acp_pre_run_script,
                post_run_script: &mut self.acp_post_run_script,
            },
        }
    }

    /// The trust level to apply to this configuration's pre/post-run hook
    /// scripts. Single source for all four backends.
    pub(crate) fn hook_trust(&self) -> crate::ai_backend::HookScriptTrust {
        if self.hooks_trusted {
            crate::ai_backend::HookScriptTrust::Trusted
        } else {
            crate::ai_backend::HookScriptTrust::ProjectLocal
        }
    }

    /// Return the provider-specific fields for the given CLI provider.
    pub(crate) fn provider_fields(&self, provider: &CliProvider) -> ProviderFields<'_> {
        match provider {
            CliProvider::Claude => ProviderFields {
                model: &self.claude_model,
                cli_path: &self.claude_cli_path,
                extra_args: &self.claude_extra_args,
                env_vars: &self.claude_env_vars,
                pre_run_script: &self.claude_pre_run_script,
                post_run_script: &self.claude_post_run_script,
            },
            CliProvider::OpenCode => ProviderFields {
                model: &self.opencode_model,
                cli_path: &self.opencode_cli_path,
                extra_args: &self.opencode_extra_args,
                env_vars: &self.opencode_env_vars,
                pre_run_script: &self.opencode_pre_run_script,
                post_run_script: &self.opencode_post_run_script,
            },
            CliProvider::Gemini => ProviderFields {
                model: &self.gemini_model,
                cli_path: &self.gemini_cli_path,
                extra_args: &self.gemini_extra_args,
                env_vars: &self.gemini_env_vars,
                pre_run_script: &self.gemini_pre_run_script,
                post_run_script: &self.gemini_post_run_script,
            },
            CliProvider::Codex => ProviderFields {
                model: &self.codex_model,
                cli_path: &self.codex_cli_path,
                extra_args: &self.codex_extra_args,
                env_vars: &self.codex_env_vars,
                pre_run_script: &self.codex_pre_run_script,
                post_run_script: &self.codex_post_run_script,
            },
            // The agent picks its own model; ACP v1 has no stable model selection.
            CliProvider::Acp => ProviderFields {
                model: "",
                cli_path: &self.acp_cli_path,
                extra_args: &self.acp_extra_args,
                env_vars: &self.acp_env_vars,
                pre_run_script: &self.acp_pre_run_script,
                post_run_script: &self.acp_post_run_script,
            },
            // Herdr runs Claude Code itself, in a herdr pane, so the agent
            // fields are Claude's; the herdr binary is `herdr_cli_path`.
            CliProvider::Herdr => ProviderFields {
                model: &self.claude_model,
                cli_path: &self.claude_cli_path,
                extra_args: &self.claude_extra_args,
                env_vars: &self.claude_env_vars,
                pre_run_script: &self.claude_pre_run_script,
                post_run_script: &self.claude_post_run_script,
            },
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_auto_continue_max() -> u32 {
    3
}

fn default_font_family() -> String {
    "Menlo".to_string()
}

fn default_font_size() -> f32 {
    13.0
}

fn default_fast_llm_provider() -> String {
    "Ollama".to_string()
}

fn default_fast_llm_base_url() -> String {
    "http://localhost:11434/v1".to_string()
}

fn default_fast_llm_model() -> String {
    "gemma4:26b-mlx".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hooks_trusted: true,
            theme: ThemeChoice::Dark,
            custom_themes: Vec::new(),
            cli_provider: CliProvider::default(),
            claude_model: "claude-opus-4-8".to_string(),
            claude_custom_models: Vec::new(),
            claude_cli_path: String::new(),
            claude_extra_args: String::new(),
            claude_env_vars: String::new(),
            claude_pre_run_script: String::new(),
            claude_post_run_script: String::new(),
            opencode_model: "openai/o1".to_string(),
            opencode_cli_path: String::new(),
            opencode_extra_args: String::new(),
            opencode_env_vars: String::new(),
            opencode_pre_run_script: String::new(),
            opencode_post_run_script: String::new(),
            gemini_model: "gemini-2.5-flash".to_string(),
            gemini_cli_path: String::new(),
            gemini_extra_args: String::new(),
            gemini_env_vars: String::new(),
            gemini_pre_run_script: String::new(),
            gemini_post_run_script: String::new(),
            codex_model: "gpt-5-codex".to_string(),
            codex_cli_path: String::new(),
            codex_extra_args: String::new(),
            codex_env_vars: String::new(),
            codex_pre_run_script: String::new(),
            codex_post_run_script: String::new(),
            acp_cli_path: String::new(),
            acp_extra_args: String::new(),
            acp_env_vars: String::new(),
            acp_pre_run_script: String::new(),
            acp_post_run_script: String::new(),
            herdr_cli_path: String::new(),
            recent_repos: Vec::new(),
            notify_sound: true,
            notify_popup: true,
            running_animation: RunningAnimation::LavaLamp,
            heartbeat_style: HeartbeatStyle::default(),
            claude_code_display_name: String::new(),
            diff_color_scheme: DiffColorScheme::default(),
            font_family: default_font_family(),
            font_size: default_font_size(),
            font_weight: FontWeight::default(),
            sources: Vec::new(),
            playbook: default_playbook(),
            allow_home_folder_access: false,
            agent_shell_init: String::new(),
            agents: default_agents(),
            commands: default_commands(),
            ssh_servers: Vec::new(),
            vcs_backend: VcsBackend::default(),
            jj_cli_path: String::new(),
            external_diff_tool: String::new(),
            lsp_servers: default_lsp_servers(),
            lsp_enabled: false,
            prompt_suggestions_enabled: false,
            auto_context_file: false,
            auto_context_git_diff: false,
            auto_commit: false,
            commit_footer: true,
            auto_continue: false,
            auto_continue_max: default_auto_continue_max(),
            allow_dangerous_skip_permissions: true,
            claude_use_pty: true,
            show_frame_timing: false,
            custom_dock_icon_path: String::new(),
            dirigent_mcp_server_path: String::new(),
            dirigent_mcp_db_path: String::new(),
            fast_llm_enabled: false,
            fast_llm_provider: default_fast_llm_provider(),
            fast_llm_base_url: default_fast_llm_base_url(),
            fast_llm_api_key: String::new(),
            fast_llm_model: default_fast_llm_model(),
        }
    }
}
