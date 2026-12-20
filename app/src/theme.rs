//! The look of every window: colours, the backdrop, the title bar and the small controls.
use crate::kit::Look as Kind;
use crate::ui::{icon_font, symbol};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Layout, Margin,
    Mesh, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
    ViewportCommand, pos2, vec2,
};
use std::sync::{PoisonError, RwLock};

pub const ACCENTS: [(&str, &str); 8] = [
    ("#5B8CFF", "Blue"),
    ("#3CCB9B", "Green"),
    ("#F2A65A", "Orange"),
    ("#E8618C", "Pink"),
    ("#9B7BFF", "Purple"),
    ("#39B8E6", "Light blue"),
    ("#E2C044", "Yellow"),
    ("#8A94A8", "Grey"),
];
pub const TITLE: f32 = 44.0;
/// The corners of a window, as Windows 11 rounds them.
pub const ROUND: u8 = 8;

/// What the colours and the text depend on. Set once per frame, from the settings; everything else is derived from it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub dark: bool,
    pub accent: Color32,
    /// How see-through the window is, in percent; `None` without glass behind it.
    pub tint: Option<u8>,
    /// The size of the text everything is derived from.
    pub size: f32,
}

/// The size of text when nothing else is chosen.
pub const SIZE: f32 = 14.0;

static LOOK: RwLock<Look> = RwLock::new(Look {
    dark: false,
    accent: rgb(0x5B8CFF),
    tint: None,
    size: SIZE,
});

pub fn look() -> Look {
    *LOOK.read().unwrap_or_else(PoisonError::into_inner)
}

/// Takes the accent, the glass and the size of text from the settings; true when one of them is another.
/// Whether the window is dark is told by `sync`.
pub fn set(accent: &str, tint: Option<u8>, size: u8) -> bool {
    let mut l = LOOK.write().unwrap_or_else(PoisonError::into_inner);
    let new = Look {
        accent: color(hex(accent).unwrap_or(0x5B8CFF)),
        tint,
        size: f32::from(size),
        ..*l
    };
    std::mem::replace(&mut *l, new) != new
}

/// Takes light or dark from the window that is about to be drawn.
pub fn sync(ui: &Ui) {
    let dark = ui.visuals().dark_mode;
    if look().dark != dark {
        LOOK.write().unwrap_or_else(PoisonError::into_inner).dark = dark;
    }
}

/// A colour written as #RRGGBB.
fn hex(s: &str) -> Option<u32> {
    let h = s.trim().strip_prefix('#')?;
    (h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(h, 16).ok())
        .flatten()
}

const fn rgb(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn color(rgb: u32) -> Color32 {
    self::rgb(rgb)
}

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    /// The size of text everything is derived from.
    pub size: f32,
    /// Of the window itself, and of what is on top of it.
    pub base: Color32,
    pub solid: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub line: Color32,
    pub edge: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub warn: Color32,
    pub ok: Color32,
}

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// The colours of the look that is set now.
pub fn pal() -> Pal {
    Pal::of(look())
}

impl Pal {
    pub fn of(look: Look) -> Pal {
        let Look {
            dark, accent, size, ..
        } = look;
        let rgb = Color32::from_rgb;
        let ink = if dark {
            Color32::WHITE
        } else {
            rgb(20, 28, 48)
        };
        let of = |d, l| if dark { d } else { l };
        Pal {
            dark,
            size,
            base: of(rgb(17, 19, 27), rgb(244, 246, 251)),
            solid: of(rgb(30, 33, 44), rgb(252, 253, 255)),
            text: of(rgb(240, 243, 250), rgb(24, 29, 42)),
            dim: of(rgb(176, 183, 200), rgb(82, 91, 112)),
            faint: of(rgb(138, 146, 166), rgb(112, 121, 142)),
            card: of(alpha(ink, 13), Color32::from_white_alpha(150)),
            card_hover: of(alpha(ink, 24), Color32::from_white_alpha(225)),
            line: alpha(ink, if dark { 20 } else { 24 }),
            edge: alpha(Color32::WHITE, if dark { 40 } else { 200 }),
            accent: of(accent, mix(accent, Color32::BLACK, 0.12)),
            danger: of(rgb(255, 112, 118), rgb(200, 46, 58)),
            warn: of(rgb(247, 190, 96), rgb(168, 104, 8)),
            ok: of(rgb(84, 214, 148), rgb(20, 138, 84)),
        }
    }

