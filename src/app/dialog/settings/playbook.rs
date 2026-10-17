//! The Playbook page: one card per play.

use eframe::egui;

use super::row::{ConfirmAction, confirm_button, empty_hint};
use crate::app::{DirigentApp, SPACE_SM, icon};
use crate::settings::{self, default_playbook};

impl DirigentApp {
    pub(super) fn render_playbook_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.small_button("+ Add Play").clicked() {
                self.settings.playbook.push(settings::Play {
                    name: "New Play".to_string(),
                    prompt: String::new(),
                    command: None,
                });
            }
            let question = format!(
                "Replace {} play(s) with the defaults?",
                self.settings.playbook.len()
            );
            if confirm_button(
                ui,
                &mut self.settings_page.confirm,
                ConfirmAction::ResetPlaybook,
                "Reset Defaults",
                &question,
                "Reset",
            ) {
                self.settings.playbook = default_playbook();
            }
        });
    }

    pub(super) fn render_settings_playbook(&mut self, ui: &mut egui::Ui, fs: f32) {
        if self.settings.playbook.is_empty() {
            empty_hint(
                ui,
                &self.semantic,
                "No plays configured. Add a play or reset to defaults.",
            );
        }

        let mut remove_play_idx = None;
        let num_plays = self.settings.playbook.len();

        for i in 0..num_plays {
            self.render_settings_play_card(ui, i, fs, &mut remove_play_idx);
            ui.add_space(SPACE_SM);
        }

        if let Some(idx) = remove_play_idx {
            self.settings.playbook.remove(idx);
        }
    }

    fn render_settings_play_card(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        fs: f32,
        remove_play_idx: &mut Option<usize>,
    ) {
        self.semantic.card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings.playbook[i].name)
                        .desired_width(200.0)
                        .font(egui::TextStyle::Body),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(icon("\u{2715}", fs))
                        .on_hover_text("Delete play")
                        .clicked()
                    {
                        *remove_play_idx = Some(i);
                    }
                });
            });
            ui.add(
                egui::TextEdit::multiline(&mut self.settings.playbook[i].prompt)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3)
                    .hint_text("Prompt text...")
                    .font(egui::TextStyle::Monospace),
            );
            let cmd = self.settings.playbook[i]
                .command
                .get_or_insert_with(String::new);
            ui.add(
                egui::TextEdit::singleline(cmd)
                    .desired_width(f32::INFINITY)
                    .hint_text("Command (optional, runs before prompt)...")
                    .font(egui::TextStyle::Monospace),
            );
            if self.settings.playbook[i]
                .command
                .as_ref()
                .is_some_and(|c| c.is_empty())
            {
                self.settings.playbook[i].command = None;
            }
        });
    }
}
