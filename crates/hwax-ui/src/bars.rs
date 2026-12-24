use super::*;

impl App {
    /// After a failed connection attempt, and while a repair is running or its outcome is pending a reconnect.
    pub(crate) fn show_service_fix(&self) -> bool {
        match self.conn {
            Conn::Connected => false,
            Conn::Retry { .. } => true,
            Conn::Connecting => *self.svc.op() != svc::RepairOp::Idle,
        }
    }

    /// "Start / repair service" button and its outcome, shown while the daemon is unreachable.
    pub(crate) fn service_fix_ui(&mut self, ui: &mut Ui) {
        let t = tr();
        let busy = *self.svc.op() == svc::RepairOp::Busy;
        if ui.add_enabled(!busy, egui::Button::new(t.svc_fix_btn)).on_hover_text(t.svc_fix_tip).clicked() {
            self.svc.start();
        }
        let (text, col) = match self.svc.op() {
            svc::RepairOp::Idle => return,
            svc::RepairOp::Busy => (Cow::Borrowed(t.svc_fix_busy), pal().text_dim),
            svc::RepairOp::Done(svc::Fix::Start) => (Cow::Borrowed(t.svc_started), pal().ok),
            svc::RepairOp::Done(svc::Fix::Install) => (Cow::Borrowed(t.svc_installed), pal().ok),
            svc::RepairOp::Done(svc::Fix::None) => (Cow::Borrowed(t.svc_running), pal().text_dim),
            svc::RepairOp::Failed(e) => (Cow::Owned((t.svc_failed)(e)), pal().bad),
        };
        ui.add(egui::Label::new(RichText::new(text.as_ref()).size(12.0).color(col)).truncate());
    }