    pub fn soft(&self) -> Color32 {
        alpha(self.accent, if self.dark { 46 } else { 40 })
    }

    /// The accent, strong enough to read as text.
    pub fn accent_text(&self) -> Color32 {
        if self.dark {
            mix(self.accent, Color32::WHITE, 0.15)
        } else {
            mix(self.accent, Color32::BLACK, 0.35)
        }
    }

    /// Black or white, whichever reads better on the accent.
    pub fn on_accent(&self) -> Color32 {
        let c = self.accent;
        let l = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
        if l > 160.0 {
            Color32::from_rgb(12, 16, 28)
        } else {
            Color32::WHITE
        }
    }

    /// What to write and choose in.
    pub fn well(&self) -> Color32 {
        if self.dark {
            Color32::from_black_alpha(70)
        } else {
            Color32::from_white_alpha(200)
        }
    }
}

/// Text in the usual size, `d` points larger or smaller. Only -2, -1, 0, 2, 4 and 8 are used.
pub fn body(p: &Pal, d: f32) -> FontId {
    FontId::proportional(p.size + d)
}

/// The same in semibold.
pub fn bold(p: &Pal, d: f32) -> FontId {
    FontId::new(p.size + d, FontFamily::Name("bold".into()))
}

/// The text cursor stays lit instead of blinking. Set for `--demo`: CI's probe measures the window at rest, and with
/// software OpenGL two frames a second for the caret cost more CPU time than its whole budget.
pub static STEADY_CARET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn styles(ctx: &egui::Context) {
    let steady = STEADY_CARET.load(std::sync::atomic::Ordering::Relaxed);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let p = Pal::of(Look {
            dark: theme == egui::Theme::Dark,
            ..look()
        });
        ctx.style_mut_of(theme, |s| {
            style(s, &p);
            s.visuals.text_cursor.blink &= !steady;
        });
    }
}

fn style(s: &mut egui::Style, p: &Pal) {
    use egui::TextStyle::*;
    for (t, f) in [
        (Body, FontId::proportional(p.size)),
        (Button, FontId::proportional(p.size)),
        (Small, FontId::proportional(p.size - 2.0)),
        (Heading, bold(p, 8.0)),
        (Monospace, FontId::monospace(p.size - 0.5)),
    ] {
        s.text_styles.insert(t, f);
    }
    let v = &mut s.visuals;
    v.override_text_color = Some(p.text);
    v.weak_text_color = Some(p.faint);
    v.hyperlink_color = p.accent_text();
    v.selection.bg_fill = alpha(p.accent, 70);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.window_fill = p.solid;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_highlight_topmost = false;
    v.panel_fill = p.base;
    v.extreme_bg_color = p.well();
    v.text_edit_bg_color = Some(p.well());
    v.faint_bg_color = p.card;
    let dim = Color32::from_black_alpha(if p.dark { 110 } else { 45 });
    let shadow = |y, blur| egui::Shadow {
        offset: [0, y],
        blur,
        spread: 0,
        color: dim,
    };
    v.window_shadow = shadow(10, 32);
    v.popup_shadow = shadow(6, 22);
    v.slider_trailing_fill = true;
    let w = &mut v.widgets;
    for x in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        x.corner_radius = CornerRadius::same(8);
        x.expansion = 0.0;
        x.fg_stroke = Stroke::new(1.0, p.text);
    }
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    let plain = if p.dark {
        Color32::from_white_alpha(22)
    } else {
        Color32::from_white_alpha(190)
    };
    let hot = if p.dark {
        Color32::from_white_alpha(34)
    } else {
        alpha(p.accent, 28)
    };
    for (x, fill, line) in [
        (&mut w.inactive, plain, p.line),
        (&mut w.hovered, hot, alpha(p.accent, 120)),
        (&mut w.active, p.soft(), p.accent),
        (&mut w.open, hot, alpha(p.accent, 120)),
    ] {
        x.bg_fill = fill;
        x.weak_bg_fill = fill;
        x.bg_stroke = Stroke::new(1.0, line);
    }
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(12.0, 5.0);
    s.spacing.interact_size = vec2(36.0, 30.0);
    s.spacing.menu_margin = Margin::same(8);
    s.spacing.window_margin = Margin::same(18);
    s.spacing.combo_width = 150.0;
    s.spacing.scroll.floating = true;
    s.spacing.scroll.bar_width = 7.0;
    s.spacing.scroll.fade.strength = 0.0;
    s.animation_time = 0.08;
    s.interaction.selectable_labels = false;
}

