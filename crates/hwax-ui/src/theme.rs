use egui::epaint::text::{FontData, FontDefinitions};
use egui::{pos2, vec2, Color32, CornerRadius, FontFamily, FontId, Rect, Response, Sense, Stroke, TextStyle, Ui};
use hwax_protocol::SensorCategory;
use std::cell::Cell;
use std::sync::Arc;

pub const SEMIBOLD: &str = "semibold";

/// User preference; `System` follows the Windows app light/dark mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    System,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::Dark, ThemeChoice::Light, ThemeChoice::System];

    pub fn label(self) -> &'static str {
        crate::tr::tr().themes[self as usize]
    }

    pub fn key(self) -> &'static str {
        match self {
            ThemeChoice::Dark => "dark",
            ThemeChoice::Light => "light",
            ThemeChoice::System => "system",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == k)
    }
}

/// All hand-picked colours of the UI; `DARK` / `LIGHT` are the two instances.
pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_hi: Color32,
    pub line: Color32,
    pub text: Color32,
    pub text_soft: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub neutral: Color32,
    pub banner_bg: Color32,
    pub banner_title: Color32,
    pub banner_text: Color32,
    pub extreme: Color32,
    pub faint: Color32,
    pub hover: Color32,
    pub hover_stroke: Color32,
    pub active: Color32,
    pub sel_bg: Color32,
    pub sel_stroke: Color32,
    pub resize: Color32,
    /// Cpu, Gpu, Memory, Storage, Network, Motherboard.
    pub accents: [Color32; 6],
}

const fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub const DARK: Palette = Palette {
    bg: rgb(0x101216),
    surface: rgb(0x171a20),
    surface_hi: rgb(0x1e222a),
    line: rgb(0x262a33),
    text: rgb(0xe6e8ec),
    text_soft: rgb(0xc8ccd3),
    text_dim: rgb(0x9aa1ac),
    text_faint: rgb(0x676e79),
    ok: rgb(0x4ade80),
    warn: rgb(0xfbbf24),
    bad: rgb(0xf87171),
    neutral: rgb(0xa5adba),
    banner_bg: rgb(0x241d0e),
    banner_title: rgb(0xfcd36b),
    banner_text: rgb(0xc9b382),
    extreme: rgb(0x0b0d10),
    faint: rgb(0x14161b),
    hover: rgb(0x272c36),
    hover_stroke: rgb(0x363c48),
    active: rgb(0x303642),
    sel_bg: rgb(0x1d4ed8),
    sel_stroke: rgb(0x93c5fd),
    resize: rgb(0x1f232a),
    accents: [rgb(0x60a5fa), rgb(0x4ade80), rgb(0xc084fc), rgb(0xfbbf24), rgb(0x22d3ee), rgb(0xf87171)],
};

pub const LIGHT: Palette = Palette {
    bg: rgb(0xf5f6f8),
    surface: rgb(0xe9ecf1),
    surface_hi: rgb(0xe0e4ea),
    line: rgb(0xd3d8e0),
    text: rgb(0x1b1f27),
    text_soft: rgb(0x3a414d),
    text_dim: rgb(0x586070),
    text_faint: rgb(0x858c99),
    ok: rgb(0x15803d),
    warn: rgb(0xb45309),
    bad: rgb(0xdc2626),
    neutral: rgb(0x6b7280),
    banner_bg: rgb(0xfef3c7),
    banner_title: rgb(0x92400e),
    banner_text: rgb(0x854d0e),
    extreme: rgb(0xffffff),
    faint: rgb(0xeceff3),
    hover: rgb(0xdbe0e7),
    hover_stroke: rgb(0xc3c9d3),
    active: rgb(0xcdd3dc),
    sel_bg: rgb(0xbfdbfe),
    sel_stroke: rgb(0x1d4ed8),
    resize: rgb(0xe1e4ea),
    accents: [rgb(0x2563eb), rgb(0x16a34a), rgb(0x9333ea), rgb(0xb45309), rgb(0x0891b2), rgb(0xdc2626)],
};

