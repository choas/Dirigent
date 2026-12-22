mod app_settings;
mod commands;
mod home_guard;
mod io;
mod playbook;
mod providers;
mod recent;
mod semantic_colors;
mod theme;
mod trust;

pub(crate) use app_settings::{
    DiffColorScheme, FontWeight, HeartbeatStyle, RunningAnimation, Settings,
};
pub(crate) use commands::{CueCommand, default_commands};
pub(crate) use home_guard::sync_home_guard_hook;
#[cfg(test)]
pub(crate) use io::clear_resolve_cache;
pub(crate) use io::{
    PendingTrust, load_settings, resolve_in_path, save_settings, settings_file_fingerprint,
};
pub(crate) use playbook::{
    Play, PlayVariable, default_playbook, parse_play_variables, substitute_play_variables,
};
pub(crate) use providers::{
    CliProvider, NotionPageType, SourceConfig, SourceKind, SshAuthKind, SshServer, VcsBackend,
};
pub(crate) use recent::{add_global_recent_project, add_recent_repo, load_global_recent_projects};
pub(crate) use semantic_colors::SemanticColors;
pub(crate) use theme::{CustomTheme, ThemeChoice};
pub(crate) use trust::{
    TrustCheck, approve_fast_llm_key_host, evaluate_repo_trust, fast_llm_key_host_approved,
    is_repo_safe_field, record_approval as record_trust_approval, repo_settings_trusted,
};