// ---------------------------------------------------------------- the window

/// A soft round glow.
fn blob(center: Pos2, radius: f32, c: Color32) -> Shape {
    const N: u32 = 48;
    const RINGS: u32 = 6;
    let mut m = Mesh::default();
    m.colored_vertex(center, c);
    for ring in 1..=RINGS {
        let t = ring as f32 / RINGS as f32;
        let fade = (1.0 - t) * (1.0 - t) * (1.0 + 2.0 * t);
        let col = alpha(c, (c.a() as f32 * fade) as u8);
        for i in 0..N {
            let a = i as f32 / N as f32 * std::f32::consts::TAU;
            m.colored_vertex(center + vec2(a.cos(), a.sin()) * radius * t, col);
        }
    }
    for i in 0..N {
        m.add_triangle(0, 1 + i, 1 + (i + 1) % N);
    }
    for ring in 0..RINGS - 1 {
        for i in 0..N {
            let (a, b) = (1 + ring * N + i, 1 + ring * N + (i + 1) % N);
            m.add_triangle(a, b, a + N);
            m.add_triangle(b, b + N, a + N);
        }
    }
    Shape::mesh(m)
}

/// In a picture there is no desktop behind the glass; a soft wallpaper stands in for it.
pub fn wallpaper(ui: &Ui, r: Rect) {
    let rgb = Color32::from_rgb;
    let (a, b, d, e) = if ui.visuals().dark_mode {
        (
            rgb(20, 26, 58),
            rgb(96, 60, 190),
            rgb(20, 132, 170),
            alpha(rgb(224, 92, 150), 120),
        )
    } else {
        (
            rgb(176, 202, 246),
            rgb(206, 178, 250),
            rgb(160, 228, 236),
            alpha(rgb(224, 92, 150), 70),
        )
    };
    let (p, w, h) = (ui.painter(), r.width(), r.height());
    p.rect_filled(r, 0.0, a);
    for (x, y, size, c) in [
        (0.12, 0.2, 0.5, alpha(b, 235)),
        (0.85, 0.85, 0.55, alpha(d, 225)),
        (0.68, 0.0, 0.3, e),
    ] {
        p.add(blob(r.min + vec2(w * x, h * y), w * size, c));
    }
}

/// A soft glow in the corner and a bright edge, on top of the window's own colour.
pub fn glow(ui: &Ui, r: Rect, round: u8) {
    let p = pal();
    let light = alpha(p.accent, if p.dark { 24 } else { 18 });
    let at = r.left_top() + vec2(60.0, 0.0);
    let paint = ui.painter().with_clip_rect(r);
    paint.add(blob(at, r.width() * 0.45, light));
    paint.rect_stroke(
        r.shrink(0.5),
        round,
        Stroke::new(1.0, p.edge),
        StrokeKind::Inside,
    );
}

