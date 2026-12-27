use super::*;
use egui::{Event, PointerButton, Pos2, RawInput};

thread_local! {
    static SCREEN: std::cell::Cell<egui::Vec2> = const { std::cell::Cell::new(egui::Vec2::new(980.0, 680.0)) };
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<Event>) {
    let input =
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN.get())), events, ..Default::default() };
    ctx.run_ui(input, |ui| shell::App::ui(app, ui)).textures_delta.clear();
}

fn click(ctx: &egui::Context, app: &mut App, pos: Pos2, button: PointerButton) {
    let ev = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
    for events in [vec![Event::PointerMoved(pos)], vec![ev(true)], vec![ev(false)], vec![]] {
        frame(ctx, app, events);
    }
}

fn desc(id: &str, cat: SensorCategory) -> SensorDescriptor {
    SensorDescriptor {
        id: id.into(),
        device: "Dev".into(),
        name: format!("S {id}"),
        category: cat,
        unit: SensorUnit::Celsius,
        min_expected: 0.0,
        max_expected: 100.0,
    }
}

#[test]
fn sensor_list_swap_keeps_stats_and_settings_panel_works() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    app.sparkline = true;
    app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
    for v in [40.0, 50.0] {
        app.on_message(ServerMessage::Tick {
            ts_ms: 0,
            values: [("a".to_string(), v), ("b".to_string(), v)].into(),
        });
    }
    app.sent = Some(vec![]);
    app.set_sensors(["c", "a", "d"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
    let a = &app.sensors[app.index["a"]];
    assert_eq!((a.stats.cur, a.stats.min(), a.stats.max()), (Some(50.0), Some(40.0), Some(50.0)));
    assert_eq!(app.history[&app.index["a"]].len(), 2);
    assert!(!app.index.contains_key("b") && app.history.len() == 1 && app.sent.is_none());
    assert_eq!(app.visible.len(), 3);

    // Settings modal: gear opens it, switches send SettingsSet with the daemon's value flipped.
    SCREEN.set(vec2(980.0, 680.0));
    app.conn = Conn::Connected;
    app.daemon = Some(DaemonSettings { external_access: true, pawnio_enabled: true });
    frame(&ctx, &mut app, vec![]);
    let open = (642..676).step_by(4).any(|y| {
        click(&ctx, &mut app, Pos2::new(954.0, y as f32), PointerButton::Primary);
        app.settings_open
    });
    assert!(open, "gear must open the settings modal");
    // Tall enough that the whole modal fits without scrolling.
    SCREEN.set(vec2(980.0, 1400.0));
    frame(&ctx, &mut app, vec![]);
    let msg =
        |sent: &Receiver<ClientMessage>| sent.try_iter().find(|m| matches!(m, ClientMessage::SettingsSet { .. }));
    let hit = |ctx: &egui::Context, app: &mut App, x: f32, from: i32, pred: &dyn Fn(&App) -> bool| {
        (from..1400).step_by(3).find(|&y| {
            if !app.settings_open {
                app.settings_open = true;
                frame(ctx, app, vec![]);
            }
            click(ctx, app, Pos2::new(x, y as f32), PointerButton::Primary);
            pred(app)
        })
    };
    let y = hit(&ctx, &mut app, 720.0, 60, &|a| a.pending_settings).expect("external switch");
    assert_eq!(msg(&sent), Some(ClientMessage::SettingsSet { external_access: Some(false), pawnio_enabled: None }));
    app.on_message(ServerMessage::Settings(DaemonSettings { external_access: false, pawnio_enabled: true }));
    assert!(!app.pending_settings);
    assert!(hit(&ctx, &mut app, 720.0, y + 40, &|a| a.pending_settings).is_some(), "pawnio switch");
    assert_eq!(msg(&sent), Some(ClientMessage::SettingsSet { external_access: None, pawnio_enabled: Some(false) }));
    app.on_message(ServerMessage::Settings(DaemonSettings { external_access: false, pawnio_enabled: true }));
    assert!(hit(&ctx, &mut app, 632.0, 60, &|a| a.prefs.theme == ThemeChoice::Light).is_some(), "chip Chiaro");
    shell::App::logic(&mut app, &ctx, false);
    frame(&ctx, &mut app, vec![]);
    frame(&ctx, &mut app, vec![]);
    assert!(theme::is_light() && ctx.global_style().visuals.panel_fill == theme::LIGHT.bg);
    let esc = Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    };
    frame(&ctx, &mut app, vec![esc]);
    assert!(!app.settings_open, "Esc closes the modal");
}

