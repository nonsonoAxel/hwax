use super::*;

pub(crate) fn sparkline(ui: &mut Ui, i: usize, buf: Option<&VecDeque<f64>>, color: Color32) {
    let Some(buf) = buf.filter(|b| !b.is_empty()) else { return };
    let pts: PlotPoints = buf.iter().enumerate().map(|(x, &y)| [x as f64, y]).collect();
    Plot::new(("spark", i))
        .height(ROW_H - 6.0)
        .width(ui.available_width() - 8.0)
        .show_axes(false)
        .show_grid(false)
        .show_background(false)
        .show_x(false)
        .show_y(false)
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
        .include_x(0.0)
        .include_x((HISTORY_LEN - 1) as f64)
        .show(ui, |p| p.line(Line::new("", pts).width(1.5).color(color)));
}

impl App {
    pub(crate) fn toggle_chart_sensor(&mut self, id: &str) {
        if let Some(pos) = self.chart_sensors.iter().position(|x| x == id) {
            self.chart_sensors.remove(pos);
            self.chart_history.remove(id);
        } else if self.chart_sensors.len() < MAX_CHART_SENSORS {
            self.chart_sensors.push(id.to_owned());
        }
    }

    pub(crate) fn chart_panel(&mut self, ui: &mut Ui) {
        let (p, t) = (pal(), tr());
        let colors = [p.accents[0], p.accents[1], p.accents[2], p.accents[3]];
        let mut remove_id: Option<String> = None;
        let mut close_all = false;
        egui::Frame::new()
            .fill(p.surface)
            .stroke(egui::Stroke::new(1.0, p.line))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_height(CHART_PANEL_H - 16.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new(t.chart_title).font(semibold(13.0)).color(p.text));
                    for (ci, id) in self.chart_sensors.iter().enumerate() {
                        let col = colors[ci % colors.len()];
                        let Some(&idx) = self.index.get(id) else { continue };
                        let s = &self.sensors[idx];
                        let name = self.display_name(idx);
                        let fmt = |v: Option<f64>| {
                            v.map_or_else(
                                || "—".to_owned(),
                                |val| {
                                    let (n, u) = model::format_parts(val, s.d.unit);
                                    if u.is_empty() { n } else { format!("{n}{u}") }
                                },
                            )
                        };
                        let stats_txt = format!(
                            "{} · min {} · max {} · avg {}",
                            fmt(s.stats.cur),
                            fmt(s.stats.min()),
                            fmt(s.stats.max()),
                            fmt(s.stats.avg())
                        );
                        egui::Frame::new()
                            .fill(p.bg)
                            .stroke(egui::Stroke::new(1.0, col.gamma_multiply(0.5)))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                theme::dot(ui, col);
                                ui.label(RichText::new(name.as_ref()).font(semibold(11.5)).color(p.text))
                                    .on_hover_text(stats_txt.clone());
                                ui.label(RichText::new(stats_txt).size(11.0).color(p.text_dim));
                                let (xr, xresp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
                                let xc = xr.center();
                                let xcol = if xresp.hovered() { p.text } else { p.text_faint };
                                ui.painter()
                                    .line_segment([xc + vec2(-3.0, -3.0), xc + vec2(3.0, 3.0)], egui::Stroke::new(1.3, xcol));
                                ui.painter()
                                    .line_segment([xc + vec2(-3.0, 3.0), xc + vec2(3.0, -3.0)], egui::Stroke::new(1.3, xcol));
                                if xresp.on_hover_text(t.chart_remove).clicked() {
                                    remove_id = Some(id.clone());
                                }
                            });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close_all = theme::close_button(ui).on_hover_text(t.chart_close).clicked();
                    });
                });
                ui.add_space(4.0);
                let plot_h = (ui.available_height()).max(60.0);
                Plot::new("multi_chart")
                    .height(plot_h)
                    .show_background(false)
                    .allow_drag(false)
                    .allow_zoom(false)
                    .allow_scroll(false)
                    .allow_boxed_zoom(false)
                    .allow_double_click_reset(false)
                    .show(ui, |plot_ui| {
                        for (ci, id) in self.chart_sensors.iter().enumerate() {
                            let col = colors[ci % colors.len()];
                            if let Some(buf) = self.chart_history.get(id) {
                                let pts: PlotPoints = buf.iter().map(|&(tx, vy)| [tx, vy]).collect();
                                let label = self.index.get(id).map_or(Cow::Borrowed(id.as_str()), |&idx| self.display_name(idx));
                                plot_ui.line(Line::new(label.as_ref(), pts).width(1.8).color(col));
                            }
                            if let Some(thr) = self.prefs.alerts.get(id) {
                                if let Some(w) = thr.warn.filter(|v| v.is_finite()) {
                                    plot_ui.hline(
                                        HLine::new("", w)
                                            .color(p.warn.gamma_multiply(0.8))
                                            .style(LineStyle::dashed_dense())
                                            .width(1.2),
                                    );
                                }
                                if let Some(c) = thr.crit.filter(|v| v.is_finite()) {
                                    plot_ui.hline(
                                        HLine::new("", c)
                                            .color(p.bad.gamma_multiply(0.8))
                                            .style(LineStyle::dashed_dense())
                                            .width(1.2),
                                    );
                                }
                            }
                        }
                    });
            });
        if close_all {
            self.chart_sensors.clear();
            self.chart_history.clear();
        } else if let Some(id) = remove_id {
            self.toggle_chart_sensor(&id);
        }
    }
}
