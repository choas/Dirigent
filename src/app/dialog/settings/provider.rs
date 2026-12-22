//! The Provider page: the CLI provider combo and one panel that renders any
//! provider's fields through [`Settings::provider_fields_mut`], so the six
//! providers can no longer drift apart (env vars only for two of them, a
//! model that cannot be typed for one, …). Herdr shows its own binary and
//! then the Claude panel it drives.

use eframe::egui;

use super::row::{FIELD_WIDTH, RowStyle, caption, mono_field, settings_grid, settings_row};
use super::{ModelList, SettingsActions};
use crate::app::{DirigentApp, SPACE_SM, SPACE_XS};
use crate::settings::CliProvider;

const DEFAULT_CLAUDE_MODELS: &[&str] = &[
    "claude-opus-4-8",
    "claude-opus-4-6",
    "claude-opus-4-5-20251101",
    "claude-sonnet-4-6",
    "claude-sonnet-4-5-20250929",
    "claude-haiku-4-5-20251001",
];
const DEFAULT_OPENCODE_MODELS: &[&str] = &[
    "openai/o1",
    "openai/o1-mini",
    "openai/o3",
    "openai/o3-mini",
    "openai/o4-mini",
    "openai/gpt-4.1",
    "anthropic/claude-sonnet-4-6",
    "anthropic/claude-opus-4-6",
];
const DEFAULT_GEMINI_MODELS: &[&str] = &[
    "gemini-3-pro-preview",
    "gemini-3-flash-preview",
    "gemini-2.5-pro",
    "gemini-2.5-flash",
    "gemini-2.5-flash-lite",
];
const DEFAULT_CODEX_MODELS: &[&str] = &["gpt-5-codex", "gpt-5.4", "gpt-5.4-mini"];

/// Per-provider texts and capabilities of the shared panel.
struct ProviderUiSpec {
    description: &'static str,
    cli_label: &'static str,
    cli_hint: &'static str,
    args_hint: &'static str,
    env_hint: &'static str,
    env_help: &'static str,
    known_models: &'static [&'static str],
}

const ENV_NAMES_HELP: &str = "Names of environment variables to forward to the CLI, one per \
     line. Values are read from Dirigent's environment at run time and never stored.";
const ENV_PAIRS_HELP: &str = "KEY=VALUE pairs set on the agent process, one per line.";

impl ProviderUiSpec {
    fn for_provider(p: &CliProvider) -> Self {
        match p {
            CliProvider::Claude | CliProvider::Herdr => Self {
                description: "Claude Code",
                cli_label: "CLI path:",
                cli_hint: "not found \u{2014} enter path to claude",
                args_hint: "e.g. --max-turns 10",
                env_hint: "ANTHROPIC_API_KEY",
                env_help: ENV_NAMES_HELP,
                known_models: DEFAULT_CLAUDE_MODELS,
            },
            CliProvider::OpenCode => Self {
                description: "OpenCode: models from OpenAI, Google and Anthropic",
                cli_label: "CLI path:",
                cli_hint: "not found \u{2014} enter path to opencode",
                args_hint: "e.g. --mcp-server ...",
                env_hint: "OPENAI_API_KEY",
                env_help: ENV_NAMES_HELP,
                known_models: DEFAULT_OPENCODE_MODELS,
            },
            CliProvider::Gemini => Self {
                description: "Gemini CLI",
                cli_label: "CLI path:",
                cli_hint: "not found \u{2014} enter path to gemini",
                args_hint: "e.g. --max-turns 10",
                env_hint: "GEMINI_API_KEY",
                env_help: ENV_NAMES_HELP,
                known_models: DEFAULT_GEMINI_MODELS,
            },
            CliProvider::Codex => Self {
                description: "OpenAI Codex CLI",
                cli_label: "CLI path:",
                cli_hint: "not found \u{2014} enter path to codex",
                args_hint: "e.g. --sandbox workspace-write",
                env_hint: "KEY=VALUE",
                env_help: ENV_PAIRS_HELP,
                known_models: DEFAULT_CODEX_MODELS,
            },
            CliProvider::Acp => Self {
                description: "Any Agent Client Protocol (v1) agent over stdio",
                cli_label: "Agent command:",
                cli_hint: "e.g. npx, opencode, gemini, goose",
                args_hint: "e.g. --experimental-acp (gemini), acp (goose)",
                env_hint: "KEY=VALUE",
                env_help: ENV_PAIRS_HELP,
                known_models: &[],
            },
        }
    }
}