#[test]
fn table_rows_take_clicks_and_context_menu() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    SCREEN.set(vec2(980.0, 680.0));
    let mut app = App::new(std::sync::Arc::new(|| {}));
    app.prefs = Prefs::default();
    app.collapsed.clear();
    app.labels = model::Labels::default();
    let d = |id: &str| SensorDescriptor {
        id: id.into(),
        device: "Dev".into(),
        name: format!("Load {id}"),
        category: SensorCategory::Cpu,
        unit: SensorUnit::Percent,
        min_expected: 0.0,
        max_expected: 100.0,
    };
    app.set_sensors(["a", "b", "#0", "#1", "#2", "#3"].map(d).to_vec());
    frame(&ctx, &mut app, vec![]);
    let y = (56..300).step_by(4).map(|y| y as f32).find(|&y| {
        click(&ctx, &mut app, Pos2::new(150.0, y), PointerButton::Primary);
        !app.collapsed.is_empty()
    });
    let y = y.expect("clicking the group row never collapsed it");
    click(&ctx, &mut app, Pos2::new(600.0, y), PointerButton::Primary);
    assert!(app.collapsed.is_empty(), "click on a value column of the group row must toggle too");
    click(&ctx, &mut app, Pos2::new(80.0, y + GROUP_H + 0.5 * ROW_H), PointerButton::Secondary);
    assert!(egui::Popup::is_any_open(&ctx), "right-click on a sensor must open the rename menu");
    let sensor = Pos2::new(80.0, y + GROUP_H + 0.5 * ROW_H);
    let hit = (6..40).step_by(3).any(|dy| {
        click(&ctx, &mut app, sensor, PointerButton::Secondary);
        click(&ctx, &mut app, sensor + vec2(30.0, dy as f32), PointerButton::Primary);
        app.editing.is_some()
    });
    assert!(hit, "\"Rinomina…\" must start inline editing");
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    frame(&ctx, &mut app, vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
    frame(&ctx, &mut app, vec![Event::Text("Disco dati".into())]);
    frame(&ctx, &mut app, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
    frame(&ctx, &mut app, vec![]);
    assert!(app.editing.is_none());
    assert_eq!(app.labels.get("sensor:a"), Some("Disco dati"));
    assert!(app.sensors[app.index["a"]].search.contains("disco dati"));
    let series = Pos2::new(80.0, y + GROUP_H + 2.5 * ROW_H);
    click(&ctx, &mut app, series, PointerButton::Primary);
    assert_eq!(app.open_series.len(), 1, "click on a series row must expand it");
}

#[test]
fn hidden_window_keeps_alert_and_tray_sensors_subscribed() {
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Gpu)).to_vec());
    app.conn = Conn::Connected;
    let last = |sent: &Receiver<ClientMessage>| {
        sent.try_iter()
            .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
            .last()
    };
    app.prefs.tray_sensor = Some("".into());
    app.refresh_tray();
    app.sync_subscription(true);
    assert_eq!(last(&sent), Some(vec![]));
    app.prefs.alerts.insert("b".into(), AlertThreshold { warn: Some(90.0), crit: None });
    app.prefs.tray_sensor = Some("c".into());
    app.refresh_tray();
    app.sync_subscription(true);
    assert_eq!(last(&sent), Some(vec!["b".to_string(), "c".to_string()]));
    app.on_message(ServerMessage::Tick { ts_ms: 0, values: [("b".to_string(), 95.0)].into() });
    let st = app.tray_state();
    assert_eq!((st.balloons.len(), st.icon.is_none()), (1, true));
    assert!(st.balloons[0].0.contains("S b") && st.balloons[0].0.contains("95"));
}

#[test]
fn compact_widget_toggle_restore_and_subscription() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    SCREEN.set(vec2(980.0, 680.0));
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    app.set_sensors(vec![
        desc("cpu.0.temp.package", SensorCategory::Cpu),
        desc("gpu.0.temp.core", SensorCategory::Gpu),
        desc("ram.0.load", SensorCategory::Memory),
    ]);
    app.conn = Conn::Connected;
    frame(&ctx, &mut app, vec![]);
    // Bottom status bar widget button (left of gear at x=954 in 980px viewport)
    let entered = (642..676).step_by(4).any(|y| {
        click(&ctx, &mut app, Pos2::new(918.0, y as f32), PointerButton::Primary);
        app.compact
    });
    assert!(entered, "widget button must enter compact mode");
    // Compact mode subscribes only to widget sensors (default CPU + GPU temps)
    app.sync_subscription(false);
    let sub = sent
        .try_iter()
        .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
        .last();
    assert_eq!(sub, Some(vec!["cpu.0.temp.package".to_string(), "gpu.0.temp.core".to_string()]));

    // Render compact widget at its actual logical size and click the top-right restore (X) button
    let spec = app.compact_spec();
    let wframe = |ctx: &egui::Context, app: &mut App, events: Vec<Event>| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(spec.size[0] as f32, spec.size[1] as f32))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| shell::App::ui(app, ui)).textures_delta.clear();
    };
    wframe(&ctx, &mut app, vec![]);
    let close_pos = Pos2::new(spec.size[0] as f32 - 20.0, 19.0);
    let ev = |pressed| Event::PointerButton {
        pos: close_pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for events in [vec![Event::PointerMoved(close_pos)], vec![ev(true)], vec![ev(false)], vec![]] {
        wframe(&ctx, &mut app, events);
    }
    assert!(!app.compact, "clicking widget X must restore normal mode");
}