/// One of the buttons in a title bar.
pub fn caption(ui: &mut Ui, r: Rect, icon: &str, name: &str, red: bool) -> bool {
    let p = pal();
    let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
    mark_button(&resp, name);
    let hot = resp.hovered();
    if hot {
        let fill = if red {
            Color32::from_rgb(214, 50, 62)
        } else {
            p.card_hover
        };
        ui.painter().rect_filled(r, 7.0, fill);
    }
    let c = if red && hot { Color32::WHITE } else { p.dim };
    icon_at(ui, r.center(), icon, 10.0, c);
    resp.clicked()
}

pub fn image(ui: &Ui, id: egui::TextureId, r: Rect) {
    let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(id, r, all, Color32::WHITE);
}

/// The program's icon, from the smallest of its pictures that is at least `n` pixels wide (or the largest).
pub fn app_icon(n: usize) -> egui::IconData {
    let side = |h: &[u8]| if h[0] == 0 { 256 } else { usize::from(h[0]) };
    let pick = crate::glass::images()
        .filter(|(h, _)| side(h) >= n)
        .min_by_key(|(h, _)| side(h))
        .or_else(|| crate::glass::images().max_by_key(|(h, _)| side(h)));
    let decode = |png_bytes: &[u8]| {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png_bytes))
            .read_info()
            .ok()?;
        let mut rgba = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut rgba).ok()?;
        (info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight).then(
            || {
                rgba.truncate(info.buffer_size());
                egui::IconData {
                    rgba,
                    width: info.width,
                    height: info.height,
                }
            },
        )
    };
    pick.and_then(|(_, b)| decode(b)).unwrap_or_default()
}

/// The program's icon, from the picture closest to the pixels it covers, so it stays sharp at every size and scale.
pub fn logo(ui: &Ui, r: Rect) {
    let ppp = ui.ctx().pixels_per_point();
    let px = (r.width() * ppp).round().max(1.0) as usize;
    let id = egui::Id::unique(("logo", px));
    let ctx = ui.ctx();
    let texture = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id));
    let texture = texture.unwrap_or_else(|| {
        let icon = app_icon(px);
        let size = [icon.width as usize, icon.height as usize];
        let i = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
        let t = ctx.load_texture(format!("logo {px}"), i, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    // On whole pixels, so no pixel of it is smeared across two.
    let min = (r.min.to_vec2() * ppp).round() / ppp;
    let r = Rect::from_min_size(min.to_pos2(), Vec2::splat(px as f32 / ppp));
    image(ui, texture.id(), r);
}

/// The program's own title bar. True when the window is to be closed.
pub fn title_bar(ui: &mut Ui, bar: Rect) -> bool {
    let ctx = ui.ctx().clone();
    let large = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let drag = ui.interact(bar, ui.scope_id().with("title"), Sense::click_and_drag());
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!large));
    }
    let y = bar.center().y;
    let mark = Rect::from_center_size(pos2(bar.left() + 28.0, y), vec2(24.0, 24.0));
    logo(ui, mark);
    ui.painter().text(
        pos2(bar.left() + 48.0, y),
        Align2::LEFT_CENTER,
        "Finder",
        bold(&pal(), 0.0),
        pal().text,
    );
    let mut x = bar.right() - 4.0;
    let mut button = |ui: &mut Ui, icon: &str, name: &str, red: bool| {
        x -= 46.0;
        let r = Rect::from_min_size(pos2(x, bar.top() + 4.0), vec2(46.0, 34.0)).shrink(2.0);
        caption(ui, r, icon, name, red)
    };
    let close = button(ui, symbol::CLOSE, "Close", true);
    let icon = if large {
        symbol::RESTORE
    } else {
        symbol::MAXIMIZE
    };
    if button(ui, icon, if large { "Restore" } else { "Maximize" }, false) {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!large));
    }
    if button(ui, symbol::MINIMIZE, "Minimize", false) {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
    close
}

