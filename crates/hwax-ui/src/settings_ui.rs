use super::*;

impl App {
    pub(crate) fn send_settings(&mut self, external_access: Option<bool>, pawnio_enabled: Option<bool>) {
        if self.tx.send(ClientMessage::SettingsSet { external_access, pawnio_enabled }).is_ok() {
            self.pending_settings = true;
        }
    }

    /// Modal "Impostazioni": Esc, click outside or × closes it.
    pub(crate) fn settings_modal(&mut self, ctx: &egui::Context) {
        let (p, t) = (theme::pal(), tr());
        let frame = egui::Frame::popup(&ctx.global_style())
            .fill(p.surface)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 20 });
        let max_h = (ctx.content_rect().height() - 120.0).max(240.0);
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("settings")).frame(frame).show(ctx, |ui| {
            ui.set_width(540.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.settings).font(semibold(18.0)).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = theme::close_button(ui).clicked());
            });
            egui::ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h).auto_shrink([false, true]).show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.settings_body(ui, ctx);
                },
            );
        });
        if close || resp.should_close() {
            self.settings_open = false;
        }
    }

    /// Modal post-aggiornamento: Esc, click fuori, × o pulsante Chiudi lo chiudono e salvano `last_seen_version`.
    pub(crate) fn changelog_modal(&mut self, ctx: &egui::Context) {
        let (p, t) = (theme::pal(), tr());
        let version = env!("CARGO_PKG_VERSION");
        let frame = egui::Frame::popup(&ctx.global_style())
            .fill(p.surface)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 20 });
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("changelog")).frame(frame).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new((t.changelog_title)(version)).font(semibold(18.0)).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = theme::close_button(ui).clicked());
            });
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            for item in t.changelog_items {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new("•").font(semibold(13.5)).color(p.text_dim));
                    ui.add(egui::Label::new(RichText::new(*item).size(13.5).color(p.text)).wrap());
                });
            }
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t.changelog_close).clicked() {
                    close = true;
                }
            });
        });
        if close || resp.should_close() {
            self.changelog_open = false;
            self.prefs.last_seen_version = Some(version.to_owned());
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
    }

    fn settings_body(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let (p, t) = (theme::pal(), tr());
        let dim = p.text_dim;
        theme::card(ui, t.sections[0], |ui| {
            theme::setting_row(ui, true, t.theme, &[], 260.0, |ui| {
                for choice in ThemeChoice::ALL.into_iter().rev() {
                    if theme::chip(ui, choice.label(), self.prefs.theme == choice).clicked()
                        && self.prefs.theme != choice
                    {
                        if let Err(e) = self.prefs.set_theme(choice) {
                            self.last_error = Some(e);
                        }
                        self.theme_dirty = true;
                    }
                }
            });
            theme::setting_row(ui, false, t.language, &[], 200.0, |ui| {
                for choice in Lang::ALL.into_iter().rev() {
                    if theme::chip(ui, choice.label(), self.prefs.lang == choice).clicked() && self.prefs.lang != choice
                    {
                        if let Err(e) = self.prefs.set_lang(choice) {
                            self.last_error = Some(e);
                        }
                        self.refresh_virtual_labels();
                        ctx.request_repaint();
                    }
                }
            });
        });
        // close_to_tray, check_updates, notify_alerts, auto_record
        let mut flip = [false; 4];
        let mut autostart_flip = false;
        theme::card(ui, t.sections[1], |ui| {
            theme::setting_row(ui, true, t.autostart, &[(t.autostart_sub, dim)], 42.0, |ui| {
                autostart_flip = theme::toggle(ui, self.autostart, "", true).clicked();
            });
            theme::setting_row(ui, false, t.close_to_tray, &[(t.close_to_tray_sub, dim)], 42.0, |ui| {
                flip[0] = theme::toggle(ui, self.prefs.close_to_tray, "", true).clicked();
            });
            theme::setting_row(ui, false, t.check_updates, &[(t.check_updates_sub, dim)], 42.0, |ui| {
                flip[1] = theme::toggle(ui, self.prefs.check_updates, "", true).clicked();
            });
        });
        let mut pick: Option<Option<String>> = None;
        let mut pick_interval: Option<u64> = None;
        let mut pick_alpha: Option<u8> = None;
        let mut pick_horiz: Option<bool> = None;
        let (mut flip_labels, mut flip_click) = (false, false);
        theme::card(ui, t.sections[2], |ui| {
            theme::setting_row(ui, true, t.notify_alerts, &[(t.notify_alerts_sub, dim)], 42.0, |ui| {
                flip[2] = theme::toggle(ui, self.prefs.notify_alerts, "", true).clicked();
            });
            theme::setting_row(ui, false, t.auto_record, &[(t.auto_record_sub, dim)], 42.0, |ui| {
                flip[3] = theme::toggle(ui, self.prefs.auto_record, "", true).clicked();
            });
            theme::setting_row(ui, false, t.interval, &[(t.interval_sub, dim)], 270.0, |ui| {
                for &(ms, label) in INTERVAL_CHOICES.iter().rev() {
                    if theme::chip(ui, label, self.prefs.interval_ms == ms).clicked() && self.prefs.interval_ms != ms {
                        pick_interval = Some(ms);
                    }
                }
            });
            theme::setting_row(ui, false, t.tray_value, &[(t.tray_value_sub, dim)], 220.0, |ui| {
                let cur = match self.prefs.tray_sensor.as_deref() {
                    None => t.tray_auto.to_owned(),
                    Some("") => t.tray_none.to_owned(),
                    Some(id) => self.index.get(id).map_or_else(|| id.to_owned(), |&i| self.display_name(i).into_owned()),
                };
                egui::ComboBox::from_id_salt("tray_sensor").selected_text(cur).width(220.0).show_ui(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        let sel = self.prefs.tray_sensor.as_deref();
                        for (v, label) in [(None, t.tray_auto), (Some(""), t.tray_none)] {
                            if ui.selectable_label(sel == v, label).clicked() {
                                pick = Some(v.map(str::to_owned));
                            }
                        }
                        for (i, s) in self.sensors.iter().enumerate() {
                            let label = format!("{} — {}", s.d.device, self.display_name(i));
                            if ui.selectable_label(sel == Some(s.d.id.as_str()), label).clicked() {
                                pick = Some(Some(s.d.id.clone()));
                            }
                        }
                    });
                });
            });
            theme::setting_row(ui, false, t.widget_opacity, &[(t.widget_opacity_sub, dim)], 260.0, |ui| {
                for &(a, label) in OPACITY_CHOICES.iter().rev() {
                    if theme::chip(ui, label, self.prefs.widget_alpha == a).clicked() && self.prefs.widget_alpha != a {
                        pick_alpha = Some(a);
                    }
                }
            });
            theme::setting_row(ui, false, t.widget_layout, &[], 220.0, |ui| {
                for (h, label) in [(true, t.widget_horizontal), (false, t.widget_vertical)] {
                    if theme::chip(ui, label, self.prefs.widget_horizontal == h).clicked()
                        && self.prefs.widget_horizontal != h
                    {
                        pick_horiz = Some(h);
                    }
                }
            });
            theme::setting_row(ui, false, t.widget_labels, &[(t.widget_labels_sub, dim)], 42.0, |ui| {
                flip_labels = theme::toggle(ui, self.prefs.widget_labels, "", true).clicked();
            });
            theme::setting_row(ui, false, t.widget_click_through, &[(t.widget_click_through_sub, dim)], 42.0, |ui| {
                flip_click = theme::toggle(ui, self.prefs.widget_click_through, "", true).clicked();
            });
        });
        if flip_labels {
            self.prefs.widget_labels = !self.prefs.widget_labels;
            self.widget_horiz_w = None;
            self.widget_horiz_sig.clear();
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if flip_click {
            self.toggle_click_through();
        }
        if let Some(ms) = pick_interval {
            self.prefs.interval_ms = hwax_protocol::clamp_interval(ms);
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if let Some(a) = pick_alpha {
            self.prefs.widget_alpha = a.clamp(140, 255);
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if let Some(h) = pick_horiz {
            self.prefs.widget_horizontal = h;
            self.widget_horiz_w = None;
            self.widget_horiz_sig.clear();
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if autostart_flip {
            // UI tests click through this modal; they must never touch the real HKCU Run key.
            match if cfg!(test) { Ok(()) } else { autostart::set(!self.autostart) } {
                Ok(()) => self.autostart = !self.autostart,
                Err(e) => self.last_error = Some((t.autostart_failed)(&e)),
            }
        }
        if let Some(t) = pick {
            self.prefs.tray_sensor = t;
            self.refresh_tray();
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if flip.contains(&true) {
            self.prefs.close_to_tray ^= flip[0];
            self.prefs.check_updates ^= flip[1];
            self.prefs.notify_alerts ^= flip[2];
            self.prefs.auto_record ^= flip[3];
            if flip[1] {
                self.updater.iter().for_each(|u| u.enable(self.prefs.check_updates));
            }
            if flip[3] && !self.prefs.auto_record {
                if self.auto_rec.is_active() {
                    self.stop_recording();
                } else {
                    self.auto_rec.reset();
                }
            }
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        let live = matches!(self.conn, Conn::Connected);
        let note = if !live {
            Some(t.daemon_down)
        } else if self.daemon.is_none() {
            Some(t.loading)
        } else {
            None
        };
        let can = note.is_none() && !self.pending_settings;
        let cur = self.daemon.unwrap_or_default();
        let mut set = (None, None);
        let mut pawnio_click: Option<pawnio_mgr::Action> = None;
        let pawnio_status = match &self.kernel {
            Some(KernelStatus::Active { driver }) => Some(((t.pawnio_active)(driver), p.ok)),
            Some(KernelStatus::FallbackUserMode { reason, .. }) => {
                Some(((t.pawnio_inactive)(&t.reason(reason)), p.warn))
            }
            None => None,
        };
        let pawnio_active = matches!(self.kernel, Some(KernelStatus::Active { .. }));
        let show_uninstall = self.pawnio_installed || pawnio_active;
        let waiting_uninstall = self.pending_pawnio_uninstall.is_some();
        let mgr_op = self.pawnio_mgr.as_ref().map_or(&pawnio_mgr::PawnIoOp::Idle, pawnio_mgr::PawnIoMgr::op);
        let pawnio_busy = waiting_uninstall || matches!(mgr_op, pawnio_mgr::PawnIoOp::Busy(..));
        let pawnio_op_note: Option<(String, Color32)> = if waiting_uninstall {
            Some((t.pawnio_uninstalling_wait.into(), p.warn))
        } else {
            match mgr_op {
                pawnio_mgr::PawnIoOp::Idle => None,
                pawnio_mgr::PawnIoOp::Busy(pawnio_mgr::Action::Install, Some(pct)) => {
                    Some(((t.pawnio_installing_pct)(*pct), p.warn))
                }
                pawnio_mgr::PawnIoOp::Busy(pawnio_mgr::Action::Install, None) => {
                    Some((t.pawnio_installing.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Busy(pawnio_mgr::Action::Uninstall, _) => {
                    Some((t.pawnio_uninstalling.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Install, reboot: false } => {
                    Some((t.pawnio_installed_ok.into(), p.ok))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Install, reboot: true } => {
                    Some((t.pawnio_installed_reboot.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Uninstall, reboot: false } => {
                    Some((t.pawnio_uninstalled_ok.into(), p.ok))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Uninstall, reboot: true } => {
                    Some((t.pawnio_uninstalled_reboot.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Failed(e) => Some(((t.pawnio_action_failed)(e), p.bad)),
            }
        };
        theme::card(ui, t.sections[3], |ui| {
            let mut notes = vec![(t.external_access_sub, dim)];
            notes.extend(note.map(|n| (n, p.warn)));
            theme::setting_row(ui, true, t.external_access, &notes, 42.0, |ui| {
                if theme::toggle(ui, cur.external_access, "", can).clicked() {
                    set.0 = Some(!cur.external_access);
                }
            });
            let mut notes: Vec<(&str, egui::Color32)> = Vec::with_capacity(2);
            notes.extend(pawnio_status.as_ref().map(|(s, c)| (s.as_str(), *c)));
            notes.push((t.pawnio_sub, dim));
            theme::setting_row(ui, false, t.pawnio, &notes, 42.0, |ui| {
                if theme::toggle(ui, cur.pawnio_enabled, "", can).clicked() {
                    set.1 = Some(!cur.pawnio_enabled);
                }
            });
            let tip = if show_uninstall { t.pawnio_uninstall_tip } else { t.pawnio_install_tip };
            let btn_label = if show_uninstall { t.pawnio_uninstall_btn } else { t.pawnio_install_btn };
            let mut notes: Vec<(&str, egui::Color32)> = Vec::with_capacity(3);
            notes.push((t.pawnio_manage_sub, dim));
            notes.push((tip, dim));
            notes.extend(pawnio_op_note.as_ref().map(|(s, c)| (s.as_str(), *c)));
            theme::setting_row(ui, false, t.pawnio_manage_label, &notes, 160.0, |ui| {
                if ui.add_enabled(!pawnio_busy, egui::Button::new(btn_label)).on_hover_text(tip).clicked() {
                    pawnio_click = Some(if show_uninstall {
                        pawnio_mgr::Action::Uninstall
                    } else {
                        pawnio_mgr::Action::Install
                    });
                }
            });
        });
        if set != (None, None) {
            self.send_settings(set.0, set.1);
        }
        if !cfg!(test) {
            match pawnio_click {
                Some(pawnio_mgr::Action::Install) => {
                    if let Some(mgr) = &mut self.pawnio_mgr {
                        mgr.start_install();
                    }
                }
                Some(pawnio_mgr::Action::Uninstall) => {
                    if live && self.daemon.is_some_and(|d| d.pawnio_enabled) {
                        self.send_settings(None, Some(false));
                        self.pending_pawnio_uninstall = Some(Instant::now());
                    } else if let Some(mgr) = &mut self.pawnio_mgr {
                        mgr.start_uninstall();
                    }
                }
                None => {}
            }
        }
        let mut export = false;
        let mut diag_click = false;
        let mut show_ids_flip = false;
        let diag_busy = self.diag_collect.is_some();
        let diag_done = self.diag_copied_until.is_some_and(|u| Instant::now() < u);
        theme::card(ui, t.sections[4], |ui| {
            let hint = diag::dir().map(|d| d.display().to_string()).unwrap_or_default();
            theme::setting_row(ui, true, t.log_export, &[(t.log_export_sub, dim), (&hint, dim)], 120.0, |ui| {
                export = ui.button(t.log_export_btn).clicked();
            });
            let mut notes = vec![(t.diag_copy_sub, dim)];
            if diag_done {
                notes.push((t.diag_copied, p.ok));
            }
            theme::setting_row(ui, false, t.diag_copy, &notes, 130.0, |ui| {
                diag_click = ui.add_enabled(!diag_busy, egui::Button::new(t.diag_copy_btn)).clicked();
            });
            theme::setting_row(ui, false, t.show_sensor_ids, &[(t.show_sensor_ids_sub, dim)], 42.0, |ui| {
                show_ids_flip = theme::toggle(ui, self.prefs.show_sensor_ids, "", true).clicked();
            });
        });
        if show_ids_flip {
            self.prefs.show_sensor_ids = !self.prefs.show_sensor_ids;
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if diag_click {
            self.start_diagnostics(ui.ctx());
        }
        if export && !cfg!(test) {
            match diag::export() {
                Ok(p) => {
                    update::exec("explorer.exe", Some(&format!("/select,\"{}\"", p.display())));
                }
                Err(e) => self.last_error = Some((t.log_export_failed)(&e)),
            }
        }
    }

    /// Connected: subscribe to every sensor for a couple of ticks (rates need two polls), then copy. Otherwise copy now.
    fn start_diagnostics(&mut self, ctx: &egui::Context) {
        if matches!(self.conn, Conn::Connected) && self.list_ok {
            let wait = Duration::from_millis(hwax_protocol::clamp_interval(self.prefs.interval_ms) * 2 + 500);
            self.diag_collect = Some(Instant::now() + wait);
            ctx.request_repaint_after(wait);
        } else {
            self.copy_diagnostics(ctx);
        }
    }

    pub(crate) fn copy_diagnostics(&mut self, ctx: &egui::Context) {
        self.diag_collect = None;
        let conn = match &self.conn {
            Conn::Connected if self.ticks.stale() => "connected, not responding".to_owned(),
            Conn::Connected => "connected".to_owned(),
            Conn::Connecting => "connecting".to_owned(),
            Conn::Retry { error, .. } => format!("not connected ({error})"),
        };
        let rows: Vec<_> =
            self.sensors.iter().filter(|s| !model::is_virtual_sensor(&s.d.id)).map(|s| (&s.d, s.stats.cur)).collect();
        let ports = self.devices.iter().map(|d| format!("Port {}: {}", d.id, d.port));
        let probe: Vec<String> = self.probe_report.iter().cloned().chain(ports).collect();
        let text = diag::diagnostics_text(&diag::windows_version(), &conn, self.version.as_deref(), self.kernel.as_ref(), &probe, &rows);
        ctx.copy_text(text);
        let shown = Duration::from_secs(4);
        self.diag_copied_until = Some(Instant::now() + shown);
        ctx.request_repaint_after(shown);
    }
}