#[test]
fn total_power_virtual_sensor_and_auto_record_subscription() {
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    let mk = |id: &str, cat: SensorCategory, unit: SensorUnit| SensorDescriptor {
        id: id.into(),
        device: "Dev".into(),
        name: id.into(),
        category: cat,
        unit,
        min_expected: 0.0,
        max_expected: 300.0,
    };
    app.set_sensors(vec![
        mk("cpu.0.power.package", SensorCategory::Cpu, SensorUnit::Watt),
        mk("gpu.0.power", SensorCategory::Gpu, SensorUnit::Watt),
        mk("gpu.0.load.core", SensorCategory::Gpu, SensorUnit::Percent),
    ]);
    app.conn = Conn::Connected;
    assert_eq!(app.total_power_idx, Some(0));
    let last = |sent: &Receiver<ClientMessage>| {
        sent.try_iter()
            .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
            .last()
    };
    // Visible: virtual sensor is never sent in Subscribe, its real components are.
    app.sync_subscription(false);
    let sub = last(&sent).expect("subscribe");
    assert!(!sub.iter().any(|id| id == TOTAL_POWER_ID));
    assert!(sub.contains(&"cpu.0.power.package".to_string()) && sub.contains(&"gpu.0.power".to_string()));
    // Minimized with tray = ui.total_power and auto_record = true: subscribes to power components + gpu load, never ui.total_power.
    app.prefs.tray_sensor = Some(TOTAL_POWER_ID.into());
    app.prefs.auto_record = true;
    app.refresh_tray();
    app.sync_subscription(true);
    let sub = last(&sent).expect("subscribe hidden");
    assert!(!sub.iter().any(|id| id == TOTAL_POWER_ID));
    assert!(sub.contains(&"cpu.0.power.package".to_string()));
    assert!(sub.contains(&"gpu.0.power".to_string()));
    assert!(sub.contains(&"gpu.0.load.core".to_string()));
    // Tick updates virtual total power stats and tray state.
    app.on_message(ServerMessage::Tick {
        ts_ms: 0,
        values: [("cpu.0.power.package".to_string(), 65.0), ("gpu.0.power".to_string(), 210.0)].into(),
    });
    let tp = &app.sensors[0];
    assert_eq!(
        (tp.stats.cur, tp.stats.min(), tp.stats.max(), tp.stats.avg()),
        (Some(275.0), Some(275.0), Some(275.0), Some(275.0))
    );
    let st = app.tray_state();
    assert_eq!(st.icon.as_ref().map(|(n, _, _)| *n), Some(275));
}

#[test]
fn favorites_hide_filtering_and_subscription() {
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
    app.conn = Conn::Connected;
    app.toggle_favorite("a");
    app.toggle_hidden("b");
    app.compute_view();
    assert_eq!(app.visible.len(), 2);
    assert!(!app.visible.iter().any(|&i| app.sensors[i].d.id == "b"));
    app.sync_subscription(false);
    let sub = sent
        .try_iter()
        .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
        .last()
        .unwrap();
    assert_eq!(sub, vec!["a".to_string(), "c".to_string()]);
    // Favorites pill shows only favorited (and non-hidden) sensors.
    app.pill = Pill::Fav;
    app.compute_view();
    assert_eq!(app.visible.len(), 1);
    assert_eq!(app.sensors[app.visible[0]].d.id, "a");
    // Show hidden makes hidden sensors reappear.
    app.pill = Pill::All;
    app.show_hidden = true;
    app.compute_view();
    assert_eq!(app.visible.len(), 3);
}

#[test]
fn dual_alerts_warn_and_crit_notifications() {
    let mut app = App::new(std::sync::Arc::new(|| {}));
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    app.set_sensors(vec![desc("a", SensorCategory::Cpu)]);
    app.set_alert("a", false, "70");
    app.set_alert("a", true, "90");
    assert_eq!(
        app.prefs.alerts.get("a"),
        Some(&AlertThreshold { warn: Some(70.0), crit: Some(90.0) })
    );
    let t0 = Instant::now();
    app.check_alert("a", 0, 75.0, t0);
    assert_eq!(app.balloons.len(), 1);
    assert!(!app.balloons[0].1.to_lowercase().contains("crit"));
    app.check_alert("a", 0, 95.0, t0 + Duration::from_secs(1));
    assert_eq!(app.balloons.len(), 2);
    assert!(app.balloons[1].1.to_lowercase().contains("crit"));
    // Jumping straight over both thresholds emits only the critical notification.
    app.clear_alerts("a");
    assert!(!app.prefs.alerts.contains_key("a"));
    app.set_alert("a", false, "70");
    app.set_alert("a", true, "90");
    app.balloons.clear();
    app.check_alert("a", 0, 95.0, t0 + Duration::from_secs(10));
    assert_eq!(app.balloons.len(), 1);
    assert!(app.balloons[0].1.to_lowercase().contains("crit"));
}

#[test]
fn refresh_cooldown_and_interval_resubscribe() {
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    app.set_sensors(vec![desc("a", SensorCategory::Cpu)]);
    app.conn = Conn::Connected;
    let t0 = Instant::now();
    assert!(app.request_refresh(t0));
    assert!(!app.request_refresh(t0 + Duration::from_secs(1)));
    assert!(app.request_refresh(t0 + Duration::from_secs(3)));
    let refreshes = sent.try_iter().filter(|m| matches!(m, ClientMessage::SensorsRefresh)).count();
    assert_eq!(refreshes, 2);

    app.sync_subscription(false);
    app.prefs.interval_ms = 500;
    app.sync_subscription(false);
    let intervals: Vec<u64> = sent
        .try_iter()
        .filter_map(|m| if let ClientMessage::Subscribe { interval_ms, .. } = m { Some(interval_ms) } else { None })
        .collect();
    assert_eq!(intervals, vec![1000, 500]);
}