/// Which edge of the window this is, if any.
fn edge(r: Rect, at: Pos2) -> Option<egui::viewport::ResizeDirection> {
    use egui::viewport::ResizeDirection as D;
    const E: f32 = 5.0;
    let (left, right) = (at.x < r.left() + E, at.x > r.right() - E);
    let (top, bottom) = (at.y < r.top() + E, at.y > r.bottom() - E);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => D::NorthWest,
        (_, true, _, true) => D::SouthEast,
        (_, true, true, _) => D::NorthEast,
        (true, _, _, true) => D::SouthWest,
        (true, ..) => D::West,
        (_, true, ..) => D::East,
        (_, _, true, _) => D::North,
        (_, _, _, true) => D::South,
        _ => return None,
    })
}

/// Lets the window, which has no frame, be resized by its edges. The edges take the pointer before anything else.
pub fn resize_edges(ui: &mut Ui, r: Rect) {
    use egui::viewport::ResizeDirection as D;
    let ctx = ui.ctx().clone();
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(d) = ctx
        .input(|i| i.pointer.hover_pos())
        .and_then(|at| edge(r, at))
    else {
        return;
    };
    ctx.set_cursor_icon(match d {
        D::NorthWest | D::SouthEast => CursorIcon::ResizeNwSe,
        D::NorthEast | D::SouthWest => CursorIcon::ResizeNeSw,
        D::West | D::East => CursorIcon::ResizeHorizontal,
        D::North | D::South => CursorIcon::ResizeVertical,
    });
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
    }
}

/// What a page is on.
pub fn panel() -> egui::Frame {
    let p = pal();
    let fill = if p.dark {
        Color32::from_black_alpha(52)
    } else {
        Color32::from_white_alpha(120)
    };
    egui::Frame::new()
        .fill(fill)
        .stroke((1.0, p.line))
        .corner_radius(14)
}

// ---------------------------------------------------------------- small controls

fn mark_button(r: &Response, name: &str) {
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
}

pub fn icon_at(ui: &Ui, at: Pos2, icon: &str, size: f32, c: Color32) {
    ui.painter()
        .text(at, Align2::CENTER_CENTER, icon, icon_font(size), c);
}

/// One line of text, cut short where there is no room; `at` is its left middle.
pub fn one_line(ui: &Ui, at: Pos2, text: &str, font: FontId, c: Color32, width: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    let g = ui.painter().layout_job(job);
    ui.painter().galley(at - vec2(0.0, g.size().y / 2.0), g, c);
}

/// A button with words, and a symbol unless it is empty.
pub fn button(ui: &mut Ui, icon: &str, label: &str, look: Kind, on: bool) -> bool {
    let p = pal();
    let g = ui
        .painter()
        .layout_no_wrap(label.to_string(), bold(&p, 0.0), Color32::PLACEHOLDER);
    let iw = if icon.is_empty() { 0.0 } else { 23.0 };
    let sense = if on { Sense::click() } else { Sense::hover() };
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + iw + 28.0, 34.0), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, label));
    let on = on && ui.is_enabled();
    let hot = on && (resp.hovered() || resp.has_focus());
    let (fill, fg, line) = match look {
        Kind::Primary if hot => (mix(p.accent, Color32::WHITE, 0.14), p.on_accent(), p.accent),
        Kind::Primary => (p.accent, p.on_accent(), Color32::from_white_alpha(46)),
        Kind::Secondary if hot => (p.card_hover, p.text, alpha(p.accent, 120)),
        Kind::Secondary => (p.card, p.text, p.line),
    };
    let fade = if on { 1.0 } else { 0.45 };
    let fg = fg.gamma_multiply(fade);
    ui.painter().rect(
        r,
        9.0,
        fill.gamma_multiply(fade),
        Stroke::new(1.0, line),
        StrokeKind::Inside,
    );
    let mut x = r.left() + 14.0;
    if !icon.is_empty() {
        icon_at(ui, pos2(x + 7.0, r.center().y), icon, 14.0, fg);
        x += iw;
    }
    ui.painter()
        .galley(pos2(x, r.center().y - g.size().y / 2.0), g, fg);
    resp.clicked()
}

