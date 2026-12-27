//! The widgets the grigals apps share: buttons, switches, cards and rows, and the search over the rows of Settings.
//!
//! Source of truth: paste-history ui.rs kit. Change there first.
use crate::settings::{SIZE_LEAST, SIZE_MOST};
use crate::theme::{self, alpha, body, bold, icon_at, mix, pal, wide};
use crate::ui::{icon_button, symbol};
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Rect, Response, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use std::ops::RangeInclusive;

/// How a button looks: the one thing to press, or one of the others.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Primary,
    Secondary,
}

/// A button with words, and a symbol unless it is empty.
pub fn button(ui: &mut Ui, icon: &str, label: &str, look: Look, on: bool) -> bool {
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
        Look::Primary if hot => (mix(p.accent, Color32::WHITE, 0.14), p.on_accent(), p.accent),
        Look::Primary => (p.accent, p.on_accent(), Color32::from_white_alpha(46)),
        Look::Secondary if hot => (p.card_hover, p.text, alpha(p.accent, 120)),
        Look::Secondary => (p.card, p.text, p.line),
    };
    let fade = if on { 1.0 } else { 0.45 };
    let fg = fg.gamma_multiply(fade);
    ui.painter().rect(
        r,
        8.0,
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

/// A slider with its number in a box at its left: a filled track and a round thumb, dimmed when it does not apply.
/// `true` when it was moved.
pub fn slider<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: RangeInclusive<N>,
    suffix: &str,
) -> bool {
    let p = pal();
    let on = ui.is_enabled();
    let (least, most) = (range.start().to_f64(), range.end().to_f64());
    let was = value.to_f64();
    let (r, resp) = ui.allocate_exact_size(vec2(SLIDER, 30.0), Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::slider(on, was, ""));
    let (from, to) = (r.left() + THUMB, r.right() - THUMB);
    let mut now = was;
    if let Some(at) = resp.interact_pointer_pos().filter(|_| on) {
        let k = f64::from(((at.x - from) / (to - from)).clamp(0.0, 1.0));
        now = least + k * (most - least);
    }
    if resp.has_focus() && on {
        let step = ui.input(|i| {
            i64::from(i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp))
                - i64::from(
                    i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown),
                )
        });
        now = (now + step as f64).clamp(least, most);
    }
    if N::INTEGRAL {
        now = now.round();
    }
    if now != was {
        *value = N::from_f64(now);
    }
    let k = if most > least {
        ((now - least) / (most - least)) as f32
    } else {
        0.0
    };
    let fade = |c: Color32| if on { c } else { alpha(c, 90) };
    let x = from + (to - from) * k;
    let y = r.center().y;
    let track = |a: f32, b: f32| Rect::from_min_max(pos2(a, y - 2.0), pos2(b, y + 2.0));
    let paint = ui.painter();
    paint.rect_filled(
        track(r.left() + THUMB / 2.0, r.right() - THUMB / 2.0),
        2.0,
        fade(mix(p.solid, p.text, 0.18)),
    );
    paint.rect_filled(track(r.left() + THUMB / 2.0, x), 2.0, fade(p.accent));
    let hot = on && (resp.hovered() || resp.dragged() || resp.has_focus());
    if hot {
        paint.circle_filled(pos2(x, y), THUMB + 3.0, alpha(p.accent, 50));
    }
    paint.circle_filled(pos2(x, y), THUMB, fade(p.accent));
    paint.circle_stroke(pos2(x, y), THUMB, Stroke::new(2.0, fade(p.solid)));
    // The number, in a box of its own, at the left of the slider.
    let (b, _) = ui.allocate_exact_size(vec2(64.0, 30.0), Sense::hover());
    let text = if suffix.is_empty() {
        format!("{now}")
    } else {
        format!("{now} {suffix}")
    };
    let paint = ui.painter();
    paint.rect(
        b,
        8.0,
        fade(p.card),
        Stroke::new(1.0, fade(p.line)),
        StrokeKind::Inside,
    );
    paint.text(
        b.center(),
        egui::Align2::CENTER_CENTER,
        text,
        body(&p, 0.0),
        fade(p.text),
    );
    now != was
}

/// The width of a slider, and the radius of its thumb.
const SLIDER: f32 = 160.0;
const THUMB: f32 = 8.0;

pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let p = pal();
    let (r, mut resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let value = *on;
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), value, label)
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
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A row of choices where one is picked; true when another one is.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, items: &[(T, &str)]) -> bool {
    let p = pal();
    let words: Vec<_> = items
        .iter()
        .map(|i| {
            ui.painter()
                .layout_no_wrap(i.1.to_string(), body(&p, 0.0), Color32::PLACEHOLDER)
        })
        .collect();
    let total: f32 = words.iter().map(|g| g.size().x + 26.0).sum::<f32>() + 6.0;
    let (r, all) = ui.allocate_exact_size(vec2(total, 34.0), Sense::hover());
    let back = if p.dark {
        Color32::from_black_alpha(64)
    } else {
        alpha(Color32::from_rgb(30, 40, 70), 20)
    };
    ui.painter().rect_filled(r, 8.0, back);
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
            ui.painter().rect_filled(cell, 8.0, p.accent);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(cell, 8.0, p.card_hover);
        }
        let fg = if on { p.on_accent() } else { p.dim };
        ui.painter().galley(cell.center() - g.size() / 2.0, g, fg);
    }
    changed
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
        .rect(r, 8.0, p.well(), line, StrokeKind::Inside);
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
            .align(egui::Align2::LEFT_CENTER)
            .min_size(vec2(0.0, 34.0))
            .margin(Margin::ZERO)
            .hint_text(egui::RichText::new(hint).color(p.faint))
            .desired_width(inner.width()),
    )
}

/// A whole number between a smaller and a larger button; the number puts the usual one back. Right to left, as in
/// every settings row. `true` when it was changed.
pub fn stepper(ui: &mut Ui, v: &mut u8, range: RangeInclusive<u8>, usual: u8, name: &str) -> bool {
    let was = *v;
    ui.spacing_mut().item_spacing.x = 4.0;
    for (icon, what, to) in [
        (symbol::ADD, "Larger", was.saturating_add(1)),
        (symbol::REMOVE, "Smaller", was.saturating_sub(1)),
    ] {
        ui.add_enabled_ui(range.contains(&to), |ui| {
            if icon_button(ui, icon, &format!("{what} {name}"), false).clicked() {
                *v = to;
            }
        });
        if what == "Larger" && theme::chip(ui, &was.to_string(), false) {
            *v = usual;
        }
    }
    *v != was
}

/// The size of everything in the window as a share, 70 to 200 percent, a step of ten at a time; the number puts the
/// usual one back. Right to left, as in every settings row. `true` when it was changed.
pub fn size_stepper(ui: &mut Ui, zoom: &mut f32) -> bool {
    let was = (*zoom * 10.0).round() as i32 * 10;
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut to = was;
    for (icon, what, step) in [
        (symbol::ADD, "Larger", 10),
        (symbol::REMOVE, "Smaller", -10),
    ] {
        ui.add_enabled_ui((SIZE_LEAST..=SIZE_MOST).contains(&(was + step)), |ui| {
            if icon_button(ui, icon, &format!("{what} size"), false).clicked() {
                to = was + step;
            }
        });
        if step == 10 && theme::chip(ui, &format!("{was} %"), false) {
            to = 100;
        }
    }
    *zoom = to as f32 / 100.0;
    to != was
}

/// How far a download has come, from nothing to 1.
pub fn progress(ui: &mut Ui, k: f32) {
    let p = pal();
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(r, 3.0, p.card_hover);
    let fill = Rect::from_min_size(r.min, vec2(r.width() * k.clamp(0.0, 1.0), r.height()));
    ui.painter().rect_filled(fill, 3.0, p.accent);
}

// ---------------------------------------------------------------- cards and rows

/// A surface for what belongs together.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    padded(ui, 12, add)
}

/// A card with `up` above and below what is in it. Rows have that room in themselves.
fn padded<R>(ui: &mut Ui, up: i8, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal();
    let r = Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(16, up))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    // With the space between items, 8 points between cards.
    ui.add_space(2.0);
    r
}

/// A small heading over a card.
pub fn heading(ui: &mut Ui, text: &str) {
    let p = pal();
    // 20 above, with the space between items, and 8 below.
    ui.add_space(14.0);
    ui.label(
        egui::RichText::new(text)
            .font(bold(&p, -2.0))
            .color(p.faint),
    );
    ui.add_space(2.0);
}

