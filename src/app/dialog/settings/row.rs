//! Shared building blocks for the settings pages: labelled grid rows with the
//! trust-gate glyph, two-step confirmations, and the ✓/✗ outcome line that
//! both "Test Connection" buttons use.

use std::time::Duration;

use eframe::egui;

use crate::app::{SPACE_MD, SPACE_SM, SPACE_XS};
use crate::settings::{SemanticColors, is_repo_safe_field};

pub(super) const GATED_HINT: &str = "Execution-capable. From a repository's .Dirigent/settings.json \
     this field only applies after you trust the repository (see Security & Trust).";

/// Width of single-line text inputs in the settings grids.
pub(super) const FIELD_WIDTH: f32 = 250.0;

/// How a page marks its rows: mixed pages mark each execution-capable row
/// with a lock glyph; fully gated pages carry one badge in their header and
/// pass `mark_gated: false`.
pub(super) struct RowStyle<'a> {
    pub semantic: &'a SemanticColors,
    pub fs: f32,
    pub mark_gated: bool,
}

pub(super) fn settings_grid(id: impl std::hash::Hash) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([SPACE_MD, SPACE_SM])
}

/// One labelled row in a settings grid. `field` is the serde name of the
/// `Settings` field the row edits; the glyph is derived from the trust safe
/// list, never set by hand.
pub(super) fn settings_row(
    ui: &mut egui::Ui,
    style: &RowStyle<'_>,
    label: &str,
    field: &str,
    widget: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.label(label);
        if style.mark_gated && !is_repo_safe_field(field) {
            lock_glyph(ui, style.semantic, style.fs);
        }
    });
    widget(ui);
    ui.end_row();
}

/// The lock comes from egui's bundled emoji fallback (the app's icon font has
/// no U+1F512), so it is plain `RichText`, not [`crate::app::icon`].
pub(super) fn lock_glyph(ui: &mut egui::Ui, semantic: &SemanticColors, fs: f32) -> egui::Response {
    ui.add(egui::Label::new(
        egui::RichText::new("\u{1F512}")
            .size(fs * 0.85)
            .color(semantic.tertiary_text),
    ))
    .on_hover_text(GATED_HINT)
}

/// A monospace single-line input of the standard width.
pub(super) fn mono_field<'a>(value: &'a mut String, hint: &'a str) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(value)
        .desired_width(FIELD_WIDTH)
        .hint_text(hint)
        .font(egui::TextStyle::Monospace)
}

pub(super) fn caption(ui: &mut egui::Ui, semantic: &SemanticColors, text: impl Into<String>) {
    ui.label(
        egui::RichText::new(text.into())
            .small()
            .color(semantic.tertiary_text),
    );
}

pub(super) fn sub_heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(SPACE_SM);
    ui.strong(text);
    ui.add_space(SPACE_XS);
}

pub(super) fn empty_hint(ui: &mut egui::Ui, semantic: &SemanticColors, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .italics()
            .color(semantic.tertiary_text),
    );
}

/// Destructive list actions that ask once before replacing a whole list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ConfirmAction {
    ResetAgents,
    InitAgents,
    ResetLsp,
    InitLsp,
    ResetCommands,
    ResetPlaybook,
}

/// Two-step confirmation in place: the first click arms `action` and swaps
/// the button for the question with [confirm] [Keep]; returns `true` on the
/// confirming click. Arming another action disarms this one.
pub(super) fn confirm_button(
    ui: &mut egui::Ui,
    state: &mut Option<ConfirmAction>,
    action: ConfirmAction,
    label: &str,
    question: &str,
    confirm_label: &str,
) -> bool {
    if *state == Some(action) {
        ui.label(egui::RichText::new(question).small());
        let yes = ui.small_button(confirm_label).clicked();
        let no = ui.small_button("Keep").clicked();
        if yes || no {
            *state = None;
        }
        return yes;
    }
    if ui.small_button(label).clicked() {
        *state = Some(action);
    }
    false
}

/// "✓ reply (1.2s)" or "✗ error", first line only, full text on hover.
pub(super) fn render_test_outcome(
    ui: &mut egui::Ui,
    semantic: &SemanticColors,
    result: &Result<String, String>,
    elapsed: Duration,
) {
    let secs = elapsed.as_secs_f32();
    match result {
        Ok(reply) => {
            ui.label(
                egui::RichText::new(format!(
                    "\u{2713} {} ({secs:.1}s)",
                    super::connection_test::reply_preview(reply)
                ))
                .color(semantic.success),
            )
            .on_hover_text(reply);
        }
        Err(err) => {
            ui.label(
                egui::RichText::new(format!(
                    "\u{2717} {}",
                    super::connection_test::reply_preview(err)
                ))
                .color(semantic.danger),
            )
            .on_hover_text(err);
        }
    }
}