/// For the sliders in this part of a page.
pub fn slider(ui: &mut Ui) {
    let p = pal();
    let v = ui.visuals_mut();
    v.selection.bg_fill = p.accent;
    let w = &mut v.widgets;
    for x in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        x.bg_fill = mix(p.solid, p.text, 0.14);
        x.fg_stroke = Stroke::new(2.0, p.accent);
    }
}

pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let p = pal();
    let (r, mut resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let value = *on;
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), value, name)
    });
    let t = ui.ctx().animate_bool(resp.id, *on);
    let off = if p.dark {
        Color32::from_white_alpha(34)
    } else {
        alpha(Color32::from_rgb(30, 40, 70), 46)
    };
    let paint = ui.painter();
    paint.rect_filled(r, 12.0, off);
    paint.rect_filled(r, 12.0, p.accent.gamma_multiply(t));
    if resp.has_focus() {
        paint.rect_stroke(
            r.expand(2.0),
            14.0,
            Stroke::new(1.5, p.accent),
            StrokeKind::Outside,
        );
    }
    let x = egui::lerp(r.left() + 12.0..=r.right() - 12.0, t);
    let knob = match (*on, p.dark) {
        (true, _) => p.on_accent(),
        (_, true) => p.text,
        _ => Color32::WHITE,
    };
    paint.circle_filled(pos2(x, r.center().y), 8.0, knob);
    resp
}

/// A row of choices where one is picked; true when another one is.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, items: &[(T, &str)]) -> bool {
    let p = pal();
    let words: Vec<_> = items
        .iter()
        .map(|i| {
            let font = body(&p, 0.0);
            ui.painter()
                .layout_no_wrap(i.1.to_string(), font, Color32::PLACEHOLDER)
        })
        .collect();
    let total: f32 = words.iter().map(|g| g.size().x + 26.0).sum::<f32>() + 6.0;
    let (r, all) = ui.allocate_exact_size(vec2(total, 34.0), Sense::hover());
    let back = if p.dark {
        Color32::from_black_alpha(64)
    } else {
        alpha(Color32::from_rgb(30, 40, 70), 20)
    };
    ui.painter().rect_filled(r, 9.0, back);
    let mut x = r.left() + 3.0;
    let mut changed = false;
    for (g, (v, name)) in words.into_iter().zip(items) {
        let w = g.size().x + 26.0;
        let cell = Rect::from_min_size(pos2(x, r.top() + 3.0), vec2(w, 28.0));
        x += w;
        let resp = ui.interact(cell, all.id.with(*name), Sense::click());
        let on = *value == *v;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
        if resp.clicked() && !on {
            *value = *v;
            changed = true;
        }
        if on {
            ui.painter().rect_filled(cell, 7.0, p.accent);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(cell, 7.0, p.card_hover);
        }
        let fg = if on { p.on_accent() } else { p.dim };
        ui.painter().galley(cell.center() - g.size() / 2.0, g, fg);
    }
    changed
}

/// A colour to choose.
pub fn swatch(ui: &mut Ui, rgb: &str, name: &str, chosen: bool) -> bool {
    let p = pal();
    let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, name));
    let c = hex(rgb).map_or(p.accent, color);
    ui.painter().circle_filled(r.center(), 10.0, c);
    if chosen || resp.has_focus() {
        let ink = if chosen { p.text } else { p.accent };
        ui.painter()
            .circle_stroke(r.center(), 13.5, Stroke::new(2.0, ink));
    }
    resp.on_hover_text(name).clicked()
}

/// A pill that says what to list.
pub fn chip(ui: &mut Ui, text: &str, on: bool) -> bool {
    let p = pal();
    let g = ui
        .painter()
        .layout_no_wrap(text.to_string(), body(&p, -1.0), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 22.0, 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, text));
    let (fill, line, fg) = if on {
        (p.accent, Color32::TRANSPARENT, p.on_accent())
    } else if resp.hovered() || resp.has_focus() {
        (p.card_hover, p.line, p.text)
    } else {
        (p.card, p.line, p.dim)
    };
    ui.painter()
        .rect(r, 14.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    ui.painter().galley(r.center() - g.size() / 2.0, g, fg);
    resp.clicked()
}