impl DirigentApp {
    pub(super) fn render_settings_provider(
        &mut self,
        ui: &mut egui::Ui,
        fs: f32,
        actions: &mut SettingsActions,
    ) {
        let semantic = self.semantic.clone();
        let style = RowStyle {
            semantic: &semantic,
            fs,
            mark_gated: false,
        };
        settings_grid("provider_grid").show(ui, |ui| {
            settings_row(ui, &style, "Provider:", "cli_provider", |ui| {
                egui::ComboBox::from_id_salt("provider_combo")
                    .selected_text(self.settings.cli_provider.display_name())
                    .show_ui(ui, |ui| {
                        for provider in CliProvider::all() {
                            ui.selectable_value(
                                &mut self.settings.cli_provider,
                                provider.clone(),
                                provider.display_name(),
                            );
                        }
                    });
            });
        });
        ui.add_space(SPACE_SM);

        let provider = self.settings.cli_provider.clone();
        if provider == CliProvider::Herdr {
            self.render_herdr_head(ui, &style);
            ui.add_space(SPACE_SM);
            ui.label(
                egui::RichText::new("Runs Claude Code with these settings:")
                    .small()
                    .color(semantic.secondary_text),
            );
            ui.add_space(SPACE_XS);
        }
        self.render_provider_fields(ui, &style, &provider, actions);
    }