#[test]
fn chart_panel_add_remove_subscription_and_history_cap() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    app.set_sensors(["a", "b", "c", "d", "e"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
    app.conn = Conn::Connected;
    for id in ["a", "b", "c", "d", "e"] {
        app.toggle_chart_sensor(id);
    }
    assert_eq!(app.chart_sensors.len(), MAX_CHART_SENSORS);
    assert!(!app.chart_sensors.iter().any(|id| id == "e"));
    // Collapse the group; charted sensors must remain subscribed!
    app.collapsed.insert(app.groups[0].key.clone());
    app.compute_view();
    assert!(app.visible.is_empty());
    app.sync_subscription(false);
    let sub = sent
        .try_iter()
        .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
        .last()
        .unwrap();
    assert_eq!(sub.len(), MAX_CHART_SENSORS);
    for k in 0..(CHART_HISTORY_LEN + 20) {
        app.on_message(ServerMessage::Tick { ts_ms: k as u64, values: [("a".to_string(), k as f64)].into() });
    }
    assert_eq!(app.chart_history["a"].len(), CHART_HISTORY_LEN);
    // Render chart panel frame without panic.
    app.prefs.alerts.insert("a".into(), AlertThreshold { warn: Some(70.0), crit: Some(90.0) });
    frame(&ctx, &mut app, vec![]);
    // Removing clears history.
    app.toggle_chart_sensor("a");
    assert!(!app.chart_history.contains_key("a"));
    assert_eq!(app.chart_sensors.len(), MAX_CHART_SENSORS - 1);
}

#[test]
fn horizontal_widget_spec_and_alpha() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut app = App::new(std::sync::Arc::new(|| {}));
    // Default labels have no path: renames below never touch the real `labels.json`.
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    app.prefs.widget_alpha = 179;
    app.prefs.widget_horizontal = true;
    app.set_sensors(vec![
        desc("cpu.0.temp.package", SensorCategory::Cpu),
        desc("gpu.0.temp.core", SensorCategory::Gpu),
    ]);
    app.compact = true;
    let spec2 = app.compact_spec();
    assert_eq!(spec2.alpha, 179);
    assert_eq!(spec2.size[1], WIDGET_HORIZ_H);
    assert!(spec2.size[0] >= 200.0 && spec2.size[0] < 320.0, "2x Celsius est={}", spec2.size[0]);
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(spec2.size[0] as f32, spec2.size[1] as f32))),
        ..Default::default()
    };
    ctx.run_ui(input, |ui| shell::App::ui(&mut app, ui)).textures_delta.clear();
    assert!(app.widget_horiz_w.is_some_and(|w| (160.0..320.0).contains(&w)), "2x Celsius measured={:?}", app.widget_horiz_w);

    // 4 sensors: 1 x Celsius + 3 x Percent (like the screenshot)
    let pct = |id: &str, cat: SensorCategory| SensorDescriptor { unit: SensorUnit::Percent, ..desc(id, cat) };
    app.widget_horiz_w = None;
    app.widget_horiz_sig.clear();
    app.set_sensors(vec![
        desc("cpu.0.temp.package", SensorCategory::Cpu),
        pct("cpu.0.load.total", SensorCategory::Cpu),
        pct("gpu.0.load.core", SensorCategory::Gpu),
        pct("ram.0.load", SensorCategory::Memory),
    ]);
    app.prefs.widget_sensors = Some(vec![
        "cpu.0.temp.package".into(),
        "cpu.0.load.total".into(),
        "gpu.0.load.core".into(),
        "ram.0.load".into(),
    ]);
    assert_eq!(app.widget_indices().len(), 4);
    for (i, v) in [64.0, 23.0, 88.0, 57.0].into_iter().enumerate() {
        app.sensors[i].stats.cur = Some(v);
    }
    let measure = |app: &mut App| {
        let spec = app.compact_spec();
        assert_eq!(spec.size[1], WIDGET_HORIZ_H);
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(spec.size[0] as f32, spec.size[1] as f32))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| shell::App::ui(app, ui)).textures_delta.clear();
        (spec.size[0], app.widget_horiz_w.unwrap_or_default())
    };
    // Default: short tags (CPU/CPU/GPU/RAM) before each value, still compact.
    assert!(app.prefs.widget_labels);
    let (est_l, meas_l) = measure(&mut app);
    assert!(est_l < 500.0, "4 sensors + labels est={est_l}");
    assert!((160.0..500.0).contains(&meas_l), "4 sensors + labels measured={meas_l}");
    assert!((est_l - meas_l).abs() < 60.0, "labels estimate {est_l} vs measured {meas_l}");
    // Without tags the widget shrinks back to the 0.6.0 width.
    app.prefs.widget_labels = false;
    app.widget_horiz_w = None;
    app.widget_horiz_sig.clear();
    let (est, meas) = measure(&mut app);
    assert!(est < 420.0, "4 sensors est={est}");
    assert!((160.0..420.0).contains(&meas) && meas < meas_l, "4 sensors measured={meas} (labels {meas_l})");
    // A short rename (<= 6 chars) replaces the derived tag; the measured width follows the content.
    app.prefs.widget_labels = true;
    app.labels.set("sensor:gpu.0.load.core", "3D").unwrap();
    let (_, meas_r) = measure(&mut app);
    assert!(meas_r <= meas_l + 4.0 && meas_r > meas, "renamed tag measured={meas_r}");
    assert_eq!(app.widget_tag(2), "3D");
    assert_eq!(app.widget_tag(1), "CPU");
    assert!(!app.compact_spec().click_through);
    app.prefs.widget_click_through = true;
    assert!(app.compact_spec().click_through);
}