/// An entry in the list at the side.
pub fn nav(ui: &mut Ui, icon: &str, label: &str, count: Option<String>, on: bool) -> Response {
    let p = pal();
    let bare = no_words(ui);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    if on {
        ui.painter().rect_filled(r, 9.0, p.soft());
        let bar = Rect::from_center_size(pos2(r.left() + 1.5, r.center().y), vec2(3.0, 16.0));
        ui.painter().rect_filled(bar, 2.0, p.accent);
    } else if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, 9.0, p.card_hover);
    }
    let y = r.center().y;
    let tint = if on { p.accent } else { p.dim };
    icon_at(ui, pos2(r.left() + 22.0, y + 1.0), icon, 15.0, tint);
    if bare {
        return resp.on_hover_text(match count {
            Some(n) => format!("{label} ({n})"),
            None => label.into(),
        });
    }
    let mut end = r.right() - 10.0;
    if let Some(n) = count {
        let t = ui.painter().text(
            pos2(r.right() - 12.0, y),
            Align2::RIGHT_CENTER,
            n,
            body(&p, -2.0),
            p.faint,
        );
        end = t.left() - 8.0;
    }
    let (font, ink) = if on {
        (bold(&p, 0.0), p.text)
    } else {
        (body(&p, 0.0), p.dim)
    };
    let x = r.left() + 40.0;
    one_line(ui, pos2(x, y), label, font, ink, end - x);
    resp
}

/// The least width of a window that has a list at its side, and one that has room for its words.
pub const SIDE_LEAST: f32 = 480.0;
const SIDE_WORDS: f32 = 720.0;

/// Whether the list at the side shows its symbols only, as chosen or for lack of room.
pub fn side_narrow(chosen: bool, room: f32) -> bool {
    chosen || room < SIDE_WORDS
}

pub fn side_panel(id: &'static str, narrow: bool) -> egui::Panel {
    egui::Panel::left(id)
        .frame(egui::Frame::new().inner_margin(Margin {
            left: 12,
            right: 8,
            top: 4,
            bottom: 12,
        }))
        .exact_size(if narrow { 64.0 } else { 212.0 })
        .resizable(false)
        .show_separator_line(false)
}

/// Makes the list at the side wide or narrow; not there when only one of them is possible.
pub fn side_button(ui: &mut Ui, narrow: &mut bool, room: f32) {
    if room < SIDE_WORDS {
        return;
    }
    let tip = if *narrow {
        "Expand the list"
    } else {
        "Collapse to symbols"
    };
    let (r, resp) = ui.allocate_exact_size(vec2(44.0, 36.0), Sense::click());
    mark_button(&resp, tip);
    let p = pal();
    let hot = resp.hovered() || resp.has_focus();
    if hot {
        ui.painter().rect_filled(r, 9.0, p.card_hover);
    }
    let c = if hot { p.text } else { p.dim };
    icon_at(ui, r.center(), symbol::LIST, 15.0, c);
    if resp.on_hover_text(tip).clicked() {
        *narrow = !*narrow;
    }
}

/// Whether a list is too narrow for words.
pub fn no_words(ui: &Ui) -> bool {
    ui.available_width() < 60.0
}

/// A small heading in the list at the side.
pub fn nav_heading(ui: &mut Ui, text: &str) {
    if no_words(ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
        let x = r.x_range().shrink(10.0);
        ui.painter().hline(x, r.center().y, (1.0, pal().line));
        return;
    }
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.add_space(10.0);
        let p = pal();
        ui.label(
            egui::RichText::new(text)
                .font(bold(&p, -1.0))
                .color(p.faint),
        );
    });
}