/// A line of small print.
pub fn dim(ui: &mut Ui, text: impl Into<String>) -> Response {
    let p = pal();
    ui.label(
        egui::RichText::new(text)
            .font(body(&p, -2.0))
            .color(p.faint),
    )
}

/// A settings row: words on the left, the control on the right.
pub fn row(ui: &mut Ui, title: &str, about: &str, add: impl FnOnce(&mut Ui)) {
    if collecting(ui) {
        let found = Found {
            title: title.into(),
            about: about.into(),
            group: group_title(ui),
        };
        ui.data_mut(|d| {
            d.get_temp_mut_or_default::<Vec<Found>>(found_id())
                .push(found)
        });
        return;
    }
    let rect = if ui.stack().iter().any(|f| f.info.tags.contains(GROUP)) {
        if ui.min_rect().height() > 0.0 {
            line(ui);
        }
        ui.scope(|ui| row_words(ui, title, about, add))
            .response
            .rect
    } else {
        ui.scope(|ui| padded(ui, 0, |ui| row_words(ui, title, about, add)))
            .response
            .rect
    };
    show_if_sought(ui, title, rect);
}

/// A row with a switch in it. True when it was turned.
pub fn switch(ui: &mut Ui, on: &mut bool, title: &str, about: &str) -> bool {
    let mut changed = false;
    row(ui, title, about, |ui| {
        changed = toggle(ui, on, title).changed();
    });
    changed
}