thread_local! {
    static LIGHT_ON: Cell<bool> = const { Cell::new(false) };
}

/// Active palette (the UI is single-threaded; see `set_light`).
pub fn pal() -> &'static Palette {
    if LIGHT_ON.with(Cell::get) {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn is_light() -> bool {
    LIGHT_ON.with(Cell::get)
}

pub fn set_light(on: bool) {
    LIGHT_ON.with(|c| c.set(on));
}

/// Windows "app mode": `AppsUseLightTheme` (1 = light). `None` if unreadable.
pub fn system_light() -> Option<bool> {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            sub: *const u16,
            val: *const u16,
            flags: u32,
            ty: *mut u32,
            data: *mut u32,
            len: *mut u32,
        ) -> i32;
    }
    const HKCU: isize = 0x8000_0001_u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x10;
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (sub, val) = (w("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w("AppsUseLightTheme"));
    let (mut data, mut len) = (0u32, 4u32);
    // SAFETY: valid NUL-terminated UTF-16 strings and a 4-byte DWORD out buffer with matching length.
    let rc = unsafe {
        RegGetValueW(HKCU, sub.as_ptr(), val.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data, &mut len)
    };
    (rc == 0).then_some(data != 0)
}

pub fn accent(c: Option<SensorCategory>) -> Color32 {
    let p = pal();
    match c {
        None => p.neutral,
        Some(SensorCategory::Cpu) => p.accents[0],
        Some(SensorCategory::Gpu) => p.accents[1],
        Some(SensorCategory::Memory) => p.accents[2],
        Some(SensorCategory::Storage) => p.accents[3],
        Some(SensorCategory::Network) => p.accents[4],
        Some(SensorCategory::Motherboard) => p.accents[5],
    }
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Segoe UI from the OS (no bytes embedded in the exe); egui's bundled fonts stay as fallback.
fn fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), std::path::PathBuf::from).join("Fonts");
    let mut load = |key: &str, file: &str| {
        let bytes = std::fs::read(dir.join(file)).ok()?;
        defs.font_data.insert(key.into(), Arc::new(FontData::from_owned(bytes)));
        Some(key.to_string())
    };
    let regular = load("segoeui", "segoeui.ttf");
    let bold = load("seguisb", "seguisb.ttf").or_else(|| regular.clone());
    let fallback = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let family = |first: Option<String>| first.into_iter().chain(fallback.iter().cloned()).collect::<Vec<_>>();
    defs.families.insert(FontFamily::Proportional, family(regular));
    defs.families.insert(FontFamily::Name(SEMIBOLD.into()), family(bold));
    defs
}

/// Fonts plus both egui styles; the active one is picked with `ctx.set_theme`.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| style(s, &DARK));
    ctx.style_mut_of(egui::Theme::Light, |s| style(s, &LIGHT));
}

fn style(s: &mut egui::Style, p: &Palette) {
    s.text_styles = [
        (TextStyle::Small, FontId::proportional(11.5)),
        (TextStyle::Body, FontId::proportional(13.5)),
        (TextStyle::Button, FontId::proportional(13.5)),
        (TextStyle::Heading, semibold(16.0)),
        (TextStyle::Monospace, FontId::monospace(12.5)),
    ]
    .into();
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(10.0, 4.0);
    s.spacing.interact_size.y = 26.0;
    // Selectable labels sense clicks and would swallow row clicks / right-click menus.
    s.interaction.selectable_labels = false;
    let v = &mut s.visuals;
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.extreme;
    v.faint_bg_color = p.faint;
    v.override_text_color = None;
    v.selection.bg_fill = p.sel_bg;
    v.selection.stroke = Stroke::new(1.0, p.sel_stroke);
    let r = CornerRadius::same(6);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_dim);
    v.widgets.inactive.weak_bg_fill = p.surface_hi;
    v.widgets.inactive.bg_fill = p.surface_hi;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.inactive.corner_radius = r;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.hover_stroke);
    v.widgets.hovered.corner_radius = r;
    v.widgets.active.weak_bg_fill = p.active;
    v.widgets.active.corner_radius = r;
    v.widgets.open.corner_radius = r;
    // Resize handles stay discoverable but do not cut through group header rows.
    v.table.resize_stroke = Some(Stroke::new(1.0, p.resize));
}

