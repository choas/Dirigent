//! The Fast LLM page.

use eframe::egui;

use super::row::{RowStyle, caption, mono_field, settings_grid, settings_row};
use crate::app::DirigentApp;

impl DirigentApp {
    pub(super) fn render_settings_fast_llm(&mut self, ui: &mut egui::Ui, fs: f32) {
        let semantic = self.semantic.clone();
        let style = RowStyle {
            semantic: &semantic,
            fs,
            mark_gated: false,
        };
        let validation = crate::fast_llm::validate_base_url(&self.settings.fast_llm_base_url);
        let key_approved = match &validation {
            Ok(origin) => crate::settings::fast_llm_key_host_approved(
                self.settings.fast_llm_api_key.trim(),
                origin,
            ),
            Err(_) => false,
        };

        settings_grid("fast_llm_grid").show(ui, |ui| {
            settings_row(ui, &style, "Enabled:", "fast_llm_enabled", |ui| {
                ui.checkbox(
                    &mut self.settings.fast_llm_enabled,
                    "Use a fast LLM for simple calls",
                )
                .on_hover_text(
                    "When off, features that can use the fast LLM fall back to manual input.",
                );
            });
            settings_row(ui, &style, "Provider:", "fast_llm_provider", |ui| {
                ui.add(mono_field(
                    &mut self.settings.fast_llm_provider,
                    "e.g. Ollama, OpenAI",
                ))
                .on_hover_text("Display name only \u{2014} the Base URL determines the endpoint.");
            });
            settings_row(ui, &style, "Base URL:", "fast_llm_base_url", |ui| {
                ui.vertical(|ui| {
                    ui.add(mono_field(
                        &mut self.settings.fast_llm_base_url,
                        "http://localhost:11434/v1",
                    ))
                    .on_hover_text(
                        "OpenAI-compatible base URL. `/chat/completions` is appended. \
                         Must be https, except for localhost / private-network hosts.",
                    );
                    match &validation {
                        Ok(origin) => caption(ui, &semantic, format!("Requests go to {origin}")),
                        Err(e) => {
                            ui.label(egui::RichText::new(e).small().color(semantic.danger));
                        }
                    }
                });
            });
            settings_row(ui, &style, "API key:", "fast_llm_api_key", |ui| {
                ui.vertical(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.fast_llm_api_key)
                            .desired_width(super::row::FIELD_WIDTH)
                            .hint_text("optional \u{2014} not needed for local Ollama")
                            .password(true)
                            .font(egui::TextStyle::Monospace),
                    )
                    .on_hover_text(
                        "Sent as a Bearer token. Leave empty for local providers. It is never \
                         sent to an endpoint you have not approved here.",
                    );
                    let key_set = !self.settings.fast_llm_api_key.trim().is_empty();
                    let note = match (key_set, key_approved) {
                        (false, _) => "Stored in .Dirigent/settings.json.",
                        (true, true) => {
                            "Stored in .Dirigent/settings.json; approved for the origin above."
                        }
                        (true, false) => {
                            "Stored in .Dirigent/settings.json; Save approves sending it to \
                             the origin above."
                        }
                    };
                    caption(ui, &semantic, note);
                });
            });
            settings_row(ui, &style, "Model:", "fast_llm_model", |ui| {
                ui.add(mono_field(
                    &mut self.settings.fast_llm_model,
                    "gemma4:26b-mlx",
                ));
            });
        });
    }
}