fn row_words(ui: &mut Ui, title: &str, about: &str, add: impl FnOnce(&mut Ui)) {
    let p = pal();
    // At least 56 high with a hint under the title, 44 with the title alone.
    let high = if about.is_empty() { ROW_ALONE } else { ROW };
    ui.horizontal(|ui| {
        ui.set_min_height(high);
        let full = ui.available_width();
        let words = Layout::top_down(Align::Min).with_main_align(Align::Center);
        ui.allocate_ui_with_layout(vec2(wide(full), high), words, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            // The words as a block in the middle of the row, whatever the text size.
            let line = |font: egui::FontId| {
                ui.painter()
                    .layout_no_wrap(String::new(), font, p.text)
                    .size()
                    .y
            };
            let block = line(body(&p, 0.0))
                + if about.is_empty() {
                    0.0
                } else {
                    2.0 + line(body(&p, -2.0))
                };
            ui.add_space(((high - block) / 2.0).max(0.0));
            ui.label(egui::RichText::new(title).font(body(&p, 0.0)).color(p.text));
            if !about.is_empty() {
                ui.label(
                    egui::RichText::new(about)
                        .font(body(&p, -2.0))
                        .color(p.faint),
                );
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

/// How high a row is, with a hint under its title and without.
pub const ROW: f32 = 56.0;
pub const ROW_ALONE: f32 = 44.0;

/// Marks a card whose rows share it.
const GROUP: &str = "settings-group";

/// Settings rows that belong together: one card, with a line between the rows.
pub fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    if !title.is_empty() && !collecting(ui) {
        heading(ui, title);
    }
    let tag = || egui::UiStackInfo::default().with_tag_value(GROUP, title.to_string());
    if collecting(ui) {
        ui.scope_builder(UiBuilder::new().ui_stack_info(tag()), add);
        return;
    }
    padded(ui, 0, |ui| {
        let tag = tag();
        ui.scope_builder(UiBuilder::new().ui_stack_info(tag), add);
    });
}

/// What a shortcut is drawn as: the keys of a combination in caps with a weak "+" between them, and combinations that
/// are alternatives with a weak "/" between them. Each piece says whether it is a cap. `Plus` and `Comma` stand for
/// those keys, as they would be hard to tell from the signs between the caps.
pub fn key_pieces(spec: &str) -> Vec<(String, bool)> {
    let mut out = vec![];
    for (k, alt) in spec.split(" / ").enumerate() {
        if k > 0 {
            out.push(("/".to_string(), false));
        }
        if alt == "…" {
            out.push((alt.to_string(), false));
            continue;
        }
        for (j, key) in alt.split('+').enumerate() {
            if j > 0 {
                out.push(("+".to_string(), false));
            }
            let key = match key {
                "Plus" => "+",
                "Comma" => ",",
                other => other,
            };
            out.push((key.to_string(), true));
        }
    }
    out
}

/// The room between a cap and a sign.
const KEY_GAP: f32 = 6.0;

/// How wide `key_pieces` come out. `whole` is a text drawn as one cap.
fn key_widths(ui: &Ui, pieces: &[(String, bool)]) -> Vec<f32> {
    let p = pal();
    let font = body(&p, -2.0);
    pieces
        .iter()
        .map(|(t, cap)| {
            let w = ui
                .painter()
                .layout_no_wrap(t.clone(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x;
            if *cap { (w + 16.0).max(26.0) } else { w }
        })
        .collect()
}

/// How wide a shortcut is when drawn by `keys`.
pub fn keys_width(ui: &Ui, pieces: &[(String, bool)]) -> f32 {
    key_widths(ui, pieces).iter().sum::<f32>()
        + KEY_GAP * 2.0 * pieces.len().saturating_sub(1) as f32
}

/// A shortcut as caps: a rounded box with a fine border and a faint fill around each key.
pub fn keys(ui: &mut Ui, pieces: &[(String, bool)]) {
    let p = pal();
    let font = body(&p, -2.0);
    let widths = key_widths(ui, pieces);
    let all = keys_width(ui, pieces);
    let (r, _) = ui.allocate_exact_size(vec2(all, 24.0), Sense::hover());
    let mut x = r.left();
    for ((text, cap), w) in pieces.iter().zip(widths) {
        let box_ = Rect::from_min_size(pos2(x, r.top()), vec2(w, 24.0));
        if *cap {
            ui.painter().rect(
                box_,
                6.0,
                alpha(p.text, 12),
                Stroke::new(1.0, p.line),
                StrokeKind::Inside,
            );
        }
        let colour = if *cap { p.text } else { p.faint };
        ui.painter().text(
            box_.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font.clone(),
            colour,
        );
        x += w + KEY_GAP * 2.0;
    }
}

/// A line between two rows.
pub fn line(ui: &mut Ui) {
    let c = pal().line;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, Stroke::new(1.0, c));
}

// ---------------------------------------------------------------- looking for a setting

/// A settings row as the search sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub title: String,
    pub about: String,
    /// The name of the card it is in, if that card has one.
    pub group: String,
}

/// Marks an invisible pass that only lists the rows.
const COLLECT: &str = "settings-collect";

fn found_id() -> egui::Id {
    egui::Id::unique("settings-found")
}

fn sought_id() -> egui::Id {
    egui::Id::unique("settings-sought")
}

/// Whether this is the invisible pass that only lists the rows. What a page does besides showing rows (reading keys,
/// starting things) must wait for the real one.
pub fn collecting(ui: &Ui) -> bool {
    ui.stack().iter().any(|f| f.info.tags.contains(COLLECT))
}

fn group_title(ui: &Ui) -> String {
    ui.stack()
        .iter()
        .find_map(|f| f.info.tags.get_downcast::<String>(GROUP).cloned())
        .unwrap_or_default()
}

/// Runs `add` without drawing it or letting it be used, and gives the rows it would show.
pub fn rows_of(ui: &mut Ui, add: impl FnOnce(&mut Ui)) -> Vec<Found> {
    ui.data_mut(|d| d.remove::<Vec<Found>>(found_id()));
    let tag = egui::UiStackInfo::default().with_tag(COLLECT);
    let mut hidden = ui.new_child(UiBuilder::new().invisible().ui_stack_info(tag));
    add(&mut hidden);
    ui.data_mut(|d| d.remove_temp::<Vec<Found>>(found_id()))
        .unwrap_or_default()
}

/// Points out the row with this title the next time it is shown.
pub fn seek(ctx: &egui::Context, title: Option<&str>) {
    ctx.data_mut(|d| {
        d.remove::<(String, bool)>(sought_id());
        if let Some(t) = title {
            d.insert_temp(sought_id(), (t.to_string(), false));
        }
    });
}

fn show_if_sought(ui: &Ui, title: &str, rect: Rect) {
    let Some((sought, shown)) = ui.data(|d| d.get_temp::<(String, bool)>(sought_id())) else {
        return;
    };
    if sought != title {
        return;
    }
    ui.painter().rect_stroke(
        rect.expand(2.0),
        12.0,
        Stroke::new(2.0, pal().accent),
        StrokeKind::Inside,
    );
    if !shown {
        ui.scroll_to_rect(rect, Some(Align::Center));
        ui.data_mut(|d| d.insert_temp(sought_id(), (sought, true)));
    }
}

/// `true` when every word of `query` is somewhere in `texts`.
pub fn matches(query: &str, texts: &[&str]) -> bool {
    let all = texts.join(" ").to_lowercase();
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    !words.is_empty() && words.iter().all(|w| all.contains(w.as_str()))
}

// ---------------------------------------------------------------- updates

/// Where an update is, as the card and the banner tell it.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// Not looked for in this run; when it last was, if ever.
    Idle {
        last: Option<String>,
    },
    Checking,
    Latest,
    Available {
        version: String,
        can_download: bool,
    },
    Downloading {
        version: String,
        share: f32,
    },
    Installing {
        version: String,
    },
    Ready {
        version: String,
    },
    Failed(String),
}

/// What the person chose on the card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UpdateAct {
    Check,
    Download,
    Install,
    TryAgain,
    /// For a release that can't be installed from here.
    Open,
}

impl Update {
    /// The title and the line under it.
    pub fn words(&self, app: &str, current: &str) -> (String, String) {
        let here = format!("{app} {current}");
        match self {
            Update::Idle { last: None } => (here, "Not checked yet".into()),
            Update::Idle { last: Some(t) } => (here, format!("Last checked {t}")),
            Update::Checking => ("Checking\u{2026}".into(), String::new()),
            Update::Latest => ("You have the newest version".into(), here),
            Update::Available { version, .. } => (
                format!("{version} is available"),
                format!("You have {here}"),
            ),
            Update::Downloading { version, .. } => {
                (format!("Downloading {version}"), String::new())
            }
            Update::Installing { version } => (
                format!("Installing {version}"),
                format!("{app} closes and opens again by itself"),
            ),
            Update::Ready { version } => (
                format!("{version} is ready"),
                format!("Or it installs when you close {app}"),
            ),
            Update::Failed(e) => ("That didn't work".into(), e.clone()),
        }
    }

    /// The symbol and the colour of the medal.
    fn medal(&self) -> (&'static str, Color32) {
        let p = pal();
        match self {
            Update::Latest => (symbol::CHECK, p.ok),
            Update::Available { .. }
            | Update::Downloading { .. }
            | Update::Installing { .. }
            | Update::Ready { .. } => (symbol::DOWNLOAD, p.accent_text()),
            Update::Failed(_) => (symbol::WARN, p.warn),
            Update::Idle { .. } | Update::Checking => (symbol::SYNC, p.dim),
        }
    }

    /// The one button, and what it does; none while something is going on.
    fn button(&self) -> Option<(&'static str, &'static str, UpdateAct)> {
        match self {
            Update::Idle { .. } | Update::Latest => {
                Some((symbol::SYNC, "Check now", UpdateAct::Check))
            }
            Update::Available {
                can_download: true, ..
            } => Some((symbol::DOWNLOAD, "Download", UpdateAct::Download)),
            Update::Available { .. } => Some((symbol::OPEN, "Open", UpdateAct::Open)),
            Update::Ready { .. } => Some((symbol::SYNC, "Install now", UpdateAct::Install)),
            Update::Failed(_) => Some((symbol::SYNC, "Try again", UpdateAct::TryAgain)),
            Update::Checking | Update::Downloading { .. } | Update::Installing { .. } => None,
        }
    }
}

/// A round mark with a symbol in it.
pub fn medal(ui: &mut Ui, size: f32, icon: &str, colour: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    ui.painter()
        .circle_filled(r.center(), size / 2.0, alpha(colour, 40));
    icon_at(ui, r.center(), icon, size * 0.42, colour);
}

/// The state of an update, in the same words, medal and button in every app: the medal, a title with a line under
/// it, the button on the right and, while it downloads, the bar. The card is 56 points high with 8 points of padding above and below (see `pages::updates`); `banner`
/// makes it smaller for a bar above a page. The person's choice, if any.
pub fn update_card(
    ui: &mut Ui,
    app: &str,
    current: &str,
    state: &Update,
    banner: bool,
) -> Option<UpdateAct> {
    let p = pal();
    let (title, line) = state.words(app, current);
    let (icon, colour) = state.medal();
    let size = if banner { 32.0 } else { 40.0 };
    // On the page the title is as quiet as those of the rows below it; the banner has to stand out.
    let font = if banner { bold(&p, 2.0) } else { body(&p, 0.0) };
    let mut act = None;
    ui.horizontal(|ui| {
        medal(ui, size, icon, colour);
        let room = if state.button().is_some() { 190.0 } else { 0.0 };
        ui.allocate_ui_with_layout(
            vec2((ui.available_width() - room).max(160.0), size),
            Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // The words as a block beside the middle of the medal, whatever the text size.
                let high = |font: egui::FontId| {
                    ui.painter()
                        .layout_no_wrap(String::new(), font, p.text)
                        .size()
                        .y
                };
                let mut block = high(font.clone());
                if !line.is_empty() {
                    block += 2.0 + high(body(&p, -2.0));
                }
                ui.add_space(((size - block) / 2.0).max(0.0));
                ui.label(egui::RichText::new(title).font(font).color(p.text));
                if !line.is_empty() {
                    ui.label(
                        egui::RichText::new(line)
                            .font(body(&p, -2.0))
                            .color(p.faint),
                    );
                }
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some((icon, word, what)) = state.button()
                && button(ui, icon, word, Look::Primary, true)
            {
                act = Some(what);
            }
        });
    });
    if let Update::Downloading { share, .. } = state {
        ui.add_space(6.0);
        progress(ui, *share);
    }
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words every app uses for an update.
    #[test]
    fn updates_are_told_in_the_same_words() {
        let say = |u: Update| u.words("Finder", "0.6.0");
        let two = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            say(Update::Idle { last: None }),
            two("Finder 0.6.0", "Not checked yet")
        );
        let last = Some("22/12/2026 21:59".to_string());
        assert_eq!(
            say(Update::Idle { last }),
            two("Finder 0.6.0", "Last checked 22/12/2026 21:59")
        );
        assert_eq!(say(Update::Checking), two("Checking\u{2026}", ""));
        assert_eq!(
            say(Update::Latest),
            two("You have the newest version", "Finder 0.6.0")
        );
        let v = |s: &str| s.to_string();
        let up = Update::Available {
            version: v("0.7.0"),
            can_download: true,
        };
        assert_eq!(
            say(up.clone()),
            two("0.7.0 is available", "You have Finder 0.6.0")
        );
        assert_eq!(
            say(Update::Downloading {
                version: v("0.7.0"),
                share: 0.5
            }),
            two("Downloading 0.7.0", "")
        );
        let ready = Update::Ready {
            version: v("0.7.0"),
        };
        assert_eq!(
            say(ready.clone()),
            two("0.7.0 is ready", "Or it installs when you close Finder")
        );
        let failed = Update::Failed(v("No network"));
        assert_eq!(say(failed.clone()), two("That didn't work", "No network"));
        let act = |u: &Update| u.button().map(|b| (b.1, b.2));
        assert_eq!(act(&Update::Latest), Some(("Check now", UpdateAct::Check)));
        assert_eq!(act(&up), Some(("Download", UpdateAct::Download)));
        assert_eq!(act(&ready), Some(("Install now", UpdateAct::Install)));
        assert_eq!(act(&failed), Some(("Try again", UpdateAct::TryAgain)));
        assert_eq!(act(&Update::Checking), None);
    }

    #[test]
    fn every_word_has_to_be_there() {
        assert!(matches("start win", &["Start with Windows", "Waits"]));
        assert!(matches(" WAITS ", &["Start with Windows", "Waits"]));
        assert!(!matches("start mac", &["Start with Windows"]));
        assert!(!matches("  ", &["Start with Windows"]));
    }

    #[test]
    fn rows_are_listed_without_being_shown() {
        let ctx = egui::Context::default();
        let mut found = vec![];
        let mut ran = false;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            found = rows_of(ui, |ui| {
                group(ui, "Startup", |ui| {
                    row(ui, "One", "about one", |_| ran = true);
                    row(ui, "Two", "", |_| ran = true);
                });
                row(ui, "Three", "", |_| ran = true);
            });
        });
        assert!(!ran, "the controls must not be used");
        let said: Vec<_> = found
            .iter()
            .map(|f| (f.title.as_str(), f.about.as_str(), f.group.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("One", "about one", "Startup"),
                ("Two", "", "Startup"),
                ("Three", "", "")
            ]
        );
    }
}