/// Rounded filter pill with a count; filled with `color` when selected.
pub fn pill(ui: &mut Ui, label: &str, count: usize, selected: bool, color: Color32) -> Response {
    let pl = pal();
    let font = FontId::proportional(13.0);
    let text = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), pl.text);
    let num = ui.painter().layout_no_wrap(count.to_string(), FontId::proportional(11.0), pl.text);
    let size = vec2(text.size().x + num.size().x + 30.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let (fill, fg, num_fg) = match (selected, resp.hovered()) {
        (true, _) => (color.gamma_multiply(0.22), pl.text, color),
        (false, true) => (pl.surface_hi, pl.text, pl.text_dim),
        (false, false) => (Color32::TRANSPARENT, pl.text_dim, pl.text_faint),
    };
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(5),
        fill,
        Stroke::new(1.0, if selected { color.gamma_multiply(0.7) } else { pl.line }),
        egui::StrokeKind::Inside,
    );
    let y = rect.center().y;
    p.galley_with_override_text_color(pos2(rect.left() + 12.0, y - text.size().y / 2.0), text.clone(), fg);
    p.galley_with_override_text_color(
        pos2(rect.left() + 18.0 + text.size().x, y - num.size().y / 2.0 + 0.5),
        num,
        num_fg,
    );
    resp
}

/// Rounded choice chip (no count), accent-filled when selected.
pub fn chip(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let pl = pal();
    let text = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(13.0), pl.text);
    let (rect, resp) = ui.allocate_exact_size(vec2(text.size().x + 28.0, 26.0), Sense::click());
    let color = accent(Some(SensorCategory::Cpu));
    let (fill, fg) = match (selected, resp.hovered()) {
        (true, _) => (color.gamma_multiply(0.22), pl.text),
        (false, true) => (pl.surface_hi, pl.text),
        (false, false) => (Color32::TRANSPARENT, pl.text_dim),
    };
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(5),
        fill,
        Stroke::new(1.0, if selected { color.gamma_multiply(0.7) } else { pl.line }),
        egui::StrokeKind::Inside,
    );
    p.galley_with_override_text_color(pos2(rect.left() + 14.0, rect.center().y - text.size().y / 2.0), text, fg);
    resp
}

/// Small on/off switch followed by a label; clicking flips `on`.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let mut resp = toggle(ui, *on, label, true);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp
}

/// Switch showing `on` as given; the caller decides what a click does. Disabled = dimmed, no click.
pub fn toggle(ui: &mut Ui, on: bool, label: &str, enabled: bool) -> Response {
    let pl = pal();
    let text = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(13.0), pl.text_dim);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0 + 8.0 + text.size().x, 26.0), sense);
    let track = Rect::from_min_size(pos2(rect.left(), rect.center().y - 9.0), vec2(34.0, 18.0));
    let dim = if enabled { 1.0 } else { 0.45 };
    let p = ui.painter();
    p.rect_filled(
        track,
        CornerRadius::same(9),
        if on { accent(Some(SensorCategory::Cpu)) } else { pl.surface_hi }.gamma_multiply(dim),
    );
    let knob_x = if on { track.right() - 9.0 } else { track.left() + 9.0 };
    p.circle_filled(
        pos2(knob_x, track.center().y),
        6.5,
        if on { Color32::WHITE } else { pl.text_dim }.gamma_multiply(dim),
    );
    let fg = if enabled && (on || resp.hovered()) { pl.text } else { pl.text_dim };
    p.galley_with_override_text_color(pos2(track.right() + 8.0, rect.center().y - text.size().y / 2.0), text, fg);
    resp
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 4.0, color);
}

pub fn search_icon(ui: &Ui, at: egui::Pos2, color: Color32) {
    let p = ui.painter();
    p.circle_stroke(at, 5.0, Stroke::new(1.5, color));
    p.line_segment([at + vec2(3.6, 3.6), at + vec2(7.5, 7.5)], Stroke::new(1.8, color));
}

