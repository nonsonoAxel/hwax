use super::*;

pub(crate) const UNIT_W: f32 = 34.0;

const VAL_W: f32 = 104.0;

pub(crate) fn order_menu(ui: &mut Ui, m: OrderMenu<'_>, acts: &mut Vec<LabelAction>) {
    if m.up.is_none() && m.down.is_none() && !m.reset_group && m.reset_items.is_none() {
        return;
    }
    let t = tr();
    ui.separator();
    if let Some(a) = m.up {
        if ui.button(t.move_up).clicked() {
            acts.push(a);
            ui.close();
        }
    }
    if let Some(a) = m.down {
        if ui.button(t.move_down).clicked() {
            acts.push(a);
            ui.close();
        }
    }
    if m.reset_group && ui.button(t.reset_group_order).clicked() {
        acts.push(LabelAction::ResetGroupOrder);
        ui.close();
    }
    if let Some(gk) = m.reset_items {
        if ui.button(t.reset_sensor_order).clicked() {
            acts.push(LabelAction::ResetItemOrder(gk.to_owned()));
            ui.close();
        }
    }
}

pub(crate) fn paint_row_fx(ui: &Ui, rect: Rect, color: Color32, is_drag_src: bool, flash_t: f32) {
    let p = ui.painter();
    if is_drag_src {
        p.rect_filled(rect, 0.0, color.gamma_multiply(0.10));
        let border = egui::Stroke::new(1.0, color.gamma_multiply(0.45));
        p.hline(rect.x_range(), rect.top() + 0.5, border);
        p.hline(rect.x_range(), rect.bottom() - 0.5, border);
    } else if flash_t > 0.0 {
        p.rect_filled(rect, 0.0, color.gamma_multiply(0.22 * flash_t));
    }
}

pub(crate) fn show_row_tooltip(ui: &mut Ui, original: &str, id: Option<&str>, port: &str, renamed: bool, show_id: bool) {
    let t = tr();
    ui.set_max_width(320.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    let display = id.map_or(Cow::Borrowed(original), |id| t.sensor_name(id, original));
    let title = if renamed { (t.original_name)(display.as_ref()) } else { display.into_owned() };
    ui.label(RichText::new(title).font(semibold(12.5)).color(pal().text));
    if let Some(id) = id {
        if let Some(desc) = t.sensor_desc(id, original) {
            ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(pal().text_soft)).wrap());
        }
        if show_id {
            ui.label(RichText::new(id).font(FontId::monospace(11.0)).color(pal().text_faint));
        }
        ui.label(RichText::new(t.hint_sensor).size(11.0).color(pal().text_faint));
    } else {
        if !port.is_empty() {
            ui.label(RichText::new((t.port)(port)).size(12.0).color(pal().text_soft));
        }
        ui.label(RichText::new(t.hint_group).size(11.0).color(pal().text_faint));
    }
}

/// `sensor` is `Some` for sensor rows (alert + fav/hide/chart/widget actions); devices have none.
pub(crate) fn label_menu(
    ui: &mut Ui,
    key: &str,
    current: &str,
    original: &str,
    renamed: bool,
    sensor: Option<SensorMenu<'_>>,
    acts: &mut Vec<LabelAction>,
) {
    let t = tr();
    if ui.button(t.rename).clicked() {
        acts.push(LabelAction::Start(key.to_owned(), current.to_owned()));
        ui.close();
    }
    if renamed && ui.button((t.restore)(original)).clicked() {
        acts.push(LabelAction::Set(key.to_owned(), String::new()));
        ui.close();
    }
    let Some(s) = sensor else { return };
    if ui.button(if s.is_fav { t.fav_remove } else { t.fav_add }).clicked() {
        acts.push(LabelAction::ToggleFavorite(s.id.to_owned()));
        ui.close();
    }
    let chart_btn = if s.in_chart {
        ui.button(t.chart_remove)
    } else {
        ui.add_enabled(!s.chart_full, egui::Button::new(t.chart_add)).on_disabled_hover_text(t.chart_full)
    };
    if chart_btn.clicked() {
        acts.push(LabelAction::ToggleChart(s.id.to_owned()));
        ui.close();
    }
    let btn = if s.in_widget {
        ui.button(t.widget_remove)
    } else {
        ui.add_enabled(!s.full, egui::Button::new(t.widget_add)).on_disabled_hover_text(t.widget_full)
    };
    if btn.clicked() {
        acts.push(LabelAction::ToggleWidget(s.id.to_owned()));
        ui.close();
    }
    ui.separator();
    if ui.button(t.alert_warn_above).on_hover_text(t.alert_warn_tip).clicked() {
        let cur = s.thr.and_then(|a| a.warn).map_or_else(String::new, |v| v.to_string());
        acts.push(LabelAction::Start(s.wkey.to_owned(), cur));
        ui.close();
    }
    if ui.button(t.alert_crit_above).on_hover_text(t.alert_crit_tip).clicked() {
        let cur = s.thr.and_then(|a| a.crit).map_or_else(String::new, |v| v.to_string());
        acts.push(LabelAction::Start(s.ckey.to_owned(), cur));
        ui.close();
    }
    if s.thr.is_some_and(|a| !a.is_empty()) && ui.button(t.alert_remove_all).clicked() {
        acts.push(LabelAction::ClearAlerts(s.id.to_owned()));
        ui.close();
    }
    ui.separator();
    if ui.button(if s.is_hidden { t.unhide_sensor } else { t.hide_sensor }).clicked() {
        acts.push(LabelAction::ToggleHidden(s.id.to_owned()));
        ui.close();
    }
}

