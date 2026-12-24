use super::*;

fn sensor_matches_pill(s: &Sensor, p: Pill) -> bool {
    if model::is_virtual_sensor(&s.d.id) {
        p == Pill::All
    } else {
        p.matches(s.d.category)
    }
}

impl App {
    pub(crate) fn refresh_virtual_labels(&mut self) {
        let t = tr();
        if let Some(tp) = self.total_power_idx {
            self.sensors[tp].d.device = t.system.into();
            self.sensors[tp].d.name = t.total_power.into();
        }
        if let Some(g) = self.groups.iter_mut().find(|g| g.cat.is_none()) {
            g.device = t.power.into();
        }
        self.refresh_search();
    }

    pub(crate) fn refresh_search(&mut self) {
        let t = tr();
        for s in &mut self.sensors {
            let gkey = if model::is_virtual_sensor(&s.d.id) {
                "Virtual|Power".to_owned()
            } else {
                format!("{:?}|{}", s.d.category, s.d.device)
            };
            let dk = device_key(&gkey);
            let loc = t.sensor_name(&s.d.id, &s.d.name);
            let mut ls: Vec<&str> = Vec::with_capacity(3);
            if let Some(l) = self.labels.get(&dk) {
                ls.push(l);
            }
            if let Some(l) = self.labels.get(&sensor_key(&s.d.id)) {
                ls.push(l);
            }
            if loc != s.d.name {
                ls.push(loc.as_ref());
            }
            s.search = model::search_key(&s.d, &ls);
        }
    }

    pub(crate) fn matches_pill(&self, s: &Sensor, p: Pill) -> bool {
        if p == Pill::Fav {
            self.prefs.favorites.contains(&s.d.id)
        } else {
            sensor_matches_pill(s, p)
        }
    }

    fn matches(&self, i: usize, q: &str) -> bool {
        let s = &self.sensors[i];
        if !self.show_hidden && self.prefs.hidden.contains(&s.d.id) {
            return false;
        }
        self.matches_pill(s, self.pill) && (q.is_empty() || s.search.contains(q))
    }

    /// Rows to draw; `visible` (= the subscription) excludes collapsed groups and series.
    pub(crate) fn compute_view(&mut self) -> Vec<Row> {
        let q = self.query.trim().to_lowercase();
        let mut view = Vec::new();
        let mut visible = Vec::new();
        for (g, grp) in self.groups.iter().enumerate() {
            let open = !self.collapsed.contains(&grp.key);
            let (mut rows, mut n) = (Vec::new(), 0);
            for (it, item) in grp.items.iter().enumerate() {
                match item {
                    Item::One(i) if self.matches(*i, &q) => {
                        n += 1;
                        if open {
                            rows.push(Row::Sensor { g, it, i: *i, depth: 0 });
                            visible.push(*i);
                        }
                    }
                    Item::One(_) => {}
                    Item::Series { key, sensors, .. } => {
                        let m: Vec<usize> = sensors.iter().copied().filter(|&i| self.matches(i, &q)).collect();
                        if m.is_empty() {
                            continue;
                        }
                        n += m.len();
                        let s_open = !q.is_empty() || self.open_series.contains(key);
                        if open {
                            rows.push(Row::Series { g, it, n: m.len(), open: s_open });
                            if s_open {
                                rows.extend(m.iter().map(|&i| Row::Sensor { g, it, i, depth: 1 }));
                                visible.extend(m);
                            }
                        }
                    }
                }
            }
            if n > 0 {
                view.push(Row::Group { g, n, open });
                view.extend(rows);
            }
        }
        self.visible_mask.iter_mut().for_each(|m| *m = false);
        for &i in &visible {
            self.visible_mask[i] = true;
        }
        self.visible = visible;
        if self.sparkline {
            let mask = &self.visible_mask;
            self.history.retain(|&i, _| mask[i]);
        }
        view
    }

    /// Visible sensors (widget list in compact mode, none when minimized) plus what background features need:
    /// every sensor while recording, else the alert sensors (if notifications are on), auto-record GPU load sensors,
    /// and the tray-icon sensor. Virtual sensors expand to their real components and are never sent to the daemon.
    pub(crate) fn sync_subscription(&mut self, minimized: bool) {
        if !matches!(self.conn, Conn::Connected) || !self.list_ok {
            return;
        }
        let mut want = if minimized {
            Vec::new()
        } else if self.compact {
            self.widget_indices()
        } else {
            self.visible.clone()
        };
        let mut extra: Vec<usize> = if self.rec.is_some() || self.diag_collect.is_some() {
            (0..self.sensors.len()).collect()
        } else if self.prefs.notify_alerts {
            self.prefs.alerts.keys().filter_map(|k| self.index.get(k).copied()).collect()
        } else {
            Vec::new()
        };
        if self.prefs.auto_record {
            extra.extend(&self.gpu_load_sensors);
        }
        if !minimized {
            extra.extend(self.chart_sensors.iter().filter_map(|id| self.index.get(id).copied()));
        }
        extra.extend(self.tray_idx);
        let mut have = vec![false; self.sensors.len()];
        want.iter().for_each(|&i| have[i] = true);
        want.extend(extra.into_iter().filter(|&i| !std::mem::replace(&mut have[i], true)));
        if let Some(tp) = self.total_power_idx {
            if have[tp] {
                for &ci in &self.power_components {
                    if !std::mem::replace(&mut have[ci], true) {
                        want.push(ci);
                    }
                }
            }
        }
        want.retain(|&i| !model::is_virtual_sensor(&self.sensors[i].d.id));
        let interval_ms = hwax_protocol::clamp_interval(self.prefs.interval_ms);
        let same = self.sent_interval_ms == Some(interval_ms)
            && self
                .sent
                .as_ref()
                .is_some_and(|s| s.len() == want.len() && s.iter().zip(&want).all(|(id, &i)| *id == self.sensors[i].d.id));
        if same {
            return;
        }
        let any = !want.is_empty();
        let sensors: Vec<SensorId> = want.iter().map(|&i| self.sensors[i].d.id.clone()).collect();
        let msg = ClientMessage::Subscribe { interval_ms, sensors: sensors.clone() };
        if self.tx.send(msg).is_ok() {
            self.sent = Some(sensors);
            self.sent_interval_ms = Some(interval_ms);
            self.ticks.subscribed(Instant::now(), any);
        }
    }
}
