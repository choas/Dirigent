use eframe::egui;

use super::super::{DirigentApp, icon_small};
use crate::agents::{AgentKind, AgentStatus};
use crate::git;
use crate::settings::VcsBackend;

/// Return the current process RSS in megabytes (macOS only).
#[cfg(target_os = "macos")]
fn get_memory_usage_mb() -> Option<u64> {
    use std::mem;

    #[allow(non_camel_case_types)]
    type mach_port_t = u32;
    #[allow(non_camel_case_types)]
    type kern_return_t = i32;
    #[allow(non_camel_case_types)]
    type task_flavor_t = u32;
    #[allow(non_camel_case_types)]
    type task_info_t = *mut i32;
    #[allow(non_camel_case_types)]
    type mach_msg_type_number_t = u32;

    const MACH_TASK_BASIC_INFO: task_flavor_t = 20;
    const MACH_TASK_BASIC_INFO_COUNT: mach_msg_type_number_t = 12; // sizeof(mach_task_basic_info) / sizeof(natural_t)

    #[repr(C)]
    #[allow(non_camel_case_types)]
    struct mach_task_basic_info {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: [i32; 2],   // time_value_t
        system_time: [i32; 2], // time_value_t
        policy: i32,
        suspend_count: i32,
    }

    unsafe extern "C" {
        fn mach_task_self() -> mach_port_t;
        fn task_info(
            target_task: mach_port_t,
            flavor: task_flavor_t,
            task_info_out: task_info_t,
            task_info_outCnt: *mut mach_msg_type_number_t,
        ) -> kern_return_t;
    }

    unsafe {
        let mut info: mach_task_basic_info = mem::zeroed();
        let mut count = MACH_TASK_BASIC_INFO_COUNT;
        let kr = task_info(
            mach_task_self(),
            MACH_TASK_BASIC_INFO,
            &mut info as *mut _ as task_info_t,
            &mut count,
        );
        if kr == 0 {
            Some(info.resident_size / (1024 * 1024))
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn get_memory_usage_mb() -> Option<u64> {
    None
}

fn is_default_branch(branch: &str) -> bool {
    branch == "main" || branch == "master"
}

fn paint_status_branch_badge(
    ui: &mut egui::Ui,
    branch: &str,
    font_size: f32,
    bg: egui::Color32,
    fg: egui::Color32,
) -> egui::Response {
    let font = egui::FontId::monospace(font_size * 0.85);
    let text = format!("\u{25CF} {}", branch);
    let galley = ui.painter().layout_no_wrap(text, font, fg);
    let desired = galley.size() + egui::vec2(8.0, 2.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, bg);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp
}

impl DirigentApp {
    pub(in super::super) fn render_status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status_bar").show_inside(ui, |ui| {
            let ctx = ui.ctx().clone();
            ui.horizontal(|ui| {
                self.render_status_bar_git_info(ui);
                self.render_status_bar_db_cost(ui);
                self.render_status_bar_agents(ui, &ctx);
                self.render_status_bar_cached_cost(ui);
                self.render_status_bar_message(ui, &ctx);
            });
        });
    }

    /// Render the git branch and status summary in the status bar.
    fn render_status_bar_git_info(&mut self, ui: &mut egui::Ui) {
        if let Some(info) = self.git.info.clone() {
            self.render_status_bar_branch(ui, &info);
            self.render_status_bar_pr(ui);
            self.render_status_bar_summary(ui, &info);
        } else {
            self.render_status_bar_no_repo(ui);
        }
    }

    fn render_status_bar_branch(&self, ui: &mut egui::Ui, info: &git::GitInfo) {
        let branch_label = if is_default_branch(&info.branch) {
            ui.label(icon_small(
                &format!("\u{25CF} {}", info.branch),
                self.settings.font_size,
            ))
        } else {
            paint_status_branch_badge(
                ui,
                &info.branch,
                self.settings.font_size,
                self.semantic.warning,
                self.semantic.badge_text,
            )
        };
        branch_label.on_hover_text(format!(
            "{} {}",
            info.last_commit_hash, info.last_commit_message
        ));
    }

    fn render_status_bar_pr(&self, ui: &mut egui::Ui) {
        let Some(pr_num) = self.git.pr_number else {
            return;
        };
        ui.separator();
        let resp = ui.add(
            egui::Label::new(
                egui::RichText::new(format!("PR #{}", pr_num))
                    .monospace()
                    .small()
                    .color(self.semantic.accent),
            )
            .sense(egui::Sense::click()),
        );
        if resp.clicked()
            && let Some(ref url) = self.git.pr_url
        {
            let _ = std::process::Command::new("open").arg(url).spawn();
        }
        resp.on_hover_text("Open pull request in browser");
    }

    fn render_status_bar_summary(&self, ui: &mut egui::Ui, info: &git::GitInfo) {
        let summary = git::format_status_summary(info);
        if !summary.is_empty() {
            ui.separator();
            ui.label(egui::RichText::new(summary).monospace().small());
        }
    }

    fn render_status_bar_no_repo(&mut self, ui: &mut egui::Ui) {
        let init_label = match self.settings.vcs_backend {
            VcsBackend::Jj => "not a jj repository \u{2014} click to init",
            VcsBackend::Git => "not a git repository \u{2014} click to init",
        };
        if ui
            .add(
                egui::Label::new(
                    egui::RichText::new(init_label)
                        .monospace()
                        .small()
                        .color(self.semantic.tertiary_text),
                )
                .sense(egui::Sense::click()),
            )
            .clicked()
        {
            self.git_init_confirm = Some(self.project_root.clone());
        }
    }

    /// Render the total DB cost (inline, left-aligned) in the status bar.
    fn render_status_bar_db_cost(&self, ui: &mut egui::Ui) {
        if self.cached_total_cost > 0.0 {
            ui.separator();
            ui.label(
                egui::RichText::new(format!("${:.2}", self.cached_total_cost))
                    .monospace()
                    .small()
                    .color(self.semantic.tertiary_text),
            )
            .on_hover_text("Total API cost for this project");
        }
    }

    /// Render agent status indicators and request repaint while running.
    fn render_status_bar_agents(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let has_any_status = self
            .settings
            .agents
            .iter()
            .any(|a| a.enabled && self.agent_state.statuses.contains_key(&a.kind));

        if has_any_status {
            ui.separator();
            // Collect agent info to avoid borrowing self.settings while calling &mut self.
            let agent_items: Vec<(AgentKind, String)> = self
                .settings
                .agents
                .iter()
                .filter(|a| a.enabled)
                .map(|a| (a.kind, a.display_name().to_string()))
                .collect();
            for (kind, name) in &agent_items {
                self.render_single_agent_status(ui, *kind, name);
            }
        }
        if self
            .agent_state
            .statuses
            .values()
            .any(|s| *s == AgentStatus::Running)
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// Render a single agent's status indicator in the status bar.
    fn render_single_agent_status(&mut self, ui: &mut egui::Ui, kind: AgentKind, name: &str) {
        let status = self
            .agent_state
            .statuses
            .get(&kind)
            .copied()
            .unwrap_or(AgentStatus::Idle);
        let (icon_str, color) = match status {
            AgentStatus::Idle => return,
            AgentStatus::Running => ("\u{21BB}", self.semantic.accent),
            AgentStatus::Passed => ("\u{2713}", self.semantic.success),
            AgentStatus::Failed => ("\u{2717}", self.semantic.danger),
            AgentStatus::Error => ("!", self.semantic.danger),
        };
        let label_text = format!("{} {}", name, icon_str);
        let mut resp = ui.add(
            egui::Label::new(
                egui::RichText::new(&label_text)
                    .monospace()
                    .small()
                    .color(color),
            )
            .sense(egui::Sense::click()),
        );
        if let Some(output) = self.agent_state.latest_output.get(&kind) {
            let preview = if output.len() > 300 {
                format!("{}...", super::super::truncate_str(output, 300))
            } else {
                output.clone()
            };
            resp = resp.on_hover_text(preview);
        }
        if resp.clicked() {
            if self.agent_state.show_output == Some(kind) {
                self.agent_state.show_output = None;
            } else {
                self.agent_state.show_output = Some(kind);
            }
        }
    }

    /// Render right-aligned info (frame time breakdown, memory usage) in the status bar.
    fn render_status_bar_cached_cost(&self, ui: &mut egui::Ui) {
        if !self.settings.show_frame_timing {
            return;
        }
        let mem = get_memory_usage_mb();
        let frame_ms = self.last_frame_time.as_secs_f64() * 1000.0;
        let poll_ms = self.last_poll_time.as_secs_f64() * 1000.0;
        let tree_ms = self.last_render_file_tree_time.as_secs_f64() * 1000.0;
        let pool_ms = self.last_render_cue_pool_time.as_secs_f64() * 1000.0;
        let code_ms = self.last_render_code_viewer_time.as_secs_f64() * 1000.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(mb) = mem {
                ui.label(
                    egui::RichText::new(format!("{mb} MB"))
                        .monospace()
                        .small()
                        .color(self.semantic.muted_text()),
                )
                .on_hover_text("Process memory (RSS)");
            }
            let frame_color = if frame_ms > 33.0 {
                self.semantic.danger
            } else if frame_ms > 16.6 {
                egui::Color32::from_rgb(255, 165, 0) // orange
            } else {
                self.semantic.muted_text()
            };
            let timing_text = format!(
                "{frame_ms:.1} ms  poll {poll_ms:.1} | tree {tree_ms:.1} | pool {pool_ms:.1} | code {code_ms:.1}"
            );
            let resp = ui.add(
                egui::Label::new(
                    egui::RichText::new(&timing_text)
                        .monospace()
                        .small()
                        .color(frame_color),
                )
                .sense(egui::Sense::click()),
            )
            .on_hover_text("Click to copy. Frame: total ms  poll | file tree | cue pool | code viewer. Budget: 16.6 ms");
            if resp.clicked() {
                ui.ctx().copy_text(timing_text);
            }
        });
    }

    /// Render the transient status message with auto-dismiss and fade.
    fn render_status_bar_message(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let busy = self.git.pr.import_op.in_flight()
            || self.git.push_op.in_flight()
            || self.git.pull_op.in_flight()
            || self.git.pr.create_op.in_flight()
            || self.git.pr.notify_op.in_flight()
            || self.git.move_to_branch_op.in_flight();
        let expired = !busy
            && matches!(&self.status_message, Some((_, when)) if when.elapsed().as_secs_f32() >= STATUS_VISIBLE_SECS + STATUS_FADE_SECS);
        if expired {
            self.status_message = None;
        }
        if let Some((ref msg, ref when)) = self.status_message {
            let elapsed = when.elapsed().as_secs_f32();
            let alpha = if elapsed > STATUS_VISIBLE_SECS {
                ((STATUS_VISIBLE_SECS + STATUS_FADE_SECS - elapsed) / STATUS_FADE_SECS)
                    .clamp(0.0, 1.0)
            } else {
                1.0
            };
            let color = self.semantic.status_message_with_alpha(alpha);
            ui.separator();
            let resp = ui.add(
                egui::Label::new(
                    egui::RichText::new(msg.as_str())
                        .monospace()
                        .small()
                        .color(color),
                )
                .sense(egui::Sense::click()),
            );
            resp.clone().on_hover_text("Click to copy");
            if resp.clicked() {
                ui.ctx().copy_text(msg.clone());
            }
            if elapsed < STATUS_VISIBLE_SECS {
                // Nothing else may be repainting an idle app: wake up exactly
                // when the fade is due instead of relying on the next event.
                ctx.request_repaint_after(std::time::Duration::from_secs_f32(
                    STATUS_VISIBLE_SECS - elapsed,
                ));
            } else if elapsed < STATUS_VISIBLE_SECS + STATUS_FADE_SECS {
                // Fade in steps: about 16 repaints per second after egui's
                // predicted-frame-time compensation, not one per vsync.
                ctx.request_repaint_after(STATUS_FADE_STEP);
            }
        }
    }
}

/// How long a status message stays fully visible before it starts to fade.
const STATUS_VISIBLE_SECS: f32 = 4.0;
/// Duration of the fade-out that follows.
const STATUS_FADE_SECS: f32 = 2.0;
/// Repaint interval requested while fading.
const STATUS_FADE_STEP: std::time::Duration = std::time::Duration::from_millis(80);
