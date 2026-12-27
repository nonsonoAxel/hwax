use super::*;

impl App {
    pub(crate) fn table(&mut self, ui: &mut Ui, view: &[Row]) {
        let (spark, tx) = (self.sparkline, tr());
        let show_stats = ui.available_width() >= if spark { STATS_SPARK_MIN_W } else { STATS_MIN_W };
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let (pointer_pos, primary_released, primary_down, esc) = ui.input(|i| {
            (
                i.pointer.latest_pos().or_else(|| i.pointer.interact_pos()),
                i.pointer.any_released(),
                i.pointer.primary_down(),
                i.key_pressed(egui::Key::Escape),
            )
        });
        let table_rect = ui.max_rect();
        let table_x_range = table_rect.x_range();
        if esc {
            if let Some(drag) = self.dragging.take() {
                self.cancel_drag(drag);
            }
        }
        let active_flash: Option<(DragKind, f32)> = match &self.settle_flash {
            Some((k, at)) => {
                let elapsed = now.saturating_duration_since(*at);
                if elapsed >= SETTLE_FLASH_DUR {
                    self.settle_flash = None;
                    None
                } else {
                    let t = 1.0 - (elapsed.as_secs_f32() / SETTLE_FLASH_DUR.as_secs_f32()).clamp(0.0, 1.0);
                    ctx.request_repaint_after(Duration::from_millis(16));
                    Some((k.clone(), t * t))
                }
            }
            None => None,
        };
        let mut tb = TableBuilder::new(ui)
            .id_salt(("sensors", show_stats, spark))
            .striped(false)
            .resizable(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(140.0).clip(true).resizable(false))
            .columns(Column::initial(108.0).at_least(84.0), if show_stats { 4 } else { 1 });
        if spark {
            tb = tb.column(Column::initial(150.0).at_least(80.0));
        }
        // Name column takes the leftover width (shrinks with the window); value columns keep their resized widths.
        tb = tb.column(Column::exact(0.0).resizable(false));
        let mut hdrs: Vec<(&'static str, bool)> = Vec::with_capacity(6);
        hdrs.push((tx.columns[0], false));
        hdrs.push((tx.columns[1], true));
        if show_stats {
            hdrs.push((tx.columns[2], true));
            hdrs.push((tx.columns[3], true));
            hdrs.push((tx.columns[4], true));
        }
        if spark {
            hdrs.push((tx.columns[5], false));
        }
        let ncols = hdrs.len();
        let mut toggle_group: Option<String> = None;
        let mut toggle_series: Option<String> = None;
        let active_drag = self.dragging.as_ref().map(|d| d.kind.clone());
        let mut drag_start: Option<(DragKind, f32, f32)> = None;
        let mut drop_group_idx: Option<usize> = None;
        let mut drop_item_target: Option<(usize, usize)> = None;
        let mut group_y_bounds: Vec<(usize, f32, f32)> = Vec::new();
        let mut item_y_bounds: Vec<(usize, usize, f32, f32)> = Vec::new();
        let mut ghost: Option<(DragGhost<'_>, f32)> = None;
        let (
            groups,
            sensors,
            history,
            labels,
            alerts,
            favorites,
            hidden,
            chart_sensors,
            group_order,
            item_order,
            show_sensor_ids,
        ) = (
            &self.groups,
            &self.sensors,
            &self.history,
            &self.labels,
            &self.prefs.alerts,
            &self.prefs.favorites,
            &self.prefs.hidden,
            &self.chart_sensors,
            &self.prefs.group_order,
            &self.prefs.item_order,
            self.prefs.show_sensor_ids,
        );
        let has_custom_group_order = !group_order.is_empty();
        let widget_set: HashSet<usize> = self.widget_indices().into_iter().collect();
        let widget_full = widget_set.len() >= model::MAX_WIDGET_SENSORS;
        let chart_full = chart_sensors.len() >= MAX_CHART_SENSORS;
        let mut editing = self.editing.take();
        let mut acts: Vec<LabelAction> = Vec::new();
        let mut record_drag_bounds = |g: usize, it: Option<usize>, top: f32, bottom: f32| {
            let Some(drag) = active_drag.as_ref() else { return };
            match drag {
                DragKind::Group(src) => {
                    if let Some(b) = group_y_bounds.iter_mut().find(|x| x.0 == g) {
                        b.1 = b.1.min(top);
                        b.2 = b.2.max(bottom);
                    } else {
                        group_y_bounds.push((g, top, bottom));
                    }
                    if groups[g].key != *src && pointer_pos.is_some_and(|p| p.y >= top && p.y <= bottom) {
                        drop_group_idx = Some(g);
                    }
                }
                DragKind::Item { group_key, item_key } => {
                    let Some(it) = it else { return };
                    if groups[g].key != *group_key {
                        return;
                    }
                    if let Some(b) = item_y_bounds.iter_mut().find(|x| x.0 == g && x.1 == it) {
                        b.2 = b.2.min(top);
                        b.3 = b.3.max(bottom);
                    } else {
                        item_y_bounds.push((g, it, top, bottom));
                    }
                    let cur_key = item_order_key(sensors, &groups[g].items[it]);
                    if cur_key != item_key.as_str() && pointer_pos.is_some_and(|p| p.y >= top && p.y <= bottom) {
                        drop_item_target = Some((g, it));
                    }
                }
            }
        };
        let mut table_painter: Option<egui::Painter> = None;
        tb.header(28.0, |mut h| {
            for &(t, is_val) in &hdrs {
                h.col(|ui| {
                    let text = RichText::new(t).size(11.0).color(pal().text_faint);
                    if !is_val {
                        ui.add_space(12.0);
                        ui.label(text);
                    } else {
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(val_block(ui.max_rect()))
                                .layout(Layout::right_to_left(Align::Center)),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                ui.add_space(UNIT_W);
                                ui.label(text);
                            },
                        );
                    }
                });
            }
            h.col(|_| {});
        })
        .body(|mut body| {
            table_painter = Some(body.ui_mut().painter().clone());
            let mut stripe = false;
            for row in view {
                match *row {
                    Row::Group { g, n, open } => {
                        let grp = &groups[g];
                        let color = accent(grp.cat);
                        let badge = grp.cat.map_or(tx.system, model::category_label);
                        let dkey = device_key(&grp.key);
                        let label = labels.get(&dkey);
                        let is_edit = editing.as_ref().is_some_and(|e| e.key == dkey);
                        let is_drag_src = matches!(active_drag.as_ref(), Some(DragKind::Group(k)) if k == &grp.key);
                        let flash_t = match active_flash.as_ref() {
                            Some((DragKind::Group(k), t)) if k == &grp.key => *t,
                            _ => 0.0,
                        };
                        let content_dim = if is_drag_src { 0.35 } else { 1.0 };
                        let can_drag = !is_edit && groups.len() > 1;
                        if is_drag_src {
                            ghost = Some((
                                DragGhost::Group {
                                    accent: color,
                                    badge,
                                    name: label.unwrap_or(&grp.device),
                                    count: n,
                                },
                                GROUP_H,
                            ));
                        }
                        stripe = false;
                        body.row(GROUP_H, |mut r| {
                            for k in 0..=ncols {
                                let (_, resp) = r.col(|ui| {
                                    let rect = ui.max_rect().expand2(vec2(4.0, 0.0));
                                    ui.painter().rect_filled(rect, 0.0, pal().surface);
                                    paint_row_fx(ui, rect, color, is_drag_src, flash_t);
                                    if k > 0 {
                                        return;
                                    }
                                    record_drag_bounds(g, None, rect.top(), rect.bottom());
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(rect.min + vec2(4.0, 6.0), vec2(3.0, rect.height() - 12.0)),
                                        2.0,
                                        color.gamma_multiply(content_dim),
                                    );
                                    ui.add_space(8.0);
                                    if can_drag {
                                        let grip = theme::drag_grip(ui, pal().text_faint.gamma_multiply(content_dim), is_drag_src)
                                            .on_hover_text(tx.drag_reorder_tip)
                                            .on_hover_cursor(egui::CursorIcon::Grab);
                                        if grip.drag_started() {
                                            drag_start = Some((DragKind::Group(grp.key.clone()), rect.top(), GROUP_H));
                                        }
                                    } else {
                                        ui.add_space(10.0);
                                    }
                                    collapse_icon(ui, open);
                                    ui.label(
                                        RichText::new(badge.to_uppercase())
                                            .font(semibold(11.5))
                                            .color(color.gamma_multiply(content_dim)),
                                    );
                                    if let Some(ed) = editing.as_mut().filter(|_| is_edit) {
                                        label_editor(ui, ed, "", &mut acts);
                                        return;
                                    }
                                    ui.label(
                                        RichText::new(label.unwrap_or(&grp.device))
                                            .font(semibold(13.5))
                                            .color(pal().text.gamma_multiply(content_dim)),
                                    );
                                    ui.label(
                                        RichText::new(n.to_string())
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(content_dim)),
                                    );
                                    if !grp.port.is_empty() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&grp.port)
                                                    .size(11.5)
                                                    .color(pal().text_dim.gamma_multiply(content_dim)),
                                            )
                                            .truncate(),
                                        );
                                    }
                                });
                                // Cells sense clicks via `TableBuilder::sense`; `Response::interact` here would
                                // re-register the cell with last frame's (empty on frame 1) rect and kill hit-testing.
                                if !is_edit {
                                    let mut resp = resp;
                                    if resp.clicked() && active_drag.is_none() && drag_start.is_none() {
                                        toggle_group = Some(grp.key.clone());
                                    }
                                    if k == 0 && active_drag.is_none() {
                                        resp = resp.on_hover_ui(|ui| {
                                            show_row_tooltip(ui, &grp.device, None, &grp.port, label.is_some(), show_sensor_ids);
                                        });
                                    }
                                    resp.context_menu(|ui| {
                                        label_menu(
                                            ui,
                                            &dkey,
                                            label.unwrap_or(&grp.device),
                                            &grp.device,
                                            label.is_some(),
                                            None,
                                            &mut acts,
                                        );
                                        let (prev, next) = group_neighbors(view, g);
                                        order_menu(
                                            ui,
                                            OrderMenu {
                                                up: prev.map(|pg| {
                                                    LabelAction::MoveGroup(grp.key.clone(), groups[pg].key.clone())
                                                }),
                                                down: next.map(|ng| {
                                                    LabelAction::MoveGroup(grp.key.clone(), groups[ng].key.clone())
                                                }),
                                                reset_group: has_custom_group_order,
                                                reset_items: item_order
                                                    .contains_key(&grp.key)
                                                    .then_some(grp.key.as_str()),
                                            },
                                            &mut acts,
                                        );
                                    });
                                }
                            }
                        });
                    }
                    Row::Series { g, it, n, open } => {
                        let Item::Series { key, label, sensors: series_sensors } = &groups[g].items[it] else {
                            continue;
                        };
                        let gkey = &groups[g].key;
                        let gcolor = accent(groups[g].cat);
                        let series_disp = tx.series_label(label);
                        let is_drag_grp = matches!(active_drag.as_ref(), Some(DragKind::Group(k)) if k == gkey);
                        let is_drag_item = matches!(
                            active_drag.as_ref(),
                            Some(DragKind::Item { group_key, item_key }) if group_key == gkey && item_key == key
                        );
                        let is_drag_src = is_drag_grp || is_drag_item;
                        let flash_t = match active_flash.as_ref() {
                            Some((DragKind::Group(k), t)) if k == gkey => *t,
                            Some((DragKind::Item { group_key, item_key }, t))
                                if group_key == gkey && item_key == key =>
                            {
                                *t
                            }
                            _ => 0.0,
                        };
                        let content_dim = if is_drag_src { 0.35 } else { 1.0 };
                        let can_drag = groups[g].items.len() > 1;
                        if is_drag_item {
                            let icon = series_sensors.first().map_or(model::SensorIcon::Load, |&fi| sensors[fi].icon);
                            ghost = Some((
                                DragGhost::Item {
                                    accent: gcolor,
                                    icon,
                                    icon_col: theme::icon_color(pal(), icon),
                                    name: Cow::Borrowed(series_disp),
                                    val: None,
                                },
                                ROW_H,
                            ));
                        }
                        stripe = !stripe;
                        body.row(ROW_H, |mut r| {
                            for k in 0..=ncols {
                                let (_, resp) = r.col(|ui| {
                                    paint_stripe(ui, stripe);
                                    let rect = ui.max_rect().expand2(vec2(4.0, 0.0));
                                    paint_row_fx(ui, rect, gcolor, is_drag_src, flash_t);
                                    if k > 0 {
                                        return;
                                    }
                                    record_drag_bounds(g, Some(it), rect.top(), rect.bottom());
                                    ui.add_space(12.0);
                                    if can_drag {
                                        let grip =
                                            theme::drag_grip(ui, pal().text_faint.gamma_multiply(content_dim), is_drag_item)
                                                .on_hover_text(tx.drag_reorder_tip)
                                                .on_hover_cursor(egui::CursorIcon::Grab);
                                        if grip.drag_started() {
                                            drag_start = Some((
                                                DragKind::Item { group_key: gkey.clone(), item_key: key.clone() },
                                                rect.top(),
                                                ROW_H,
                                            ));
                                        }
                                    } else {
                                        ui.add_space(10.0);
                                    }
                                    collapse_icon(ui, open);
                                    if let Some(&first) = series_sensors.first() {
                                        let icon = sensors[first].icon;
                                        theme::sensor_icon(
                                            ui,
                                            icon,
                                            theme::icon_color(pal(), icon).gamma_multiply(content_dim),
                                        );
                                    }
                                    ui.label(RichText::new(series_disp).color(pal().text_dim.gamma_multiply(content_dim)));
                                    ui.label(
                                        RichText::new((tx.n_sensors)(n))
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(content_dim)),
                                    );
                                });
                                if resp.clicked() && active_drag.is_none() && drag_start.is_none() {
                                    toggle_series = Some(key.clone());
                                }
                                resp.context_menu(|ui| {
                                    let (prev, next) = item_neighbors(view, g, it);
                                    order_menu(
                                        ui,
                                        OrderMenu {
                                            up: prev.map(|pit| {
                                                LabelAction::MoveItem(
                                                    gkey.clone(),
                                                    key.clone(),
                                                    item_order_key(sensors, &groups[g].items[pit]).to_owned(),
                                                )
                                            }),
                                            down: next.map(|nit| {
                                                LabelAction::MoveItem(
                                                    gkey.clone(),
                                                    key.clone(),
                                                    item_order_key(sensors, &groups[g].items[nit]).to_owned(),
                                                )
                                            }),
                                            reset_group: false,
                                            reset_items: item_order.contains_key(gkey).then_some(gkey.as_str()),
                                        },
                                        &mut acts,
                                    );
                                });
                            }
                        });
                    }
                    Row::Sensor { g, it, i, depth } => {
                        let s = &sensors[i];
                        let gkey = &groups[g].key;
                        let skey = sensor_key(&s.d.id);
                        let wkey = format!("{ALERT_WARN_PREFIX}{}", s.d.id);
                        let ckey = format!("{ALERT_CRIT_PREFIX}{}", s.d.id);
                        let label = labels.get(&skey);
                        let default_name = tx.sensor_name(&s.d.id, &s.d.name);
                        let display = label.map_or_else(|| default_name.clone(), Cow::Borrowed);
                        let thr = alerts.get(&s.d.id).copied();
                        let is_fav = favorites.contains(&s.d.id);
                        let is_hidden = hidden.contains(&s.d.id);
                        let in_widget = widget_set.contains(&i);
                        let in_chart = chart_sensors.iter().any(|c| c == &s.d.id);
                        let cur_status =
                            s.stats.cur.map_or(model::ValueStatus::Neutral, |v| model::value_status(&s.d, v, thr));
                        let is_edit =
                            editing.as_ref().is_some_and(|e| e.key == skey || e.key == wkey || e.key == ckey);
                        let gcolor = accent(groups[g].cat);
                        let is_drag_grp = matches!(active_drag.as_ref(), Some(DragKind::Group(k)) if k == gkey);
                        let is_drag_item = depth == 0
                            && matches!(
                                active_drag.as_ref(),
                                Some(DragKind::Item { group_key, item_key }) if group_key == gkey && item_key == &s.d.id
                            );
                        let is_drag_src = is_drag_grp || is_drag_item;
                        let flash_t = match active_flash.as_ref() {
                            Some((DragKind::Group(k), t)) if k == gkey => *t,
                            Some((DragKind::Item { group_key, item_key }, t))
                                if depth == 0 && group_key == gkey && item_key == &s.d.id =>
                            {
                                *t
                            }
                            _ => 0.0,
                        };
                        let can_drag = depth == 0 && !is_edit && groups[g].items.len() > 1;
                        let dim = (if is_hidden { 0.45 } else { 1.0 }) * (if is_drag_src { 0.35 } else { 1.0 });
                        if is_drag_item {
                            let icon_col = match cur_status {
                                model::ValueStatus::Bad => pal().bad,
                                model::ValueStatus::Warn => pal().warn,
                                _ => theme::icon_color(pal(), s.icon),
                            };
                            let val = s.stats.cur.map(|v| {
                                let (n, u) = model::format_parts(v, s.d.unit);
                                (n, u, theme::status_color(pal(), cur_status))
                            });
                            ghost = Some((
                                DragGhost::Item {
                                    accent: gcolor,
                                    icon: s.icon,
                                    icon_col,
                                    name: display.clone(),
                                    val,
                                },
                                ROW_H,
                            ));
                        }
                        stripe = !stripe;
                        body.row(ROW_H, |mut r| {
                            let (_, resp) = r.col(|ui| {
                                paint_stripe(ui, stripe);
                                let rect = ui.max_rect().expand2(vec2(4.0, 0.0));
                                paint_row_fx(ui, rect, gcolor, is_drag_src, flash_t);
                                record_drag_bounds(g, Some(it), rect.top(), rect.bottom());
                                if depth == 0 {
                                    ui.add_space(10.0);
                                    if can_drag {
                                        let grip = theme::drag_grip(ui, pal().text_faint.gamma_multiply(dim), is_drag_item)
                                            .on_hover_text(tx.drag_reorder_tip)
                                            .on_hover_cursor(egui::CursorIcon::Grab);
                                        if grip.drag_started() {
                                            drag_start = Some((
                                                DragKind::Item {
                                                    group_key: gkey.clone(),
                                                    item_key: s.d.id.clone(),
                                                },
                                                rect.top(),
                                                ROW_H,
                                            ));
                                        }
                                    } else {
                                        ui.add_space(10.0);
                                    }
                                } else {
                                    ui.add_space(42.0);
                                }
                                let icon_color = match cur_status {
                                    model::ValueStatus::Bad => pal().bad,
                                    model::ValueStatus::Warn => pal().warn,
                                    _ => theme::icon_color(pal(), s.icon),
                                }
                                .gamma_multiply(dim);
                                theme::sensor_icon(ui, s.icon, icon_color);
                                if is_fav {
                                    theme::star_icon(ui, true, pal().warn.gamma_multiply(dim));
                                }
                                if let Some(ed) = editing.as_mut().filter(|_| is_edit) {
                                    let unit_lbl = model::format_parts(0.0, s.d.unit).1;
                                    let hint = if ed.key == wkey {
                                        (tx.alert_warn_hint)(unit_lbl)
                                    } else if ed.key == ckey {
                                        (tx.alert_crit_hint)(unit_lbl)
                                    } else {
                                        String::new()
                                    };
                                    label_editor(ui, ed, &hint, &mut acts);
                                    return;
                                }
                                let color =
                                    if label.is_some() { pal().text } else { pal().text_soft }.gamma_multiply(dim);
                                ui.label(RichText::new(display.as_ref()).color(color));
                                if in_widget {
                                    theme::widget_badge_icon(ui, accent(Some(SensorCategory::Cpu)).gamma_multiply(dim))
                                        .on_hover_text(tx.in_widget_tip);
                                }
                                if let Some(w) = thr.and_then(|t| t.warn) {
                                    let (n, u) = model::format_parts(w, s.d.unit);
                                    theme::dot(ui, pal().warn.gamma_multiply(dim));
                                    ui.label(
                                        RichText::new((tx.alert_warn_chip)(&n, u))
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(dim)),
                                    )
                                    .on_hover_text(tx.alert_warn_tip);
                                }
                                if let Some(c) = thr.and_then(|t| t.crit) {
                                    let (n, u) = model::format_parts(c, s.d.unit);
                                    theme::dot(ui, pal().bad.gamma_multiply(dim));
                                    ui.label(
                                        RichText::new((tx.alert_crit_chip)(&n, u))
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(dim)),
                                    )
                                    .on_hover_text(tx.alert_crit_tip);
                                }
                            });
                            if !is_edit {
                                if resp.double_clicked() {
                                    acts.push(LabelAction::Start(skey.clone(), display.as_ref().to_owned()));
                                }
                                let resp = if active_drag.is_none() {
                                    resp.on_hover_ui(|ui| {
                                        show_row_tooltip(
                                            ui,
                                            &s.d.name,
                                            Some(&s.d.id),
                                            "",
                                            label.is_some(),
                                            show_sensor_ids,
                                        );
                                    })
                                } else {
                                    resp
                                };
                                resp.context_menu(|ui| {
                                    label_menu(
                                        ui,
                                        &skey,
                                        display.as_ref(),
                                        default_name.as_ref(),
                                        label.is_some(),
                                        Some(SensorMenu {
                                            wkey: &wkey,
                                            ckey: &ckey,
                                            thr,
                                            id: &s.d.id,
                                            is_fav,
                                            is_hidden,
                                            in_chart,
                                            chart_full,
                                            in_widget,
                                            full: widget_full,
                                        }),
                                        &mut acts,
                                    );
                                    if depth == 0 {
                                        let (prev, next) = item_neighbors(view, g, it);
                                        order_menu(
                                            ui,
                                            OrderMenu {
                                                up: prev.map(|pit| {
                                                    LabelAction::MoveItem(
                                                        gkey.clone(),
                                                        s.d.id.clone(),
                                                        item_order_key(sensors, &groups[g].items[pit]).to_owned(),
                                                    )
                                                }),
                                                down: next.map(|nit| {
                                                    LabelAction::MoveItem(
                                                        gkey.clone(),
                                                        s.d.id.clone(),
                                                        item_order_key(sensors, &groups[g].items[nit]).to_owned(),
                                                    )
                                                }),
                                                reset_group: false,
                                                reset_items: item_order.contains_key(gkey).then_some(gkey.as_str()),
                                            },
                                            &mut acts,
                                        );
                                    }
                                });
                            }
                            r.col(|ui| {
                                paint_stripe(ui, stripe);
                                paint_row_fx(ui, ui.max_rect().expand2(vec2(4.0, 0.0)), gcolor, is_drag_src, flash_t);
                                if s.d.unit == SensorUnit::Percent {
                                    if let Some(v) = s.stats.cur {
                                        let bar_color = match cur_status {
                                            model::ValueStatus::Bad => pal().bad,
                                            model::ValueStatus::Warn => pal().warn,
                                            _ => accent(Some(s.d.category)),
                                        }
                                        .gamma_multiply(dim);
                                        level_bar(
                                            ui,
                                            (v - s.d.min_expected) / (s.d.max_expected - s.d.min_expected),
                                            bar_color,
                                        );
                                    }
                                }
                                value_cell(
                                    ui,
                                    s.stats.cur,
                                    s.d.unit,
                                    true,
                                    theme::status_color(pal(), cur_status).gamma_multiply(dim),
                                );
                            });
                            if show_stats {
                                for (col_idx, v) in [s.stats.min(), s.stats.max(), s.stats.avg()].into_iter().enumerate()
                                {
                                    let col_color = if col_idx == 1 {
                                        match v.map(|val| model::value_status(&s.d, val, thr)) {
                                            Some(model::ValueStatus::Bad) => pal().bad,
                                            Some(model::ValueStatus::Warn) => pal().warn,
                                            _ => pal().text_dim,
                                        }
                                    } else {
                                        pal().text_dim
                                    }
                                    .gamma_multiply(dim);
                                    r.col(|ui| {
                                        paint_stripe(ui, stripe);
                                        paint_row_fx(
                                            ui,
                                            ui.max_rect().expand2(vec2(4.0, 0.0)),
                                            gcolor,
                                            is_drag_src,
                                            flash_t,
                                        );
                                        value_cell(ui, v, s.d.unit, false, col_color);
                                    });
                                }
                            }
                            if spark {
                                let color = if model::is_virtual_sensor(&s.d.id) {
                                    accent(None)
                                } else {
                                    accent(Some(s.d.category))
                                }
                                .gamma_multiply(dim);
                                r.col(|ui| {
                                    paint_stripe(ui, stripe);
                                    paint_row_fx(
                                        ui,
                                        ui.max_rect().expand2(vec2(4.0, 0.0)),
                                        gcolor,
                                        is_drag_src,
                                        flash_t,
                                    );
                                    sparkline(ui, i, history.get(&i), color);
                                });
                            }
                            r.col(|ui| {
                                paint_stripe(ui, stripe);
                                paint_row_fx(ui, ui.max_rect().expand2(vec2(4.0, 0.0)), gcolor, is_drag_src, flash_t);
                            });
                        });
                    }
                }
            }
        });
        let mut live_swap_group: Option<(String, String)> = None;
        let mut live_swap_item: Option<(String, String, String)> = None;
        let mut pending_move_group: Option<(String, String)> = None;
        let mut pending_move_item: Option<(String, String, String)> = None;
        if let Some(drag) = active_drag.as_ref() {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let mut drop_bar: Option<(f32, Color32)> = None;
            if let Some(pos) = pointer_pos {
                match drag {
                    DragKind::Group(src) => {
                        if let (Some(src_g), Some(tg)) = (groups.iter().position(|g| g.key == *src), drop_group_idx) {
                            let src_h = group_y_bounds
                                .iter()
                                .find(|x| x.0 == src_g)
                                .map_or(GROUP_H, |&(_, t, b)| b - t);
                            if let Some(&(_, dst_top, dst_bot)) = group_y_bounds.iter().find(|x| x.0 == tg) {
                                let dst_h = dst_bot - dst_top;
                                let threshold = src_h.min(dst_h);
                                let in_swap = if src_g > tg {
                                    pos.y <= dst_top + threshold
                                } else {
                                    pos.y >= dst_bot - threshold
                                };
                                if in_swap {
                                    live_swap_group = Some((src.clone(), groups[tg].key.clone()));
                                } else {
                                    let y = if src_g > tg { dst_top } else { dst_bot };
                                    drop_bar = Some((y, accent(groups[tg].cat)));
                                    pending_move_group = Some((src.clone(), groups[tg].key.clone()));
                                }
                            }
                        }
                    }
                    DragKind::Item { group_key, item_key } => {
                        if let Some((tg, tit)) = drop_item_target {
                            if groups[tg].key == *group_key {
                                if let Some(src_it) = groups[tg]
                                    .items
                                    .iter()
                                    .position(|it| item_order_key(sensors, it) == item_key.as_str())
                                {
                                    let src_h = item_y_bounds
                                        .iter()
                                        .find(|x| x.0 == tg && x.1 == src_it)
                                        .map_or(ROW_H, |&(_, _, t, b)| b - t);
                                    if let Some(&(_, _, dst_top, dst_bot)) =
                                        item_y_bounds.iter().find(|x| x.0 == tg && x.1 == tit)
                                    {
                                        let dst_h = dst_bot - dst_top;
                                        let threshold = src_h.min(dst_h);
                                        let in_swap = if src_it > tit {
                                            pos.y <= dst_top + threshold
                                        } else {
                                            pos.y >= dst_bot - threshold
                                        };
                                        let dst_key =
                                            item_order_key(sensors, &groups[tg].items[tit]).to_owned();
                                        if in_swap {
                                            live_swap_item =
                                                Some((group_key.clone(), item_key.clone(), dst_key));
                                        } else {
                                            let y = if src_it > tit { dst_top } else { dst_bot };
                                            drop_bar = Some((y, accent(groups[tg].cat)));
                                            pending_move_item =
                                                Some((group_key.clone(), item_key.clone(), dst_key));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(d) = self.dragging.as_mut() {
                let dt = now.saturating_duration_since(d.last_frame).as_secs_f32().clamp(0.001, 0.05);
                if live_swap_group.is_some() || live_swap_item.is_some() {
                    d.line_y = None;
                } else if let Some((target_y, col)) = drop_bar {
                    let alpha = 1.0 - (-24.0 * dt).exp();
                    let ly = d.line_y.map_or(target_y, |cur| cur + (target_y - cur) * alpha);
                    d.line_y = Some(ly);
                    if let Some(painter) = table_painter.as_ref() {
                        let x0 = table_x_range.min + 4.0;
                        let x1 = table_x_range.max - 4.0;
                        painter.hline(x0..=x1, ly, egui::Stroke::new(2.5, col));
                        painter.circle_filled(egui::pos2(x0, ly), 3.5, col);
                        painter.circle_filled(egui::pos2(x1, ly), 3.5, col);
                    }
                    if (ly - target_y).abs() > 0.5 {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                } else {
                    d.line_y = None;
                }
                if let (Some((ghost_data, row_h)), Some(pos)) = (ghost, pointer_pos) {
                    let target_y =
                        (pos.y - d.grab_offset_y).clamp(table_rect.top(), (table_rect.bottom() - row_h).max(table_rect.top()));
                    let alpha = 1.0 - (-28.0 * dt).exp();
                    d.ghost_y += (target_y - d.ghost_y) * alpha;
                    let lift = (now.saturating_duration_since(d.started_at).as_secs_f32() / DRAG_LIFT_SECS).clamp(0.0, 1.0);
                    let card_x = table_x_range.min + 14.0 + ((pos.x - d.grab_x) * 0.10).clamp(-14.0, 14.0);
                    let card_w = (table_rect.width() - 28.0).clamp(180.0, 560.0);
                    let g_accent = match &ghost_data {
                        DragGhost::Group { accent, .. } | DragGhost::Item { accent, .. } => *accent,
                    };
                    let frame = egui::Frame::new()
                        .fill(pal().surface_hi)
                        .stroke(egui::Stroke::new(1.2, g_accent.gamma_multiply(0.85 * lift)))
                        .corner_radius(CornerRadius::same(7))
                        .shadow(egui::Shadow {
                            offset: [0, 4],
                            blur: 10,
                            spread: 0,
                            color: Color32::from_black_alpha((95.0 * lift) as u8),
                        })
                        .inner_margin(Margin::symmetric(10, 5));
                    egui::Area::new(egui::Id::unique("drag_ghost"))
                        .order(egui::Order::Foreground)
                        .interactable(false)
                        .fixed_pos(egui::pos2(card_x, d.ghost_y))
                        .show(&ctx, |ui| {
                            frame.show(ui, |ui| {
                                ui.set_min_width(card_w);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    theme::drag_grip(ui, pal().text_dim, true);
                                    match &ghost_data {
                                        DragGhost::Group { accent, badge, name, count } => {
                                            ui.label(
                                                RichText::new(badge.to_uppercase()).font(semibold(11.5)).color(*accent),
                                            );
                                            ui.label(RichText::new(*name).font(semibold(13.5)).color(pal().text));
                                            ui.label(
                                                RichText::new(count.to_string()).size(11.5).color(pal().text_faint),
                                            );
                                        }
                                        DragGhost::Item { icon, icon_col, name, val, .. } => {
                                            theme::sensor_icon(ui, *icon, *icon_col);
                                            ui.label(RichText::new(name.as_ref()).color(pal().text));
                                            if let Some((num, u, col)) = val {
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    ui.spacing_mut().item_spacing.x = 4.0;
                                                    if !u.is_empty() {
                                                        ui.label(
                                                            RichText::new(*u).size(11.5).color(pal().text_faint),
                                                        );
                                                    }
                                                    ui.label(RichText::new(num).font(semibold(13.0)).color(*col));
                                                });
                                            }
                                        }
                                    }
                                });
                            });
                        });
                    if lift < 1.0 || (d.ghost_y - target_y).abs() > 0.5 {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                d.last_frame = now;
            }
        }
        if let Some((kind, row_top, row_h)) = drag_start {
            let orig_item_order = match &kind {
                DragKind::Group(_) => None,
                DragKind::Item { group_key, .. } => {
                    Some((group_key.clone(), self.prefs.item_order.get(group_key).cloned().unwrap_or_default()))
                }
            };
            let pos = pointer_pos.unwrap_or_else(|| egui::pos2(table_x_range.min + 14.0, row_top + row_h * 0.5));
            self.dragging = Some(DragState {
                kind,
                orig_group_order: self.prefs.group_order.clone(),
                orig_item_order,
                moved: false,
                grab_x: pos.x,
                grab_offset_y: (pos.y - row_top).clamp(0.0, row_h),
                ghost_y: row_top,
                line_y: None,
                started_at: now,
                last_frame: now,
            });
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if primary_released || !primary_down {
            if let Some(mut drag) = self.dragging.take() {
                if let Some((src, dst)) = pending_move_group {
                    drag.moved |= self.apply_move_group(&src, &dst);
                } else if let Some((gk, src, dst)) = pending_move_item {
                    drag.moved |= self.apply_move_item(&gk, &src, &dst);
                }
                if drag.moved {
                    self.settle_flash = Some((drag.kind, now));
                    self.schedule_prefs_save();
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
        } else if let Some((src, dst)) = live_swap_group {
            if self.apply_move_group(&src, &dst) {
                if let Some(d) = self.dragging.as_mut() {
                    d.moved = true;
                }
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        } else if let Some((gk, src, dst)) = live_swap_item {
            if self.apply_move_item(&gk, &src, &dst) {
                if let Some(d) = self.dragging.as_mut() {
                    d.moved = true;
                }
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
        self.editing = editing;
        for a in acts {
            match a {
                LabelAction::Start(key, buf) => self.editing = Some(Editing { key, buf, focus: true }),
                LabelAction::Cancel => self.editing = None,
                LabelAction::ClearAlerts(id) => self.clear_alerts(&id),
                LabelAction::ToggleWidget(id) => self.toggle_widget_sensor(&id),
                LabelAction::ToggleFavorite(id) => self.toggle_favorite(&id),
                LabelAction::ToggleHidden(id) => self.toggle_hidden(&id),
                LabelAction::ToggleChart(id) => self.toggle_chart_sensor(&id),
                LabelAction::MoveGroup(src, dst) => self.move_group(&src, &dst),
                LabelAction::MoveItem(gk, src, dst) => self.move_item(&gk, &src, &dst),
                LabelAction::ResetGroupOrder => self.reset_group_order(),
                LabelAction::ResetItemOrder(gk) => self.reset_item_order(&gk),
                LabelAction::Set(key, v) => {
                    if self.editing.as_ref().is_some_and(|e| e.key == key) {
                        self.editing = None;
                    }
                    if let Some(id) = key.strip_prefix(ALERT_WARN_PREFIX) {
                        self.set_alert(id, false, &v);
                    } else if let Some(id) = key.strip_prefix(ALERT_CRIT_PREFIX) {
                        self.set_alert(id, true, &v);
                    } else {
                        if let Err(e) = self.labels.set(&key, &v) {
                            self.last_error = Some(e);
                        }
                        self.refresh_search();
                    }
                }
            }
        }
        if let Some(k) = toggle_group {
            if self.collapsed.remove(&k) {
                self.prefs.collapsed_groups.remove(&k);
            } else {
                if self.prefs.collapsed_groups.len() < model::MAX_COLLAPSED {
                    self.prefs.collapsed_groups.insert(k.clone());
                }
                self.collapsed.insert(k);
            }
            self.schedule_prefs_save();
        }
        if let Some(k) = toggle_series {
            if !self.open_series.remove(&k) {
                self.open_series.insert(k);
            }
        }
    }
}