pub fn warn_icon(ui: &mut Ui, color: Color32) {
    let bg = pal().bg;
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    let c = r.center();
    let pts = vec![pos2(c.x, c.y - 7.0), pos2(c.x + 7.5, c.y + 6.0), pos2(c.x - 7.5, c.y + 6.0)];
    let p = ui.painter();
    p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    p.line_segment([pos2(c.x, c.y - 2.5), pos2(c.x, c.y + 1.5)], Stroke::new(1.6, bg));
    p.circle_filled(pos2(c.x, c.y + 3.8), 0.9, bg);
}

/// Painted icon button (egui's default fonts lack a gear glyph).
pub fn gear_button(ui: &mut Ui, active: bool) -> Response {
    let pl = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    let hot = resp.hovered() || active;
    if hot {
        ui.painter().rect_filled(rect, CornerRadius::same(5), pl.surface_hi);
    }
    let color = if hot { pl.text } else { pl.text_dim };
    let (p, c) = (ui.painter(), rect.center());
    p.circle_stroke(c, 4.6, Stroke::new(2.2, color));
    for k in 0..8 {
        let (s, co) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
        p.line_segment([c + vec2(co, s) * 6.0, c + vec2(co, s) * 8.2], Stroke::new(2.4, color));
    }
    resp
}

pub fn close_button(ui: &mut Ui) -> Response {
    let pl = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), pl.surface_hi);
    }
    let color = if resp.hovered() { pl.text } else { pl.text_dim };
    let (p, c) = (ui.painter(), rect.center());
    p.line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], Stroke::new(1.6, color));
    p.line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], Stroke::new(1.6, color));
    resp
}

/// Painted mini-widget (picture-in-picture) icon button.
pub fn widget_button(ui: &mut Ui, active: bool) -> Response {
    let pl = pal();
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 26.0), Sense::click());
    let hot = resp.hovered() || active;
    if hot {
        ui.painter().rect_filled(rect, CornerRadius::same(5), pl.surface_hi);
    }
    let color = if hot { pl.text } else { pl.text_dim };
    let (p, c) = (ui.painter(), rect.center());
    let outer = Rect::from_center_size(c, vec2(15.0, 12.0));
    p.rect_stroke(outer, CornerRadius::same(2), Stroke::new(1.5, color), egui::StrokeKind::Inside);
    let inner = Rect::from_min_max(outer.right_bottom() - vec2(7.5, 6.0), outer.right_bottom() - vec2(2.0, 2.0));
    p.rect_filled(inner, CornerRadius::same(1), color);
    resp
}

/// Settings section: small caption, then a bordered card holding `setting_row`s.
pub fn card(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let pl = pal();
    ui.add_space(14.0);
    ui.label(egui::RichText::new(title.to_uppercase()).font(semibold(11.5)).color(pl.text_faint));
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(pl.bg)
        .stroke(Stroke::new(1.0, pl.line))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(14, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        });
}

/// Card row: title and wrapped notes (text, color) on the left, `control` (about `w` wide) on the right.
/// Every row but the first draws a divider above itself.
pub fn setting_row(
    ui: &mut Ui,
    first: bool,
    title: &str,
    notes: &[(&str, Color32)],
    w: f32,
    control: impl FnOnce(&mut Ui),
) {
    let pl = pal();
    if !first {
        let r = ui.available_rect_before_wrap();
        ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, pl.line));
    }
    ui.add_space(11.0);
    ui.horizontal(|ui| {
        let text_w = (ui.available_width() - w - 16.0).max(140.0);
        ui.vertical(|ui| {
            ui.set_width(text_w);
            ui.spacing_mut().item_spacing.y = 3.0;
            if notes.is_empty() {
                ui.add_space(4.0);
            }
            ui.label(egui::RichText::new(title).font(semibold(13.5)).color(pl.text));
            for (n, c) in notes {
                ui.add(egui::Label::new(egui::RichText::new(*n).size(12.0).color(*c)).wrap());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(11.0);
}