    fn render_herdr_head(&mut self, ui: &mut egui::Ui, style: &RowStyle<'_>) {
        self.semantic.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong("Herdr");
            ui.label(
                egui::RichText::new(
                    "experimental \u{2014} interactive Claude Code in a new herdr tab you can \
                     watch and type into; the cue moves to Review when Claude's turn ends",
                )
                .weak(),
            )
            .on_hover_text(
                "Needs a running herdr server. Settings env vars and .Dirigent/.env are \
                 passed to the tab's shell through the herdr socket, not on a command \
                 line; the shell's own startup files can still override them. Cancel \
                 interrupts Claude in the pane and closes the pane if it does not exit.",
            );
            ui.add_space(SPACE_XS);
            settings_grid("herdr_grid").show(ui, |ui| {
                settings_row(ui, style, "Herdr CLI path:", "herdr_cli_path", |ui| {
                    ui.add(mono_field(
                        &mut self.settings.herdr_cli_path,
                        "not found \u{2014} enter path to herdr",
                    ));
                });
            });
        });
    }

    /// The shared panel. `selected` is the configured provider; for Herdr the
    /// fields shown are Claude's (`fields_of`).
    fn render_provider_fields(
        &mut self,
        ui: &mut egui::Ui,
        style: &RowStyle<'_>,
        selected: &CliProvider,
        actions: &mut SettingsActions,
    ) {
        let fields_of = match selected {
            CliProvider::Herdr => CliProvider::Claude,
            other => other.clone(),
        };
        let spec = ProviderUiSpec::for_provider(&fields_of);
        let default_flags = self.provider_default_flags(selected);
        let custom_models = self.settings.claude_custom_models.clone();
        let mut custom_models_edit: Option<Vec<String>> = None;

        self.semantic.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.strong(fields_of.display_name());
                ui.label(egui::RichText::new(spec.description).weak());
            });
            if let Some(flags) = default_flags {
                ui.label(
                    egui::RichText::new(format!("Default flags: {flags}"))
                        .monospace()
                        .weak(),
                );
            }
            ui.add_space(SPACE_XS);

            {
                let page = &mut self.settings_page;
                let pf = self.settings.provider_fields_mut(&fields_of);
                let cache = match fields_of {
                    CliProvider::OpenCode => Some(&mut page.opencode_models),
                    CliProvider::Gemini => Some(&mut page.gemini_models),
                    _ => None,
                };
                settings_grid(("provider_fields", fields_of.display_name())).show(ui, |ui| {
                    if let Some(model) = pf.model {
                        settings_row(ui, style, "Model:", "claude_model", |ui| {
                            model_row(
                                ui,
                                &fields_of,
                                model,
                                &spec,
                                &custom_models,
                                cache,
                                &mut actions.refresh_models,
                            );
                        });
                        if fields_of == CliProvider::Claude {
                            settings_row(
                                ui,
                                style,
                                "Custom models:",
                                "claude_custom_models",
                                |ui| {
                                    ui.vertical(|ui| {
                                        if ui
                                            .add(
                                                egui::TextEdit::multiline(
                                                    &mut page.claude_custom_models_text,
                                                )
                                                .desired_width(FIELD_WIDTH)
                                                .desired_rows(2)
                                                .hint_text("one model id per line")
                                                .font(egui::TextStyle::Monospace),
                                            )
                                            .changed()
                                        {
                                            custom_models_edit =
                                                Some(parse_lines(&page.claude_custom_models_text));
                                        }
                                        caption(
                                            ui,
                                            style.semantic,
                                            "Added to the model list above.",
                                        );
                                    });
                                },
                            );
                        }
                    } else {
                        settings_row(ui, style, "Model:", "acp_cli_path", |ui| {
                            ui.label(egui::RichText::new("chosen by the agent").weak());
                        });
                    }
                    settings_row(ui, style, spec.cli_label, "claude_cli_path", |ui| {
                        ui.add(mono_field(pf.cli_path, spec.cli_hint));
                    });
                    settings_row(ui, style, "Extra arguments:", "claude_extra_args", |ui| {
                        ui.add(mono_field(pf.extra_args, spec.args_hint));
                    });
                    settings_row(
                        ui,
                        style,
                        "Environment variables:",
                        "claude_env_vars",
                        |ui| {
                            ui.add(
                                egui::TextEdit::multiline(pf.env_vars)
                                    .desired_width(FIELD_WIDTH)
                                    .desired_rows(2)
                                    .hint_text(spec.env_hint)
                                    .font(egui::TextStyle::Monospace),
                            )
                            .on_hover_text(spec.env_help);
                        },
                    );
                    settings_row(
                        ui,
                        style,
                        "Pre-run script:",
                        "claude_pre_run_script",
                        |ui| {
                            ui.add(mono_field(
                                pf.pre_run_script,
                                "shell command before the run",
                            ));
                        },
                    );
                    settings_row(
                        ui,
                        style,
                        "Post-run script:",
                        "claude_post_run_script",
                        |ui| {
                            ui.add(mono_field(
                                pf.post_run_script,
                                "shell command after the run",
                            ));
                        },
                    );
                });
            }
            if !self.settings.hooks_trusted {
                caption(
                    ui,
                    style.semantic,
                    "Pre/post-run scripts are skipped until the repository is trusted.",
                );
            }

            self.render_provider_specifics(ui, style, selected);

            ui.add_space(SPACE_SM);
            ui.separator();
            ui.add_space(SPACE_XS);
            self.render_connection_test_controls(ui);
        });

        if let Some(models) = custom_models_edit {
            self.settings.claude_custom_models = models;
        }
    }

    /// The informational "default flags" line; Claude's depends on two settings.
    fn provider_default_flags(&self, selected: &CliProvider) -> Option<&'static str> {
        match selected {
            CliProvider::Claude => Some(
                match (
                    self.settings.claude_use_pty,
                    self.settings.allow_dangerous_skip_permissions,
                ) {
                    (true, true) => "(interactive TUI under PTY) --dangerously-skip-permissions",
                    (true, false) => "(interactive TUI under PTY)",
                    (false, true) => "-p <prompt> --dangerously-skip-permissions",
                    (false, false) => "-p <prompt>",
                },
            ),
            CliProvider::OpenCode => Some("--provider <provider> --model <model>"),
            CliProvider::Gemini => Some("-y --output-format json --model <model>"),
            CliProvider::Codex => Some("--yolo --model <model> <prompt>"),
            CliProvider::Acp => Some("ACP v1 \u{2014} JSON-RPC over stdio, one session per run"),
            CliProvider::Herdr => None,
        }
    }

    /// Rows that exist for one provider only, plus the permissions mirror.
    /// The canonical permissions control lives on Security & Trust.
    fn render_provider_specifics(
        &mut self,
        ui: &mut egui::Ui,
        style: &RowStyle<'_>,
        selected: &CliProvider,
    ) {
        let permissions_label = match selected {
            CliProvider::Claude | CliProvider::Herdr => {
                Some("Append --dangerously-skip-permissions")
            }
            CliProvider::Acp => Some("Auto-approve the agent's permission requests"),
            CliProvider::OpenCode | CliProvider::Gemini | CliProvider::Codex => None,
        };
        if *selected != CliProvider::Claude && permissions_label.is_none() {
            return;
        }
        ui.add_space(SPACE_XS);
        settings_grid(("provider_specifics", selected.display_name())).show(ui, |ui| {
            if *selected == CliProvider::Claude {
                settings_row(ui, style, "PTY:", "claude_use_pty", |ui| {
                    ui.checkbox(
                        &mut self.settings.claude_use_pty,
                        "Run Claude Code under a PTY (default)",
                    )
                    .on_hover_text(
                        "When enabled, Claude's interactive TUI is launched under a \
                         pseudo-terminal, confirmation dialogs are auto-accepted, and a Stop \
                         hook is installed to detect run completion reliably. When disabled, \
                         Claude is invoked in headless `-p <prompt>` mode with stdout/stderr \
                         piped directly.",
                    );
                });
            }
            if let Some(label) = permissions_label {
                settings_row(
                    ui,
                    style,
                    "Permissions:",
                    "allow_dangerous_skip_permissions",
                    |ui| {
                        ui.vertical(|ui| {
                            ui.add_enabled(
                                self.settings.hooks_trusted,
                                egui::Checkbox::new(
                                    &mut self.settings.allow_dangerous_skip_permissions,
                                    label,
                                ),
                            )
                            .on_hover_text(
                                "One setting for all providers; also on Security & Trust. \
                                 Forced off while the repository is untrusted.",
                            );
                            if *selected == CliProvider::Acp {
                                caption(
                                    ui,
                                    style.semantic,
                                    "When off, every permission request (edits, commands) is \
                                     rejected, so the agent can only use tools it runs without \
                                     asking. File access is always confined to the project root.",
                                );
                            }
                        });
                    },
                );
            }
        });
    }

    /// First visit of a provider that can enumerate models: fetch its list.
    pub(super) fn start_provider_model_fetch(&mut self, provider: &CliProvider) {
        let ctx = self.egui_ctx.clone();
        match provider {
            CliProvider::OpenCode => {
                let cli_path = self.settings.opencode_cli_path.clone();
                self.settings_page.opencode_models.start(ctx, move || {
                    crate::opencode::get_available_models(&cli_path)
                });
            }
            CliProvider::Gemini => {
                let cli_path = self.settings.gemini_cli_path.clone();
                self.settings_page
                    .gemini_models
                    .start(ctx, move || crate::gemini::get_available_models(&cli_path));
            }
            CliProvider::Claude | CliProvider::Codex | CliProvider::Acp | CliProvider::Herdr => {}
        }
    }

    /// The ↻ button: drop the cached list and fetch again.
    pub(super) fn refresh_provider_models(&mut self, provider: &CliProvider) {
        match provider {
            CliProvider::OpenCode => self.settings_page.opencode_models.models.clear(),
            CliProvider::Gemini => self.settings_page.gemini_models.models.clear(),
            _ => return,
        }
        self.start_provider_model_fetch(provider);
    }
}