/// Enter or click-away saves, Escape cancels; an empty name restores the original (an empty alert threshold removes it).
pub(crate) fn label_editor(ui: &mut Ui, ed: &mut Editing, hint: &str, acts: &mut Vec<LabelAction>) {
    let r = ui.add(
        egui::TextEdit::singleline(&mut ed.buf)
            .hint_text(hint)
            .char_limit(model::MAX_LABEL_CHARS)
            .desired_width((ui.available_width() - 12.0).clamp(80.0, 320.0))
            .margin(Margin::symmetric(6, 2)),
    );
    if ed.focus {
        r.request_focus();
        ed.focus = false;
    }
    if r.lost_focus() {
        acts.push(if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            LabelAction::Cancel
        } else {
            LabelAction::Set(ed.key.clone(), ed.buf.clone())
        });
    }
}

pub(crate) fn paint_stripe(ui: &Ui, on: bool) {
    if on {
        ui.painter().rect_filled(ui.max_rect().expand2(vec2(4.0, 0.0)), 0.0, ui.visuals().faint_bg_color);
    }
}

pub(crate) fn collapse_icon(ui: &mut Ui, open: bool) {
    let (_, icon) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    egui::collapsing_header::paint_default_icon(ui, if open { 1.0 } else { 0.0 }, &icon);
}

pub(crate) fn level_bar(ui: &Ui, frac: f64, color: Color32) {
    if !frac.is_finite() {
        return;
    }
    let b = val_block(ui.max_rect());
    let track = Rect::from_min_max(b.left_bottom() + vec2(0.0, -5.0), b.right_bottom() + vec2(0.0, -3.0));
    let fill = Rect::from_min_size(track.min, vec2(track.width() * frac.clamp(0.0, 1.0) as f32, track.height()));
    ui.painter().rect_filled(track, CornerRadius::same(1), pal().surface_hi);
    ui.painter().rect_filled(fill, CornerRadius::same(1), color.gamma_multiply(0.85));
}

/// Number + unit block, centered in its column, so values line up on the decimal and stay centered when resized.
pub(crate) fn val_block(cell: Rect) -> Rect {
    Rect::from_center_size(cell.center(), vec2(VAL_W.min(cell.width() - 8.0).max(0.0), cell.height()))
}

pub(crate) fn value_cell(ui: &mut Ui, v: Option<f64>, unit: SensorUnit, strong: bool, color: Color32) {
    let b = val_block(ui.max_rect());
    ui.scope_builder(egui::UiBuilder::new().max_rect(b).layout(Layout::right_to_left(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let Some(v) = v else {
            ui.add_space(UNIT_W + 4.0);
            ui.label(RichText::new("—").color(pal().text_faint));
            return;
        };
        let (num, u) = model::format_parts(v, unit);
        ui.allocate_ui_with_layout(vec2(UNIT_W, ROW_H), Layout::left_to_right(Align::Center), |ui| {
            ui.label(RichText::new(u).size(11.5).color(pal().text_faint));
        });
        let font = if strong { semibold(13.5) } else { FontId::proportional(13.5) };
        ui.label(RichText::new(num).font(font).color(color));
    });
}