    pub(crate) fn banner(&mut self, ui: &mut Ui) {
        if self.usermode_banner_dismissed {
            return;
        }
        let Some(KernelStatus::FallbackUserMode { reason, hidden_sensors }) = &self.kernel else { return };
        let mut dismiss = false;
        egui::Frame::new().fill(pal().banner_bg).inner_margin(Margin::symmetric(14, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    dismiss = theme::close_button(ui).on_hover_text(tr().dismiss_banner).clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            theme::warn_icon(ui, pal().warn);
                            ui.label(RichText::new(tr().usermode).font(semibold(13.0)).color(pal().banner_title))
                                .on_hover_text(tr().reason(reason));
                            ui.label(
                                RichText::new((tr().hidden_sensors)(
                                    &hidden_sensors.iter().map(|s| tr().hidden(s)).collect::<Vec<_>>().join(", "),
                                ))
                                .size(13.0)
                                .color(pal().banner_text),
                            )
                            .on_hover_text(tr().reason(reason));
                        });
                    });
                });
            });
        });
        if dismiss {
            self.usermode_banner_dismissed = true;
        }
    }

    pub(crate) fn update_banner(&mut self, ui: &mut Ui) {
        let Some(u) = self.updater.as_mut().filter(|_| self.prefs.check_updates) else { return };
        let Some((version, url, can_install)) =
            u.latest.as_ref().map(|r| (r.version.clone(), r.url.clone(), r.asset.is_some()))
        else {
            return;
        };
        let (mut install, t) = (false, tr());
        egui::Frame::new().fill(pal().banner_bg).inner_margin(Margin::symmetric(14, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let text = |t: String| RichText::new(t).size(13.0).color(pal().banner_text);
                ui.label(text((t.update_available)(&version)));
                match &u.install {
                    update::Install::Busy(p) => {
                        ui.label(text(match p {
                            Some(p) if *p < 100 => (t.dl_pct)(*p),
                            Some(_) => t.dl_verify.into(),
                            None => t.dl_busy.into(),
                        }));
                    }
                    st => {
                        if let update::Install::Failed(e) = st {
                            ui.label(RichText::new((t.update_failed)(e)).size(13.0).color(pal().bad));
                        }
                        if can_install && ui.button(t.install).on_hover_text(t.install_tip).clicked() {
                            install = true;
                        }
                        if ui.button(t.download).clicked() {
                            update::open(&url);
                        }
                    }
                }
            });
        });
        if install {
            u.install();
        }
    }

    fn search_box(&mut self, ui: &mut Ui, width: f32) {
        let edit = egui::TextEdit::singleline(&mut self.query)
            .hint_text(tr().search_hint)
            .desired_width(width)
            .char_limit(MAX_QUERY_CHARS)
            .margin(Margin { left: 28, right: 8, top: 5, bottom: 5 });
        let r = ui.add(edit);
        theme::search_icon(
            ui,
            r.rect.left_center() + vec2(14.0, -1.5),
            if r.has_focus() { pal().text } else { pal().text_faint },
        );
    }

    pub(crate) fn toolbar(&mut self, ui: &mut Ui) {
        let q = self.query.trim().to_lowercase();
        let counts: Vec<usize> = Pill::ALL
            .iter()
            .map(|&p| {
                self.sensors
                    .iter()
                    .filter(|s| {
                        (self.show_hidden || !self.prefs.hidden.contains(&s.d.id))
                            && self.matches_pill(s, p)
                            && (q.is_empty() || s.search.contains(&q))
                    })
                    .count()
            })
            .collect();
        let avail = ui.available_width();
        let one_row = self.pills_w + SEARCH_MIN_W + 16.0 <= avail;
        if one_row {
            ui.allocate_ui_with_layout(vec2(avail, TOOL_H), Layout::left_to_right(Align::Center), |ui| {
                ui.set_height(TOOL_H);
                self.pills_w = self.pills(ui, &counts);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let sw = (ui.available_width() - 8.0).clamp(SEARCH_MIN_W, SEARCH_MAX_W);
                    self.search_box(ui, sw);
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                self.pills_w = self.pills(ui, &counts);
            });
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(vec2(avail, TOOL_H), Layout::left_to_right(Align::Center), |ui| {
                ui.set_height(TOOL_H);
                self.search_box(ui, avail.clamp(140.0, 420.0));
            });
        }
    }

    /// Draws the category pills; returns their total width laid out on one line.
    fn pills(&mut self, ui: &mut Ui, counts: &[usize]) -> f32 {
        ui.spacing_mut().item_spacing.x = 6.0;
        let show_fav = !self.prefs.favorites.is_empty() || self.pill == Pill::Fav;
        let show_bat =
            self.sensors.iter().any(|s| s.d.category == SensorCategory::Battery) || self.pill == Pill::Battery;
        let mut w = -6.0;
        for (p, &n) in Pill::ALL.into_iter().zip(counts) {
            if (p == Pill::Fav && !show_fav) || (p == Pill::Battery && !show_bat) {
                continue;
            }
            let r = theme::pill(ui, p.label(), n, self.pill == p, accent(p.category()));
            w += r.rect.width() + 6.0;
            if r.clicked() {
                self.pill = p;
            }
        }
        w
    }

    pub(crate) fn status_bar(&mut self, ui: &mut Ui) {
        let t = tr();
        let avail = ui.available_width();
        let top = ui.max_rect().top() - 6.0;
        let x0 = ui.max_rect().left() - 12.0;
        let x1 = ui.max_rect().right() + 12.0;
        ui.painter().hline(x0..=x1, top + 0.5, egui::Stroke::new(1.0, pal().line));
        ui.allocate_ui_with_layout(vec2(avail, TOOL_H), Layout::right_to_left(Align::Center), |ui| {
            if theme::gear_button(ui, self.settings_open).on_hover_text(t.settings).clicked() {
                let opening = !self.settings_open;
                self.settings_open = opening;
                if opening && !cfg!(test) {
                    self.pawnio_installed = pawnio_mgr::is_installed();
                }
            }
            if theme::widget_button(ui, self.compact).on_hover_text(t.widget_tip).clicked() {
                self.compact = !self.compact;
                self.settings_open = false;
                if !self.compact {
                    self.widget_horiz_w = None;
                    self.widget_horiz_sig.clear();
                }
            }
            let now = Instant::now();
            let can_refresh = self.can_refresh(now);
            let r_tip = if can_refresh { t.refresh_tip } else { t.refresh_busy };
            if theme::refresh_button(ui, can_refresh).on_hover_text(r_tip).clicked() {
                self.request_refresh(now);
            }
            let n_hidden = self.prefs.hidden.len();
            let h_tip = match (self.show_hidden, n_hidden > 0) {
                (true, true) => (t.hide_hidden_n)(n_hidden),
                (true, false) => t.hide_hidden.into(),
                (false, true) => (t.show_hidden_n)(n_hidden),
                (false, false) => t.show_hidden.into(),
            };
            if theme::hidden_button(ui, self.show_hidden, n_hidden).on_hover_text(h_tip).clicked() {
                self.show_hidden = !self.show_hidden;
            }
            let rec_label = match &self.rec {
                Some(r) => RichText::new(format!("{}  {}", t.rec_stop, hms(r.since.elapsed().as_secs())))
                    .color(pal().bad),
                None => RichText::new(t.rec_start),
            };
            let can_rec = self.rec.is_some() || (self.list_ok && !self.sensors.is_empty());
            if ui.add_enabled(can_rec, egui::Button::new(rec_label)).on_hover_text(t.rec_tip).clicked() {
                self.toggle_recording();
            }
            if let Some(p) = self.last_csv.as_ref().filter(|_| self.rec.is_none()) {
                if ui.button(t.open_folder).on_hover_text(p.display().to_string()).clicked() {
                    update::exec("explorer.exe", Some(&format!("/select,\"{}\"", p.display())));
                }
            }
            if ui.button(t.reset).on_hover_text(t.reset_tip).clicked() {
                self.sensors.iter_mut().for_each(|s| s.stats.reset());
            }
            ui.add_space(4.0);
            if theme::switch(ui, &mut self.sparkline, "Sparkline").changed() && !self.sparkline {
                self.history = HashMap::new();
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let small = |t: String| RichText::new(t).size(12.0).color(pal().text_dim);
                match &self.conn {
                    Conn::Connecting => {
                        theme::dot(ui, pal().text_faint);
                        ui.label(small(t.connecting.into()));
                    }
                    Conn::Connected if self.ticks.stale() => {
                        theme::dot(ui, pal().bad);
                        ui.label(small(t.not_responding.into()));
                    }
                    Conn::Connected => {
                        theme::dot(ui, pal().ok);
                        ui.label(small(t.connected.into())).on_hover_text(net::ws_url());
                    }
                    Conn::Retry { at, error } => {
                        let secs = at.saturating_duration_since(Instant::now()).as_secs_f32().ceil();
                        theme::dot(ui, pal().bad);
                        ui.label(small((t.retry)(secs as u64))).on_hover_text(error);
                    }
                }
                if !self.sensors.is_empty() && self.show_service_fix() {
                    self.service_fix_ui(ui);
                }
                if avail >= 820.0 {
                    if let Some(v) = &self.version {
                        ui.label(small(format!("· daemon v{v}")));
                    }
                }
                if avail >= 700.0 {
                    let subscribed = self.sent.as_ref().map_or(0, Vec::len);
                    ui.label(small((t.sensors_read)(self.sensors.len(), subscribed))).on_hover_text(t.read_tip);
                }
                if n_hidden > 0 {
                    let col = if self.show_hidden { accent(Some(SensorCategory::Cpu)) } else { pal().text_faint };
                    let resp = ui
                        .add(
                            egui::Label::new(RichText::new((t.hidden_count)(n_hidden)).size(12.0).color(col))
                                .sense(Sense::click()),
                        )
                        .on_hover_text(t.show_hidden);
                    if resp.clicked() {
                        self.show_hidden = !self.show_hidden;
                    }
                }
                if let Some(e) = &self.last_error {
                    ui.add(egui::Label::new(RichText::new(e).size(12.0).color(pal().bad)).truncate())
                        .on_hover_text(e);
                }
            });
        });
    }
}
