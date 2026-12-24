use super::*;

impl App {
    pub(crate) fn set_alert(&mut self, id: &str, is_crit: bool, text: &str) {
        let parsed = if text.trim().is_empty() {
            None
        } else if let Some(t) = model::parse_threshold(text) {
            Some(t)
        } else {
            self.last_error = Some(tr().bad_threshold.into());
            return;
        };
        let mut entry = self.prefs.alerts.get(id).copied().unwrap_or_default();
        if is_crit {
            entry.crit = parsed;
        } else {
            entry.warn = parsed;
        }
        if let Some(s) = entry.sanitized() {
            self.prefs.alerts.insert(id.to_owned(), s);
        } else {
            self.prefs.alerts.remove(id);
        }
        self.alert_state.remove(&alert_state_key(is_crit, id));
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    pub(crate) fn clear_alerts(&mut self, id: &str) {
        self.prefs.alerts.remove(id);
        self.alert_state.remove(&alert_state_key(false, id));
        self.alert_state.remove(&alert_state_key(true, id));
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    pub(crate) fn check_alert(&mut self, id: &str, i: usize, v: f64, now: Instant) {
        let Some(&thr) = self.prefs.alerts.get(id).filter(|_| self.prefs.notify_alerts && v.is_finite()) else {
            return;
        };
        let crit_fired = thr
            .crit
            .is_some_and(|c| self.alert_state.entry(alert_state_key(true, id)).or_default().update(v, c, now));
        let warn_fired = thr
            .warn
            .is_some_and(|w| self.alert_state.entry(alert_state_key(false, id)).or_default().update(v, w, now));
        if crit_fired {
            if let Some(c) = thr.crit {
                let s = &self.sensors[i];
                let (n, u) = model::format_parts(v, s.d.unit);
                let (t, _) = model::format_parts(c, s.d.unit);
                let msg =
                    (format!("HWAX: {} {n} {u}", self.display_name(i)), (tr().alert_crit_body)(&s.d.device, &t, u));
                self.balloons.push(msg);
            }
        } else if warn_fired && !thr.crit.is_some_and(|c| v >= c) {
            if let Some(w) = thr.warn {
                let s = &self.sensors[i];
                let (n, u) = model::format_parts(v, s.d.unit);
                let (t, _) = model::format_parts(w, s.d.unit);
                let msg = (format!("HWAX: {} {n} {u}", self.display_name(i)), (tr().balloon_body)(&s.d.device, &t, u));
                self.balloons.push(msg);
            }
        }
    }

    pub(crate) fn start_recording(&mut self) -> bool {
        match record::Recorder::start(self.sensors.iter().map(|s| &s.d)) {
            Ok(r) => {
                self.last_csv = None;
                self.rec = Some(r);
                true
            }
            Err(e) => {
                self.last_error = Some(e);
                false
            }
        }
    }

    pub(crate) fn stop_recording(&mut self) {
        self.auto_rec.reset();
        let Some(r) = self.rec.take() else { return };
        self.last_csv = Some(r.path.clone());
        if let Err(e) = r.finish() {
            self.last_error = Some((tr().rec_err)(&e.to_string()));
        }
    }

    /// Rows stop when the service does: without this the last ones would sit in memory.
    pub(crate) fn flush_recording(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.rec else { return };
        match r.flush_due(Instant::now()) {
            Ok(Some(left)) => ctx.request_repaint_after(left),
            Ok(None) => {}
            Err(e) => {
                self.last_error = Some((tr().rec_err)(&e.to_string()));
                self.stop_recording();
            }
        }
    }

    pub(crate) fn toggle_recording(&mut self) {
        if self.rec.is_some() {
            return self.stop_recording();
        }
        self.start_recording();
    }
}
