//! The SSH Servers page: one card per host, with an inline connection test.

use std::time::Instant;

use eframe::egui;

use super::SshTest;
use super::row::{caption, empty_hint, render_test_outcome, settings_grid};
use crate::app::{DirigentApp, SPACE_SM, SPACE_XS, icon};
use crate::settings::{SshAuthKind, SshServer};

impl DirigentApp {
    pub(super) fn render_ssh_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.small_button("+ Add Server").clicked() {
                self.settings.ssh_servers.push(SshServer::default());
            }
        });
    }

    pub(super) fn render_settings_ssh(&mut self, ui: &mut egui::Ui, fs: f32) {
        if self.settings.ssh_servers.is_empty() {
            empty_hint(
                ui,
                &self.semantic,
                "No SSH servers configured. Add a server to browse remote files via SFTP.",
            );
        }

        let mut remove_idx = None;
        let num = self.settings.ssh_servers.len();

        for i in 0..num {
            self.render_settings_ssh_card(ui, i, fs, &mut remove_idx);
            ui.add_space(SPACE_SM);
        }

        if let Some(idx) = remove_idx {
            self.settings.ssh_servers.remove(idx);
            // Card indices shifted; a pending or shown result would be misattributed.
            self.settings_page.ssh_test = None;
        }
    }

    fn render_settings_ssh_card(
        &mut self,
        ui: &mut egui::Ui,
        idx: usize,
        fs: f32,
        remove_idx: &mut Option<usize>,
    ) {
        self.semantic.card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings.ssh_servers[idx].name)
                        .desired_width(200.0)
                        .hint_text(format!("Server {}", idx + 1))
                        .font(egui::TextStyle::Body),
                );
                let server = &self.settings.ssh_servers[idx];
                if !server.host.is_empty() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{}@{}:{}",
                            server.username, server.host, server.port
                        ))
                        .small()
                        .color(self.semantic.tertiary_text),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(icon("\u{2715}", fs))
                        .on_hover_text("Delete server")
                        .clicked()
                    {
                        *remove_idx = Some(idx);
                    }
                });
            });
            ui.add_space(SPACE_XS);
            settings_grid(format!("ssh_grid_{}", idx)).show(ui, |ui| {
                self.render_ssh_fields(ui, idx);
            });
            ui.add_space(SPACE_XS);
            self.render_ssh_test_row(ui, idx);
        });
    }

    fn render_ssh_fields(&mut self, ui: &mut egui::Ui, idx: usize) {
        let semantic = self.semantic.clone();
        let server = &mut self.settings.ssh_servers[idx];

        ui.label("Host:");
        ui.add(
            egui::TextEdit::singleline(&mut server.host)
                .desired_width(200.0)
                .hint_text("192.168.1.100 or hostname")
                .font(egui::TextStyle::Monospace),
        );
        ui.end_row();

        ui.label("Port:");
        let mut port_str = server.port.to_string();
        ui.add(
            egui::TextEdit::singleline(&mut port_str)
                .desired_width(60.0)
                .font(egui::TextStyle::Monospace),
        );
        if let Ok(p) = port_str.parse::<u16>() {
            server.port = p;
        }
        ui.end_row();

        ui.label("Username:");
        ui.add(
            egui::TextEdit::singleline(&mut server.username)
                .desired_width(200.0)
                .hint_text("user")
                .font(egui::TextStyle::Monospace),
        );
        ui.end_row();

        ui.label("Auth:");
        let current = server.auth_kind.display_name();
        egui::ComboBox::from_id_salt(format!("ssh_auth_{}", idx))
            .selected_text(current)
            .show_ui(ui, |ui| {
                for kind in SshAuthKind::all() {
                    let label = kind.display_name();
                    if ui
                        .selectable_label(server.auth_kind == *kind, label)
                        .clicked()
                    {
                        server.auth_kind = kind.clone();
                    }
                }
            });
        ui.end_row();

        match server.auth_kind {
            SshAuthKind::KeyFile => {
                ui.label("Key file:");
                ui.add(
                    egui::TextEdit::singleline(&mut server.key_path)
                        .desired_width(200.0)
                        .hint_text("$HOME/.ssh/id_rsa")
                        .font(egui::TextStyle::Monospace),
                );
                ui.end_row();
            }
            SshAuthKind::Password => {
                ui.label("Password:");
                ui.vertical(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut server.password)
                            .desired_width(200.0)
                            .password(true)
                            .font(egui::TextStyle::Monospace),
                    );
                    caption(
                        ui,
                        &semantic,
                        "Not saved \u{2014} asked again on the next launch.",
                    );
                });
                ui.end_row();
            }
            SshAuthKind::Agent => {}
        }

        ui.label("Remote path:");
        ui.add(
            egui::TextEdit::singleline(&mut server.remote_path)
                .desired_width(200.0)
                .hint_text("/home/user/project")
                .font(egui::TextStyle::Monospace),
        );
        ui.end_row();
    }

    fn render_ssh_test_row(&mut self, ui: &mut egui::Ui, idx: usize) {
        // What this card shows: a running probe, or the last outcome.
        let (running_secs, outcome) = match self
            .settings_page
            .ssh_test
            .as_ref()
            .filter(|t| t.idx == idx)
        {
            Some(test) => match &test.outcome {
                None => (Some(test.started.elapsed().as_secs()), None),
                Some((result, elapsed)) => (None, Some((result.clone(), *elapsed))),
            },
            None => (None, None),
        };
        ui.horizontal(|ui| {
            if let Some(secs) = running_secs {
                ui.spinner();
                ui.label(egui::RichText::new(format!("connecting\u{2026} {secs}s")).weak());
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
                return;
            }
            let busy = self.ssh_test_op.in_flight();
            if ui
                .add_enabled(!busy, egui::Button::new("Test Connection").small())
                .on_hover_text("Connect over SSH and list the remote path over SFTP")
                .clicked()
            {
                self.test_ssh_connection(idx);
            }
            if let Some((result, elapsed)) = &outcome {
                render_test_outcome(ui, &self.semantic, result, *elapsed);
            }
        });
    }

    fn test_ssh_connection(&mut self, idx: usize) {
        if self.ssh_test_op.in_flight() {
            return;
        }
        let server = &self.settings.ssh_servers[idx];
        let config = crate::ssh::SshServerConfig {
            name: server.name.clone(),
            host: server.host.clone(),
            port: server.port,
            username: server.username.clone(),
            auth_method: match &server.auth_kind {
                SshAuthKind::Agent => crate::ssh::SshAuthMethod::Agent,
                SshAuthKind::KeyFile => crate::ssh::SshAuthMethod::KeyFile {
                    path: crate::app::util::expand_tilde(&server.key_path),
                },
                SshAuthKind::Password => crate::ssh::SshAuthMethod::Password {
                    password: server.password.clone(),
                },
            },
            remote_path: server.remote_path.clone(),
        };
        let remote_path = server.remote_path.clone();
        let success_msg = format!(
            "SSH + SFTP to {}@{}:{} succeeded",
            server.username, server.host, server.remote_path
        );
        self.settings_page.ssh_test = Some(SshTest {
            idx,
            started: Instant::now(),
            outcome: None,
        });
        let ctx = self.egui_ctx.clone();
        self.ssh_test_op.spawn_then(
            move || match crate::ssh::SshConnection::connect(&config) {
                Ok(conn) => {
                    let sftp_result = conn.list_dir(&remote_path);
                    conn.disconnect();
                    match sftp_result {
                        Ok(_) => Ok(success_msg),
                        Err(e) => Err(format!(
                            "SSH auth succeeded but SFTP failed for '{}': {}",
                            remote_path, e
                        )),
                    }
                }
                Err(e) => Err(format!("SSH connection failed: {}", e)),
            },
            move || {
                if let Some(c) = ctx.get() {
                    c.request_repaint();
                }
            },
        );
    }

    /// Deliver the result to the card that started the test; when the page
    /// is no longer open it goes to the status bar instead.
    pub(in crate::app) fn process_ssh_test_result(&mut self) {
        let result = match self.ssh_test_op.poll() {
            crate::app::AsyncPoll::Idle | crate::app::AsyncPoll::Pending => return,
            crate::app::AsyncPoll::Failed => Err("SSH test connection thread died".to_string()),
            crate::app::AsyncPoll::Ready(r) => r,
        };
        if self.dialogs.is_open(crate::app::DialogId::Settings)
            && let Some(test) = self.settings_page.ssh_test.as_mut()
        {
            let elapsed = test.started.elapsed();
            test.outcome = Some((result, elapsed));
            return;
        }
        self.settings_page.ssh_test = None;
        match result {
            Ok(msg) => self.set_status_message(msg),
            Err(msg) => self.set_status_message(msg),
        }
    }
}