#[test]
fn main_geometry_and_click_through_prefs() {
    let mut app = App::new(std::sync::Arc::new(|| {}));
    app.prefs = Prefs::default();
    assert_eq!(shell::App::main_geometry(&app), (None, None));
    shell::App::on_main_geometry(&mut app, [10, 20], [1000.0, 700.0]);
    assert_eq!(shell::App::main_geometry(&app), (Some([10, 20]), Some([1000.0, 700.0])));
    assert!(app.prefs_save_at.is_some(), "geometry changes are saved debounced");
    app.prefs_save_at = None;
    shell::App::on_main_geometry(&mut app, [10, 20], [1000.0, 700.0]);
    assert!(app.prefs_save_at.is_none(), "unchanged geometry must not schedule a write");
    shell::App::on_main_geometry(&mut app, [30, 40], [f64::NAN, 5.0]);
    assert_eq!(shell::App::main_geometry(&app), (Some([30, 40]), Some([1000.0, 700.0])));
    assert!(!app.prefs.widget_click_through);
    shell::App::on_toggle_click_through(&mut app);
    assert!(app.prefs.widget_click_through);
    shell::App::on_toggle_click_through(&mut app);
    assert!(!app.prefs.widget_click_through);
}

#[test]
fn toolbar_hidden_button_toggles_show_hidden() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    SCREEN.set(vec2(980.0, 680.0));
    let mut app = App::new(std::sync::Arc::new(|| {}));
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    app.collapsed.clear();
    app.set_sensors(["a", "b"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
    app.prefs.widget_sensors = Some(vec!["a".into()]);
    app.toggle_hidden("b");
    app.compute_view();
    assert_eq!(app.visible.len(), 1);
    frame(&ctx, &mut app, vec![]);
    // Bottom status bar right-to-left (980px viewport): gear (~954), widget (~918), refresh (~882), hidden (~846).
    let pos = (642..676).step_by(4).find_map(|y| {
        let p = Pos2::new(846.0, y as f32);
        click(&ctx, &mut app, p, PointerButton::Primary);
        app.show_hidden.then_some(p)
    });
    let pos = pos.expect("toolbar hidden button must toggle show_hidden on");
    app.compute_view();
    assert_eq!(app.visible.len(), 2);
    click(&ctx, &mut app, pos, PointerButton::Primary);
    assert!(!app.show_hidden, "clicking hidden button again must toggle show_hidden off");
    app.compute_view();
    assert_eq!(app.visible.len(), 1);
}

#[test]
fn group_and_sensor_reordering_persists_and_resets() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    SCREEN.set(vec2(980.0, 680.0));
    let mut app = App::new(std::sync::Arc::new(|| {}));
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    app.collapsed.clear();
    let mk = |id: &str, dev: &str, name: &str, cat: SensorCategory| SensorDescriptor {
        id: id.into(),
        device: dev.into(),
        name: name.into(),
        category: cat,
        unit: SensorUnit::Celsius,
        min_expected: 0.0,
        max_expected: 100.0,
    };
    let list = vec![
        mk("cpu.0.temp", "CPU0", "Pkg", SensorCategory::Cpu),
        mk("cpu.0.t0", "CPU0", "Core #0", SensorCategory::Cpu),
        mk("cpu.0.t1", "CPU0", "Core #1", SensorCategory::Cpu),
        mk("cpu.0.t2", "CPU0", "Core #2", SensorCategory::Cpu),
        mk("cpu.0.t3", "CPU0", "Core #3", SensorCategory::Cpu),
        mk("cpu.0.extra", "CPU0", "Extra", SensorCategory::Cpu),
        mk("gpu.0.temp", "GPU0", "Core", SensorCategory::Gpu),
        mk("storage.0.temp", "NVMe0", "Temp", SensorCategory::Storage),
    ];
    app.set_sensors(list.clone());
    app.prefs.widget_sensors = Some(vec!["gpu.0.temp".into()]);
    assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
        "Cpu|CPU0",
        "Gpu|GPU0",
        "Storage|NVMe0"
    ]);
    // Move GPU before CPU.
    app.move_group("Gpu|GPU0", "Cpu|CPU0");
    assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
        "Gpu|GPU0",
        "Cpu|CPU0",
        "Storage|NVMe0"
    ]);
    // Reorder items inside CPU group (move Extra before Pkg, and Series before Extra).
    app.move_item("Cpu|CPU0", "cpu.0.extra", "cpu.0.temp");
    assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), "cpu.0.extra");
    let series_key = item_order_key(&app.sensors, &app.groups[1].items[2]).to_owned();
    assert!(series_key.contains("Core"));
    app.move_item("Cpu|CPU0", &series_key, "cpu.0.extra");
    assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), series_key);
    // Verify compute_view() reflects new group & item ordering and renders cleanly with widget badge.
    let view = app.compute_view();
    assert!(matches!(view[0], Row::Group { g: 0, .. }));
    assert_eq!(app.groups[0].key, "Gpu|GPU0");
    frame(&ctx, &mut app, vec![]);
    // Reload sensors via set_sensors(): custom group and item ordering must persist.
    app.set_sensors(list);
    assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
        "Gpu|GPU0",
        "Cpu|CPU0",
        "Storage|NVMe0"
    ]);
    assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), series_key);
    // Reset item order and group order back to defaults.
    app.reset_item_order("Cpu|CPU0");
    assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), "cpu.0.temp");
    app.reset_group_order();
    assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
        "Cpu|CPU0",
        "Gpu|GPU0",
        "Storage|NVMe0"
    ]);
}