/// The frame of a place to write in.
pub fn well(ui: &Ui, r: Rect, focused: bool) {
    let p = pal();
    let line = if focused {
        Stroke::new(1.5, alpha(p.accent, 190))
    } else {
        Stroke::new(1.0, p.line)
    };
    ui.painter()
        .rect(r, 10.0, p.well(), line, StrokeKind::Inside);
}

/// A place to write in, with a symbol in front.
pub fn field(ui: &mut Ui, text: &mut String, icon: &str, hint: &str, width: f32) -> Response {
    let p = pal();
    let (r, outer) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
    let id = outer.id.with("field");
    let focused = ui.memory(|m| m.has_focus(id));
    well(ui, r, focused);
    let tint = if focused { p.accent } else { p.faint };
    icon_at(ui, pos2(r.left() + 19.0, r.center().y), icon, 14.0, tint);
    let inner = Rect::from_min_max(r.min + vec2(36.0, 0.0), r.max - vec2(12.0, 0.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .frame(egui::Frame::NONE)
            .align(Align2::LEFT_CENTER)
            .min_size(vec2(0.0, 34.0))
            .margin(Margin::ZERO)
            .hint_text(egui::RichText::new(hint).color(p.faint))
            .desired_width(inner.width()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_pictures_decode() {
        for (n, want) in [
            (1, 16),
            (16, 16),
            (30, 32),
            (64, 64),
            (100, 128),
            (256, 256),
            (900, 256),
        ] {
            let icon = app_icon(n);
            assert_eq!((icon.width, icon.height), (want, want), "{n}");
            assert_eq!(icon.rgba.len(), (want * want * 4) as usize);
            assert!(icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
            assert!(icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
        }
    }

    #[test]
    fn the_look_says_when_it_changes() {
        // One test, as the look is shared by every test in this program.
        assert!(set("#3CCB9B", Some(40), 16));
        assert!(!set("#3CCB9B", Some(40), 16));
        let p = pal();
        assert_eq!((p.size, look().tint), (16.0, Some(40)));
        assert!(set("nonsense", None, 14));
        assert_eq!((look().accent, look().size), (rgb(0x5B8CFF), SIZE));

        // Every size is derived from the one size: Body = size, Small = size - 2, Mono = size - 0.5, Heading = size + 8.
        for size in [12u8, 14, 20] {
            set("#5B8CFF", None, size);
            let ctx = egui::Context::default();
            styles(&ctx);
            for theme in [egui::Theme::Light, egui::Theme::Dark] {
                let s = ctx.style_of(theme);
                let n = f32::from(size);
                let of = |t: egui::TextStyle| s.text_styles[&t].size;
                assert_eq!(
                    [
                        of(egui::TextStyle::Body),
                        of(egui::TextStyle::Button),
                        of(egui::TextStyle::Small),
                        of(egui::TextStyle::Monospace),
                        of(egui::TextStyle::Heading),
                    ],
                    [n, n, n - 2.0, n - 0.5, n + 8.0]
                );
            }
        }
        set("#5B8CFF", None, 14);
    }

    #[test]
    fn reads_colours() {
        assert_eq!(hex(" #5b8cff "), Some(0x5B8CFF));
        for bad in ["", "5B8CFF", "#5B8CF", "#5B8CFG", "#+B8CFF", "#é8CFF"] {
            assert_eq!(hex(bad), None, "{bad}");
        }
        assert!(ACCENTS.iter().all(|a| hex(a.0).is_some()));
    }
    #[test]
    fn finds_the_edges() {
        use egui::viewport::ResizeDirection as D;
        let r = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 80.0));
        assert!(matches!(edge(r, pos2(1.0, 1.0)), Some(D::NorthWest)));
        assert!(matches!(edge(r, pos2(99.0, 1.0)), Some(D::NorthEast)));
        assert!(matches!(edge(r, pos2(99.0, 79.0)), Some(D::SouthEast)));
        assert!(matches!(edge(r, pos2(50.0, 79.0)), Some(D::South)));
        assert!(edge(r, pos2(50.0, 40.0)).is_none());
    }
}
