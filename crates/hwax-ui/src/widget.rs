use super::*;

const WIDGET_W: f64 = 256.0;

const WIDGET_ROW_H: f32 = 24.0;

pub(crate) const WIDGET_HORIZ_H: f64 = 34.0;

/// Width estimate per tag character (semibold 9.5 px caps) for the first horizontal-widget frame.
const WIDGET_TAG_CHAR_W: f64 = 6.5;

fn horiz_sensor_width(unit: SensorUnit) -> f64 {
    match unit {
        SensorUnit::Percent => 66.0,
        SensorUnit::Celsius | SensorUnit::Watt => 68.0,
        SensorUnit::Hour => 70.0,
        SensorUnit::Volt | SensorUnit::Gigabyte => 72.0,
        SensorUnit::Mhz | SensorUnit::Rpm | SensorUnit::Megabyte => 78.0,
        SensorUnit::Kbps => 80.0,
        SensorUnit::Mbps => 88.0,
        SensorUnit::Count => 48.0,
    }
}

impl App {
    fn default_widget_indices(&self) -> Vec<usize> {
        let cpu = ["cpu.0.temp.package", "cpu.0.temp.tctl"].iter().find_map(|id| self.index.get(*id).copied()).or_else(
            || self.sensors.iter().position(|s| s.d.category == SensorCategory::Cpu && s.d.unit == SensorUnit::Celsius),
        );
        let gpu = ["gpu.0.temp.core", "gpu.0.temp.gpu", "gpu.0.temp.edge"]
            .iter()
            .find_map(|id| self.index.get(*id).copied())
            .or_else(|| {
                self.sensors.iter().position(|s| s.d.category == SensorCategory::Gpu && s.d.unit == SensorUnit::Celsius)
            });
        [cpu, gpu].into_iter().flatten().collect()
    }

    pub(crate) fn widget_indices(&self) -> Vec<usize> {
        match &self.prefs.widget_sensors {
            Some(ids) => {
                ids.iter().filter_map(|id| self.index.get(id).copied()).take(model::MAX_WIDGET_SENSORS).collect()
            }
            None => self.default_widget_indices(),
        }
    }