#[test]
fn drag_cancel_restores_original_order_and_settle_flash() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    SCREEN.set(vec2(980.0, 680.0));
    let mut app = App::new(std::sync::Arc::new(|| {}));
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    app.collapsed.clear();
    let mk = |id: &str, dev: &str, name: &str, cat: SensorCategory| SensorDescriptor {
        id: id.into(),
        device: dev.into(),
        name: name.into(),
        category: cat,
        unit: SensorUnit::Celsius,
        min_expected: 0.0,
        max_expected: 100.0,
    };
    app.set_sensors(vec![
        mk("cpu.0.temp", "CPU0", "Pkg", SensorCategory::Cpu),
        mk("cpu.0.extra", "CPU0", "Extra", SensorCategory::Cpu),
        mk("gpu.0.temp", "GPU0", "Core", SensorCategory::Gpu),
        mk("storage.0.temp", "NVMe0", "Temp", SensorCategory::Storage),
    ]);
    app.on_message(ServerMessage::Tick {
        ts_ms: 0,
        values: [("cpu.0.extra".to_string(), 55.0)].into(),
    });
    let now = Instant::now();
    // Group drag: live swap then cancel restores default empty group_order.
    let gdrag = DragState {
        kind: DragKind::Group("Gpu|GPU0".into()),
        orig_group_order: Vec::new(),
        orig_item_order: None,
        moved: true,
        grab_x: 100.0,
        grab_offset_y: 12.0,
        ghost_y: 160.0,
        line_y: None,
        started_at: now,
        last_frame: now,
    };
    let p_down = |pos| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    };
    assert!(app.apply_move_group("Gpu|GPU0", "Cpu|CPU0"));
    assert_eq!(app.groups[0].key, "Gpu|GPU0");
    app.dragging = Some(gdrag);
    frame(&ctx, &mut app, vec![p_down(Pos2::new(100.0, 160.0)), Event::PointerMoved(Pos2::new(110.0, 140.0))]);
    let taken = app.dragging.take().expect("drag stays active while primary button is down");
    app.cancel_drag(taken);
    assert!(app.prefs.group_order.is_empty());
    assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
        "Cpu|CPU0",
        "Gpu|GPU0",
        "Storage|NVMe0"
    ]);
    // Item drag: live swap then cancel restores default item order and removes empty key.
    let idrag = DragState {
        kind: DragKind::Item { group_key: "Cpu|CPU0".into(), item_key: "cpu.0.extra".into() },
        orig_group_order: Vec::new(),
        orig_item_order: Some(("Cpu|CPU0".into(), Vec::new())),
        moved: true,
        grab_x: 100.0,
        grab_offset_y: 10.0,
        ghost_y: 140.0,
        line_y: None,
        started_at: now,
        last_frame: now,
    };
    assert!(app.apply_move_item("Cpu|CPU0", "cpu.0.extra", "cpu.0.temp"));
    assert_eq!(item_order_key(&app.sensors, &app.groups[0].items[0]), "cpu.0.extra");
    app.dragging = Some(idrag);
    frame(&ctx, &mut app, vec![Event::PointerMoved(Pos2::new(120.0, 130.0))]);
    let taken = app.dragging.take().expect("item drag stays active while primary button is down");
    app.cancel_drag(taken);
    assert!(!app.prefs.item_order.contains_key("Cpu|CPU0"));
    assert_eq!(item_order_key(&app.sensors, &app.groups[0].items[0]), "cpu.0.temp");
    // Context-menu move sets settle_flash; rendering with active glow succeeds without panic.
    app.move_group("Gpu|GPU0", "Cpu|CPU0");
    assert!(matches!(app.settle_flash, Some((DragKind::Group(_), _))));
    frame(&ctx, &mut app, vec![]);
    app.move_item("Cpu|CPU0", "cpu.0.extra", "cpu.0.temp");
    assert!(matches!(app.settle_flash, Some((DragKind::Item { .. }, _))));
    frame(&ctx, &mut app, vec![]);
    // Rich tooltip renders cleanly with show_sensor_ids false and true.
    for show_id in [false, true] {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            show_row_tooltip(ui, "GPU Core Load", Some("gpu.0.load.core"), "", false, show_id);
        })
        .textures_delta
        .clear();
    }
}

