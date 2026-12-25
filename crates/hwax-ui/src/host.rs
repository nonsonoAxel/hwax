use super::*;

impl shell::App for App {
    fn logic(&mut self, ctx: &egui::Context, minimized: bool) {
        self.apply_theme(ctx);
        self.drain();
        if self.svc.poll() {
            self.reconnect_now();
        }
        self.pump_hw_refresh(ctx);
        if let Some(u) = &mut self.updater {
            u.poll();
        }
        if let Some((action, reboot)) = self.pawnio_mgr.as_mut().and_then(pawnio_mgr::PawnIoMgr::poll) {
            match action {
                pawnio_mgr::Action::Install => {
                    self.pawnio_installed = if cfg!(test) { true } else { pawnio_mgr::is_installed() };
                    if matches!(self.conn, Conn::Connected) && !reboot {
                        if self.daemon.is_some_and(|d| !d.pawnio_enabled) {
                            self.send_settings(None, Some(true));
                        } else {
                            self.request_refresh(Instant::now());
                        }
                    }
                }
                pawnio_mgr::Action::Uninstall => {
                    self.pawnio_installed = if cfg!(test) { false } else { pawnio_mgr::is_installed() };
                    if matches!(self.conn, Conn::Connected) {
                        self.request_refresh(Instant::now());
                    }
                }
            }
        }
        if let Some(since) = self.pending_pawnio_uninstall {
            let ready = self.daemon.is_some_and(|d| !d.pawnio_enabled)
                || !matches!(self.conn, Conn::Connected)
                || since.elapsed() >= Duration::from_secs(2);
            if ready {
                self.pending_pawnio_uninstall = None;
                if !cfg!(test) {
                    if let Some(mgr) = &mut self.pawnio_mgr {
                        mgr.start_uninstall();
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        match self.prefs_save_at.map(|at| at.saturating_duration_since(Instant::now())) {
            Some(Duration::ZERO) => self.flush_prefs(),
            // With no sensor updates nothing else would wake the window for it.
            Some(left) => ctx.request_repaint_after(left),
            None => {}
        }
        // Here and not in `ui`: the window may have been hidden while the sensors were being collected.
        if let Some(at) = self.diag_collect {
            match at.saturating_duration_since(Instant::now()) {
                Duration::ZERO => self.copy_diagnostics(ctx),
                left => ctx.request_repaint_after(left),
            }
        }
        self.flush_recording(ctx);
        self.sync_subscription(minimized);
        self.watch_ticks(ctx);
        if self.logged_error != self.last_error {
            if let Some(e) = &self.last_error {
                diag::write("ERROR", e);
            }
            self.logged_error.clone_from(&self.last_error);
        }
    }

    fn close_to_tray(&self) -> bool {
        self.prefs.close_to_tray
    }

    fn tray(&mut self) -> TrayState {
        self.tray_state()
    }

    fn compact(&self) -> Option<shell::CompactSpec> {
        self.compact.then(|| self.compact_spec())
    }

    fn on_toggle_widget(&mut self) {
        self.compact = !self.compact;
        self.settings_open = false;
        if !self.compact {
            self.widget_horiz_w = None;
            self.widget_horiz_sig.clear();
        }
    }

    fn on_widget_moved(&mut self, pos: [i32; 2]) {
        if self.prefs.widget_pos != Some(pos) {
            self.prefs.widget_pos = Some(pos);
            self.schedule_prefs_save();
        }
    }

    fn take_drag(&mut self) -> bool {
        std::mem::take(&mut self.drag_requested)
    }

    fn widget_pos(&self) -> Option<[i32; 2]> {
        self.prefs.widget_pos
    }

    fn on_toggle_click_through(&mut self) {
        self.toggle_click_through();
    }

    fn main_geometry(&self) -> (Option<[i32; 2]>, Option<[f64; 2]>) {
        (self.prefs.main_pos, self.prefs.main_size)
    }

    fn on_main_geometry(&mut self, pos: [i32; 2], size: [f64; 2]) {
        let size = model::sanitize_main_size(size).or(self.prefs.main_size);
        if self.prefs.main_pos != Some(pos) || self.prefs.main_size != size {
            self.prefs.main_pos = Some(pos);
            self.prefs.main_size = size;
            self.schedule_prefs_save();
        }
    }

    fn flush_prefs(&mut self) {
        if self.prefs_save_at.take().is_some() {
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
    }

    fn tray_menu(&self) -> tray::TrayMenu {
        let label = |i: usize| format!("{} — {}", self.sensors[i].d.device, self.display_name(i));
        let mut sensors: Vec<(String, String)> = self
            .prefs
            .favorites
            .iter()
            .filter_map(|id| self.index.get(id).map(|&i| (id.clone(), label(i))))
            .collect();
        // A non-favorite pick from Settings stays visible (and checked) here.
        if let Some((id, &i)) = self
            .prefs
            .tray_sensor
            .as_deref()
            .filter(|id| !self.prefs.favorites.contains(*id))
            .and_then(|id| self.index.get_key_value(id))
        {
            sensors.insert(0, (id.clone(), label(i)));
        }
        tray::TrayMenu {
            tray_sensor: self.prefs.tray_sensor.clone(),
            sensors,
            widget_shown: self.compact,
            widget_horizontal: self.prefs.widget_horizontal,
            widget_click_through: self.prefs.widget_click_through,
        }
    }

    fn on_tray_cmd(&mut self, cmd: tray::TrayCmd) {
        match cmd {
            tray::TrayCmd::TraySensor(v) if self.prefs.tray_sensor != v => {
                self.prefs.tray_sensor = v;
                self.refresh_tray();
            }
            tray::TrayCmd::WidgetHorizontal(h) if self.prefs.widget_horizontal != h => {
                self.prefs.widget_horizontal = h;
                self.widget_horiz_w = None;
                self.widget_horiz_sig.clear();
            }
            _ => return,
        }
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn on_resumed(&mut self) -> Option<Instant> {
        diag::write("INFO", "resumed from sleep");
        self.reconnect_now();
        self.ticks.resumed(Instant::now());
        // Drivers and the daemon's providers need a moment after resume before a re-probe is useful.
        self.hw_refresh.bump(Instant::now(), RESUME_REFRESH_DELAY, HW_REFRESH_MAX_WAIT);
        self.hw_refresh.due()
    }

    fn on_devices_changed(&mut self) -> Option<Instant> {
        self.hw_refresh.bump(Instant::now(), DEVICE_REFRESH_DEBOUNCE, HW_REFRESH_MAX_WAIT);
        self.hw_refresh.due()
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.compact {
            self.widget_ui(ui);
            if matches!(self.conn, Conn::Retry { .. }) {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            self.sync_subscription(false);
            self.watch_ticks(&ctx);
            return;
        }
        if self.editing.is_none() && !self.settings_open && ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.request_refresh(Instant::now());
        }
        let view = self.compute_view();
        egui::Panel::top("top").frame(egui::Frame::new().fill(pal().bg)).show(ui, |ui| {
            self.banner(ui);
            self.update_banner(ui);
            egui::Frame::new()
                .inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 8 })
                .show(ui, |ui| self.toolbar(ui));
        });
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(12, 6)))
            .show(ui, |ui| self.status_bar(ui));
        if !self.chart_sensors.is_empty() {
            egui::Panel::bottom("chart")
                .exact_size(CHART_PANEL_H)
                .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin { left: 8, right: 8, top: 4, bottom: 0 }))
                .show(ui, |ui| self.chart_panel(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(8, 0)))
            .show(ui, |ui| {
                if self.sensors.is_empty() && self.show_service_fix() {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() / 2.0 - 40.0).max(0.0));
                        ui.label(RichText::new(tr().connecting_daemon).color(pal().text_dim));
                        ui.add_space(8.0);
                        self.service_fix_ui(ui);
                    });
                } else if self.sensors.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(if matches!(self.conn, Conn::Connected) {
                                tr().waiting_list
                            } else {
                                tr().connecting_daemon
                            })
                            .color(pal().text_dim),
                        );
                    });
                } else {
                    self.table(ui, &view);
                }
            });
        if self.settings_open {
            self.settings_modal(&ctx);
        } else if self.changelog_open {
            self.changelog_modal(&ctx);
        }
        if self.rec.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(until) = self.refresh_cooldown_until {
            let now = Instant::now();
            if until > now {
                ctx.request_repaint_after(until - now);
            }
        }

        if matches!(self.conn, Conn::Retry { .. }) {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.compute_view();
        self.sync_subscription(false);
        self.watch_ticks(&ctx);
    }
}