    pub(crate) fn toggle_widget_sensor(&mut self, id: &str) {
        if self.prefs.widget_sensors.is_none() {
            let defaults = self.default_widget_indices().into_iter().map(|i| self.sensors[i].d.id.clone()).collect();
            self.prefs.widget_sensors = Some(defaults);
        }
        let list = self.prefs.widget_sensors.as_mut().unwrap();
        if let Some(pos) = list.iter().position(|x| x == id) {
            list.remove(pos);
        } else if list.len() < model::MAX_WIDGET_SENSORS {
            list.push(id.to_owned());
        }
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    pub(crate) fn compact_spec(&self) -> shell::CompactSpec {
        let ids = self.widget_indices();
        let size = if self.prefs.widget_horizontal {
            let est = if ids.is_empty() {
                180.0
            } else {
                let tags = |i: usize| {
                    if self.prefs.widget_labels {
                        self.widget_tag(i).chars().count() as f64 * WIDGET_TAG_CHAR_W + 4.0
                    } else {
                        0.0
                    }
                };
                (106.0 + ids.iter().map(|&i| horiz_sensor_width(self.sensors[i].d.unit) + tags(i)).sum::<f64>())
                    .clamp(160.0, 960.0)
            };
            let w = self.widget_horiz_w.filter(|_| self.widget_horiz_sig == ids).unwrap_or(est).clamp(160.0, 960.0);
            [w, WIDGET_HORIZ_H]
        } else {
            [WIDGET_W, 44.0 + ids.len().max(1) as f64 * (f64::from(WIDGET_ROW_H) + 2.0)]
        };
        shell::CompactSpec {
            size,
            pos: self.prefs.widget_pos,
            alpha: self.prefs.widget_alpha.clamp(140, 255),
            click_through: self.prefs.widget_click_through,
        }
    }

    /// Short tag for sensor `i` in the horizontal widget (short rename, else derived from its id).
    pub(crate) fn widget_tag(&self, i: usize) -> &str {
        let s = &self.sensors[i];
        model::widget_tag(&s.d.id, s.d.category, self.labels.get(&sensor_key(&s.d.id)))
    }

    pub(crate) fn toggle_click_through(&mut self) {
        self.prefs.widget_click_through = !self.prefs.widget_click_through;
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    pub(crate) fn widget_ui(&mut self, ui: &mut Ui) {
        let p = &theme::DARK;
        let t = tr();
        let horiz = self.prefs.widget_horizontal;
        let margin = if horiz { Margin::symmetric(8, 4) } else { Margin::symmetric(10, 8) };
        let frame = egui::Frame::new().fill(p.bg).stroke(egui::Stroke::new(1.0, p.line)).inner_margin(margin);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
            ui.spacing_mut().interact_size.y = 18.0;
            let mut close_rect = Rect::NOTHING;
            let mut layout_rect = Rect::NOTHING;
            let mut flip_layout = false;
            let dot_col = match self.conn {
                Conn::Connected if self.ticks.stale() => p.bad,
                Conn::Connected => p.ok,
                Conn::Connecting => p.text_faint,
                Conn::Retry { .. } => p.bad,
            };
            let ids = self.widget_indices();
            if horiz {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ui.available_height().max(22.0)),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let (dr, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 3.0, dot_col);
                        ui.label(RichText::new("HWAX").font(semibold(11.0)).color(p.text_dim));
                        ui.add_space(4.0);
                        for (idx_pos, i) in ids.iter().enumerate() {
                            let s = &self.sensors[*i];
                            let st = s.stats.cur.map_or(model::ValueStatus::Neutral, |v| {
                                model::value_status(&s.d, v, self.prefs.alerts.get(&s.d.id).copied())
                            });
                            let icon_col = match st {
                                model::ValueStatus::Bad => p.bad,
                                model::ValueStatus::Warn => p.warn,
                                _ => theme::icon_color(p, s.icon),
                            };
                            theme::sensor_icon(ui, s.icon, icon_col);
                            if self.prefs.widget_labels {
                                ui.label(RichText::new(self.widget_tag(*i)).font(semibold(9.5)).color(p.text_dim));
                            }
                            if let Some(v) = s.stats.cur {
                                let (num, u) = model::format_parts(v, s.d.unit);
                                let col = theme::status_color(p, st);
                                ui.label(RichText::new(num).font(semibold(12.5)).color(col))
                                    .on_hover_text(self.display_name(*i).as_ref());
                                if !u.is_empty() {
                                    ui.label(RichText::new(u).size(10.5).color(p.text_faint));
                                }
                            } else {
                                ui.label(RichText::new("—").size(12.0).color(p.text_faint))
                                    .on_hover_text(self.display_name(*i).as_ref());
                            }
                            if idx_pos + 1 < ids.len() {
                                ui.add_space(8.0);
                            }
                        }
                        let content_w = f64::from((ui.cursor().left() - ui.max_rect().left()).max(0.0));
                        let needed = (content_w + 8.0 + 40.0 + 18.0).clamp(160.0, 960.0);
                        if self.widget_horiz_sig != ids {
                            self.widget_horiz_sig = ids.clone();
                            self.widget_horiz_w = Some((needed + 2.0).ceil().clamp(160.0, 960.0));
                        } else if let Some(cur) = self.widget_horiz_w {
                            if needed > cur {
                                self.widget_horiz_w = Some((needed + 2.0).ceil().clamp(160.0, 960.0));
                            } else if cur - needed > 12.0 {
                                self.widget_horiz_w = Some((needed + 4.0).ceil().clamp(160.0, 960.0));
                            }
                        } else {
                            self.widget_horiz_w = Some((needed + 2.0).ceil().clamp(160.0, 960.0));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                            close_rect = rect;
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, CornerRadius::same(4), p.surface_hi);
                            }
                            let c = rect.center();
                            let col = if resp.hovered() { p.text } else { p.text_dim };
                            ui.painter()
                                .line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], egui::Stroke::new(1.4, col));
                            ui.painter()
                                .line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], egui::Stroke::new(1.4, col));
                            if resp.on_hover_text(t.widget_restore).clicked() {
                                self.compact = false;
                                self.widget_horiz_w = None;
                                self.widget_horiz_sig.clear();
                            }
                            let lresp = theme::layout_button(ui, horiz);
                            layout_rect = lresp.rect;
                            if lresp.on_hover_text(t.widget_vertical).clicked() {
                                flip_layout = true;
                            }
                        });
                    },
                );
            } else {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 20.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (dr, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
                    ui.painter().circle_filled(dr.center(), 3.0, dot_col);
                    ui.label(RichText::new("HWAX").font(semibold(11.0)).color(p.text_dim));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                        close_rect = rect;
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), p.surface_hi);
                        }
                        let c = rect.center();
                        let col = if resp.hovered() { p.text } else { p.text_dim };
                        ui.painter()
                            .line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], egui::Stroke::new(1.4, col));
                        ui.painter()
                            .line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], egui::Stroke::new(1.4, col));
                        if resp.on_hover_text(t.widget_restore).clicked() {
                            self.compact = false;
                            self.widget_horiz_w = None;
                            self.widget_horiz_sig.clear();
                        }
                        let lresp = theme::layout_button(ui, horiz);
                        layout_rect = lresp.rect;
                        if lresp.on_hover_text(t.widget_horizontal).clicked() {
                            flip_layout = true;
                        }
                    });
                });
                ui.add_space(2.0);
                if ids.is_empty() {
                    let msg = if !matches!(self.conn, Conn::Connected) { t.connecting } else { t.widget_empty };
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), WIDGET_ROW_H),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(RichText::new(msg).size(11.5).color(p.text_dim));
                        },
                    );
                } else {
                    for i in ids {
                        let s = &self.sensors[i];
                        let name = self.display_name(i);
                        let st = s.stats.cur.map_or(model::ValueStatus::Neutral, |v| {
                            model::value_status(&s.d, v, self.prefs.alerts.get(&s.d.id).copied())
                        });
                        let icon_col = match st {
                            model::ValueStatus::Bad => p.bad,
                            model::ValueStatus::Warn => p.warn,
                            _ => theme::icon_color(p, s.icon),
                        };
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), WIDGET_ROW_H),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if let Some(v) = s.stats.cur {
                                    let (num, u) = model::format_parts(v, s.d.unit);
                                    let col = theme::status_color(p, st);
                                    ui.label(RichText::new(u).size(11.0).color(p.text_faint));
                                    ui.label(RichText::new(num).font(semibold(13.5)).color(col));
                                } else {
                                    ui.label(RichText::new("—").size(13.0).color(p.text_faint));
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    theme::sensor_icon(ui, s.icon, icon_col);
                                    ui.add(
                                        egui::Label::new(RichText::new(name.as_ref()).size(12.5).color(p.text_soft))
                                            .truncate(),
                                    );
                                });
                            },
                        );
                    }
                }
            }
            if flip_layout {
                self.prefs.widget_horizontal = !self.prefs.widget_horizontal;
                self.widget_horiz_w = None;
                self.widget_horiz_sig.clear();
                self.schedule_prefs_save();
            }
            let over_btn = ui.input(|i| {
                i.pointer.latest_pos().is_some_and(|pos| close_rect.contains(pos) || layout_rect.contains(pos))
            });
            if !over_btn {
                if ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary)) {
                    self.compact = false;
                    self.widget_horiz_w = None;
                    self.widget_horiz_sig.clear();
                } else if ui.input(|i| i.pointer.primary_down() && i.pointer.is_decidedly_dragging()) {
                    self.drag_requested = true;
                }
            }
        });
    }
}