#[test]
fn refresh_tray_fallback_chain() {
    let mut app = App::new(std::sync::Arc::new(|| {}));
    app.prefs = Prefs::default();
    let mk = |id: &str, cat: SensorCategory, unit: SensorUnit| SensorDescriptor {
        id: id.into(),
        device: "Dev".into(),
        name: id.into(),
        category: cat,
        unit,
        min_expected: 0.0,
        max_expected: 100.0,
    };
    fn tray_id(app: &App) -> Option<&str> {
        app.tray_idx.map(|i| app.sensors[i].d.id.as_str())
    }

    // 1. CPU package preferred over everything else.
    app.set_sensors(vec![
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("cpu.0.temp.other", SensorCategory::Cpu, SensorUnit::Celsius),
        mk("cpu.0.temp.tctl", SensorCategory::Cpu, SensorUnit::Celsius),
        mk("cpu.0.temp.package", SensorCategory::Cpu, SensorUnit::Celsius),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("cpu.0.temp.package"));

    // 2. Fallback to cpu.0.temp.tctl, then any Cpu+Celsius.
    app.set_sensors(vec![
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("cpu.0.temp.other", SensorCategory::Cpu, SensorUnit::Celsius),
        mk("cpu.0.temp.tctl", SensorCategory::Cpu, SensorUnit::Celsius),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("cpu.0.temp.tctl"));
    app.set_sensors(vec![
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("cpu.0.temp.other", SensorCategory::Cpu, SensorUnit::Celsius),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("cpu.0.temp.other"));

    // 3. Fallback to GPU temp (core -> gpu -> edge -> any Gpu+Celsius).
    app.set_sensors(vec![
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("gpu.0.temp.edge", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("gpu.0.temp.gpu", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("gpu.0.temp.core"));
    app.set_sensors(vec![
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("gpu.0.temp.edge", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("gpu.0.temp.gpu", SensorCategory::Gpu, SensorUnit::Celsius),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("gpu.0.temp.gpu"));
    app.set_sensors(vec![
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
        mk("gpu.0.temp.edge", SensorCategory::Gpu, SensorUnit::Celsius),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("gpu.0.temp.edge"));
    app.set_sensors(vec![
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("gpu.0.temp.other"));

    // 4. Fallback to CPU load (cpu.0.load.total -> any Cpu+Percent).
    app.set_sensors(vec![
        mk("cpu.0.load.core.0", SensorCategory::Cpu, SensorUnit::Percent),
        mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
    ]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("cpu.0.load.total"));
    app.set_sensors(vec![mk("cpu.0.load.core.0", SensorCategory::Cpu, SensorUnit::Percent)]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), Some("cpu.0.load.core.0"));

    // 5. None if none match.
    app.set_sensors(vec![mk("ram.0.load", SensorCategory::Memory, SensorUnit::Percent)]);
    app.refresh_tray();
    assert_eq!(tray_id(&app), None);
}

#[test]
fn usermode_banner_dismisses_for_session_only() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    SCREEN.set(vec2(640.0, 480.0));
    let mut app = App::new(std::sync::Arc::new(|| {}));
    app.prefs = Prefs::default();
    app.kernel = Some(KernelStatus::FallbackUserMode {
        reason: "PawnIO driver not installed".into(),
        hidden_sensors: vec!["CPU Temperatures".into(), "Motherboard Fans & Voltages".into()],
    });
    assert!(!app.usermode_banner_dismissed);
    frame(&ctx, &mut app, vec![]);
    // Close button is anchored on the right edge of the banner even at minimum window width (640 px).
    let dismissed = (10..42).step_by(4).any(|y| {
        click(&ctx, &mut app, Pos2::new(614.0, y as f32), PointerButton::Primary);
        app.usermode_banner_dismissed
    });
    assert!(dismissed, "clicking banner X must dismiss it for the current session");
    // Fresh App instance shows the banner again (not persisted in Prefs).
    let fresh = App::new(std::sync::Arc::new(|| {}));
    assert!(!fresh.usermode_banner_dismissed);
}

#[test]
fn changelog_init_and_modal_close_persists_version() {
    let dir = std::env::temp_dir().join(format!("hwax-ui-changelog-{}", std::process::id()));
    let path = dir.join("ui.json");
    let cur = env!("CARGO_PKG_VERSION");

    // Fresh install: does not open, saves current version.
    let mut app = App::new(std::sync::Arc::new(|| {}));
    assert!(!app.changelog_open);
    app.prefs = Prefs::default().with_path(path.clone());
    app.init_changelog(cur);
    assert!(!app.changelog_open);
    assert_eq!(app.prefs.last_seen_version.as_deref(), Some(cur));
    assert!(path.exists());

    // Upgrade from existing ui.json without last_seen_version: opens modal.
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let mut prefs = Prefs::default().with_path(path.clone());
    prefs.loaded_from_disk = true;
    prefs.last_seen_version = None;
    app.prefs = prefs;
    app.init_changelog(cur);
    assert!(app.changelog_open);

    // Closing modal via Esc updates last_seen_version and closes it.
    let ctx = egui::Context::default();
    theme::install(&ctx);
    SCREEN.set(vec2(980.0, 680.0));
    frame(&ctx, &mut app, vec![]);
    frame(
        &ctx,
        &mut app,
        vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
    );
    assert!(!app.changelog_open);
    assert_eq!(app.prefs.last_seen_version.as_deref(), Some(cur));
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains(&format!(r#""last_seen_version": "{cur}""#)));

    // Re-running init_changelog with the same version does not reopen.
    app.prefs.loaded_from_disk = true;
    app.init_changelog(cur);
    assert!(!app.changelog_open);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn localized_display_name_rename_precedence_search_and_series_key() {
    struct LangGuard(bool);
    impl Drop for LangGuard {
        fn drop(&mut self) {
            tr::set(if self.0 { Lang::En } else { Lang::It });
        }
    }
    let _guard = LangGuard(std::ptr::eq(tr(), &tr::EN));

    let mut app = App::new(std::sync::Arc::new(|| {}));
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    let mk = |id: &str, dev: &str, name: &str, cat: SensorCategory| SensorDescriptor {
        id: id.into(),
        device: dev.into(),
        name: name.into(),
        category: cat,
        unit: SensorUnit::Percent,
        min_expected: 0.0,
        max_expected: 100.0,
    };
    app.set_sensors(vec![
        mk("cpu.0.load.total", "Ryzen", "CPU Total Load", SensorCategory::Cpu),
        mk("cpu.0.load.core.0", "Ryzen", "CPU Thread #0 Load", SensorCategory::Cpu),
        mk("cpu.0.load.core.1", "Ryzen", "CPU Thread #1 Load", SensorCategory::Cpu),
        mk("cpu.0.load.core.2", "Ryzen", "CPU Thread #2 Load", SensorCategory::Cpu),
        mk("cpu.0.load.core.3", "Ryzen", "CPU Thread #3 Load", SensorCategory::Cpu),
    ]);
    let total_idx = app.index["cpu.0.load.total"];
    let series_key_before = app.groups[0]
        .items
        .iter()
        .find_map(|it| match it {
            Item::Series { key, .. } => Some(key.clone()),
            _ => None,
        })
        .expect("expected CPU Thread series");
    assert_eq!(series_key_before, "Cpu|Ryzen|CPU Thread Load");

    // Switch IT -> EN -> IT
    tr::set(Lang::It);
    app.refresh_virtual_labels();
    assert_eq!(app.display_name(total_idx).as_ref(), "Carico totale CPU");
    assert!(app.sensors[total_idx].search.contains("carico totale cpu"));
    assert!(app.sensors[total_idx].search.contains("cpu total load"));
    assert_eq!(tr().series_label("CPU Thread Load"), "Carico thread CPU");

    tr::set(Lang::En);
    app.refresh_virtual_labels();
    assert_eq!(app.display_name(total_idx).as_ref(), "CPU Total Load");
    assert!(!app.sensors[total_idx].search.contains("carico totale cpu"));
    assert!(app.sensors[total_idx].search.contains("cpu total load"));
    assert_eq!(tr().series_label("CPU Thread Load"), "CPU Thread Load");

    // User rename takes precedence over automatic translation in both languages
    app.labels.set(&sensor_key("cpu.0.load.total"), "Il mio carico").unwrap();
    tr::set(Lang::It);
    app.refresh_virtual_labels();
    assert_eq!(app.display_name(total_idx).as_ref(), "Il mio carico");
    tr::set(Lang::En);
    app.refresh_virtual_labels();
    assert_eq!(app.display_name(total_idx).as_ref(), "Il mio carico");

    // Series canonical key remains unchanged across language switches
    let series_key_after = app.groups[0]
        .items
        .iter()
        .find_map(|it| match it {
            Item::Series { key, .. } => Some(key.clone()),
            _ => None,
        })
        .expect("expected CPU Thread series after lang switch");
    assert_eq!(series_key_after, series_key_before);
}

#[test]
fn diagnostics_are_copied_while_the_window_is_hidden() {
    let ctx = egui::Context::default();
    let mut app = App::new(std::sync::Arc::new(|| {}));
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    app.diag_collect = Some(Instant::now());
    let commands = crate::shell::logic_only(&ctx, |ctx| shell::App::logic(&mut app, ctx, true));
    assert!(matches!(commands.as_slice(), [egui::OutputCommand::CopyText(t)] if !t.is_empty()));
    assert!(app.diag_collect.is_none());

    // Visible window: asked for before the ui pass, delivered with that pass.
    theme::install(&ctx);
    app.diag_collect = Some(Instant::now());
    shell::App::logic(&mut app, &ctx, false);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| shell::App::ui(&mut app, ui));
    out.textures_delta.clear();
    assert!(out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(_))));
}

#[test]
fn silent_service_is_shown_until_the_next_tick() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let mut app = App::new(std::sync::Arc::new(|| {}));
    let (tx, _sent) = std::sync::mpsc::channel();
    (app.tx, app.rx, app.prefs, app.labels) =
        (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
    app.set_sensors(vec![desc("a", SensorCategory::Cpu)]);
    app.conn = Conn::Connected;
    app.prefs.tray_sensor = Some("a".into());
    app.refresh_tray();
    let tick = || ServerMessage::Tick { ts_ms: 0, values: [("a".to_string(), 40.0)].into() };
    app.sync_subscription(true);
    app.on_message(tick());
    assert!(app.tray_state().icon.is_some());

    let limit = Duration::from_secs(15);
    assert!(app.ticks.check(Instant::now() + limit, Duration::from_secs(1)).is_none());
    assert!(app.ticks.stale() && app.tray_state().icon.is_none());
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.status_bar(ui));
    out.textures_delta.clear();
    assert!(format!("{:?}", out.shapes).contains(tr().not_responding));

    app.on_message(tick());
    assert!(!app.ticks.stale() && app.tray_state().icon.is_some());
}

#[test]
fn group_header_shows_the_port_and_same_model_disks_list_both() {
    use hwax_protocol::{DevicePort, PcieLink, PortBus, PortRoot};
    let mut app = App::new(std::sync::Arc::new(|| {}));
    (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
    let port = |id: &str, generation, root| DeviceInfo {
        id: id.into(),
        port: DevicePort {
            bus: PortBus::Pcie,
            link: Some(PcieLink { generation, width: 4, max_generation: generation, max_width: 4 }),
            gbps: None,
            root: Some(root),
        },
    };
    app.devices = vec![port("storage.1", 5, PortRoot::Cpu), port("storage.10", 4, PortRoot::Chipset)];
    app.set_sensors(
        ["storage.1.temp", "storage.1.life", "storage.10.temp", "cpu.0.load.total"]
            .map(|id| desc(id, if id.starts_with("cpu") { SensorCategory::Cpu } else { SensorCategory::Storage }))
            .to_vec(),
    );
    let of = |cat| app.groups.iter().find(|g| g.cat == Some(cat)).unwrap().port.as_str();
    assert_eq!(of(SensorCategory::Storage), "PCIe 5.0 x4 · CPU / PCIe 4.0 x4 · chipset");
    assert_eq!(of(SensorCategory::Cpu), "");
}