/// Combo of known (or fetched) models, free text for anything else, and ↻
/// when the CLI can list models. The same widget for every provider.
fn model_row(
    ui: &mut egui::Ui,
    provider: &CliProvider,
    model: &mut String,
    spec: &ProviderUiSpec,
    custom_models: &[String],
    cache: Option<&mut ModelList>,
    refresh: &mut Option<CliProvider>,
) {
    let fetched: Vec<String> = cache.as_ref().map(|c| c.models.clone()).unwrap_or_default();
    let listed: Vec<String> = if fetched.is_empty() {
        spec.known_models.iter().map(|m| m.to_string()).collect()
    } else {
        fetched
    };
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(("model_combo", provider.display_name()))
            .selected_text(model.as_str())
            .show_ui(ui, |ui| {
                for m in &listed {
                    ui.selectable_value(model, m.clone(), m.as_str());
                }
                if !custom_models.is_empty() {
                    ui.separator();
                    for m in custom_models {
                        ui.selectable_value(model, m.clone(), m.as_str());
                    }
                }
                let current = model.clone();
                if !current.is_empty()
                    && !listed.contains(&current)
                    && !custom_models.contains(&current)
                {
                    ui.separator();
                    ui.selectable_value(model, current.clone(), current.as_str());
                }
            });
        let reserve = if cache.is_some() { 40.0 } else { 0.0 };
        ui.add(
            egui::TextEdit::singleline(model)
                .desired_width((ui.available_width() - reserve).clamp(80.0, 200.0))
                .font(egui::TextStyle::Monospace),
        );
        if let Some(cache) = cache {
            if cache.loading {
                ui.spinner();
            } else if ui
                .small_button("\u{21BB}")
                .on_hover_text(format!(
                    "Refresh available models from {}",
                    provider.display_name()
                ))
                .clicked()
            {
                *refresh = Some(provider.clone());
            }
        }
    });
}

fn parse_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_has_a_spec() {
        for provider in CliProvider::all() {
            let spec = ProviderUiSpec::for_provider(provider);
            assert!(!spec.description.is_empty(), "{provider:?}");
            assert!(!spec.cli_hint.is_empty(), "{provider:?}");
        }
        // ACP agents pick their own model.
        assert!(
            ProviderUiSpec::for_provider(&CliProvider::Acp)
                .known_models
                .is_empty()
        );
    }

    #[test]
    fn custom_models_ignore_blank_lines() {
        assert_eq!(
            parse_lines(" a \n\n b\n"),
            vec!["a".to_string(), "b".to_string()]
        );
    }
}
