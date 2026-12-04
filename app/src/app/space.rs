//! The page that shows what takes up space: folders and files, largest first, as a list or as blocks.
use super::options::{PAGE, back};
use super::{App, Dialog};
use crate::engine::Engine;
use crate::shell;
use crate::space::{Row, Sizes, View, blocks, search};
use crate::theme::{self, alpha, bold, mix, pal};
use crate::ui::{compact_menu, icon_button, menu_item, symbol};
use eframe::egui::{
    self, Align, Align2, FontId, Key, Layout, Modifiers, Rect, Response, Sense, Stroke, StrokeKind,
    pos2, vec2,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ROW: f32 = 40.0;
/// More blocks than these can't be told apart.
const MOST_BLOCKS: usize = 80;
/// How often a list that changes by itself may do so.
const PAUSE: Duration = Duration::from_secs(5);

type Answer = (Arc<Sizes>, View);

/// What the page remembers, also while something else is shown.
#[derive(Default)]
pub(super) struct Page {
    trail: Vec<String>,
    /// Another place was asked for.
    moved: bool,
    again: bool,
    begun: bool,
    sizes: Option<Arc<Sizes>>,
    view: Option<Arc<View>>,
    shown_at: Option<Instant>,
    working: Option<Arc<Mutex<Option<Answer>>>>,
}

/// What was asked for with a row.
enum Ask {
    Into(String),
    Open(String),
    Show(String),
    Search(String),
    Copy(String),
    Recycle(String),
    Properties(String),
}

fn share(part: u64, all: u64) -> f32 {
    if all == 0 {
        0.0
    } else {
        (part as f64 / all as f64) as f32
    }
}

fn percent(part: u64, all: u64) -> String {
    let v = share(part, all) * 100.0;
    match v {
        _ if part == 0 => "0%".into(),
        v if v < 0.1 => "<0.1%".into(),
        v if v < 9.95 => format!("{v:.1}%"),
        v => format!("{v:.0}%"),
    }
}

fn files(n: u64) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{} files", shell::thousands(n))
    }
}

fn symbol_of(r: &Row, top: bool) -> &'static str {
    match (r.dir, top) {
        (true, true) => symbol::DRIVE,
        (true, false) => symbol::FOLDER,
        _ => symbol::DOCUMENT,
    }
}

impl Page {
    fn go(&mut self, trail: Vec<String>) {
        self.trail = trail;
        self.moved = true;
    }

    /// Frees what is only needed while the page is shown.
    fn leave(&mut self) {
        self.sizes = None;
        self.again = true;
    }

    /// Takes over what was worked out, and asks for more when the place or the index is another one.
    fn keep_up(&mut self, e: &Arc<Engine>, ctx: &egui::Context) {
        let ready = self.working.as_ref().and_then(|w| w.lock().take());
        if let Some((sizes, view)) = ready {
            self.working = None;
            self.sizes = Some(sizes);
            if !self.moved {
                self.trail = view.trail.clone();
                if !self.begun && view.trail.is_empty() && view.epoch > 0 && !view.rows.is_empty() {
                    self.begun = true;
                    // With one place only, there is nothing to choose from.
                    if let [only] = view.rows.as_slice() {
                        self.go(vec![only.name.clone()]);
                    }
                }
                self.view = Some(Arc::new(view));
                self.shown_at = Some(Instant::now());
            }
        }
        if self.working.is_some() {
            return;
        }
        // The window doesn't wait for the index while it is being changed.
        let Some(now) = e.index.try_read().map(|ix| (ix.epoch, ix.generation)) else {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        };
        let other = self
            .view
            .as_ref()
            .is_none_or(|v| (v.epoch, v.generation) != now);
        // The rows don't change under an open menu.
        let due = self.shown_at.is_none_or(|t| t.elapsed() >= PAUSE) && !ctx.any_popup_open();
        if !(self.moved || self.again || other && due) {
            ctx.request_repaint_after(PAUSE);
            return;
        }
        let (moved, again) = (
            std::mem::take(&mut self.moved),
            std::mem::take(&mut self.again),
        );
        let old = self.sizes.clone().filter(|_| moved && !again);
        let out = Arc::new(Mutex::new(None));
        self.working = Some(out.clone());
        let (e, trail, ctx) = (e.clone(), self.trail.clone(), ctx.clone());
        std::thread::spawn(move || {
            let (sizes, mut view) = {
                let ix = e.index.read();
                let sizes = old
                    .filter(|s| (s.epoch, s.generation) == (ix.epoch, ix.generation))
                    .unwrap_or_else(|| Arc::new(Sizes::of(&ix)));
                let view = sizes.view(&ix, &trail);
                (sizes, view)
            };
            view.look_at_drives();
            *out.lock() = Some((sizes, view));
            ctx.request_repaint();
        });
    }

    /// Where this is, with the folders above it to go back to.
    fn path(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        let mut go = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let last = self.trail.len();
            for k in 0..=last {
                if k > 0 {
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 26.0), Sense::hover());
                    theme::icon_at(ui, r.center(), symbol::NEXT, 9.0, p.faint);
                }
                let name = match k {
                    0 => "This PC",
                    k => &self.trail[k - 1],
                };
                let text = egui::RichText::new(name);
                let text = if k == last {
                    text.font(bold(14.0))
                } else {
                    text.color(p.accent_text())
                };
                let b = egui::Button::new(text).frame_when_inactive(false);
                if ui.add(b).clicked() && k < last {
                    go = Some(k);
                }
            }
        });
        if let Some(k) = go {
            let t = self.trail[..k].to_vec();
            self.go(t);
        }
    }

    fn summary(&self, v: &View) -> String {
        let mut t = format!("{} in {}", shell::big_size(v.bytes), files(v.files));
        if v.away > 0 {
            t += &format!("  ·  {} online-only, not counted", files(v.away));
        }
        if let Some((free, all)) = v.drive {
            t += &format!(
                "  ·  {} free of {}",
                shell::big_size(free),
                shell::big_size(all)
            );
        }
        t
    }

    fn list(&self, ui: &mut egui::Ui, v: &View) -> Option<Ask> {
        let mut ask = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt(("space", &v.trail))
            .auto_shrink([false, false])
            .show_rows(ui, ROW, v.rows.len(), |ui, range| {
                for row in &v.rows[range] {
                    let width = ui.available_width() - 10.0;
                    let (r, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
                    let id = ui.scope_id().with(("row", &row.name, row.dir));
                    let resp = ui.interact(r, id, Sense::click());
                    draw_row(ui, r, &resp, row, v);
                    ask = act(resp, row, v).or(ask.take());
                }
            });
        ask
    }

    /// Draws the blocks; also tells when the list was asked for.
    fn map(&self, ui: &mut egui::Ui, v: &View) -> (Option<Ask>, bool) {
        let (mut ask, mut list) = (None, false);
        let area = ui.available_rect_before_wrap();
        let all = v.rows.iter().filter(|r| r.bytes > 0).count();
        let shown = if all > MOST_BLOCKS { MOST_BLOCKS } else { all };
        let rows = &v.rows[..shown];
        let rest: u64 = v.rows[shown..].iter().map(|r| r.bytes).sum();
        let mut values: Vec<f64> = rows.iter().map(|r| r.bytes as f64).collect();
        if rest > 0 {
            values.push(rest as f64);
        }
        // The rest can be larger than some; the blocks want the largest first.
        let mut order: Vec<usize> = (0..values.len()).collect();
        order.sort_by(|a, b| values[*b].total_cmp(&values[*a]));
        let sorted: Vec<f64> = order.iter().map(|k| values[*k]).collect();
        let at = [area.left(), area.top(), area.width(), area.height()];
        for (k, b) in order.into_iter().zip(blocks(&sorted, at)) {
            let r = Rect::from_min_size(pos2(b[0], b[1]), vec2(b[2], b[3])).shrink(1.5);
            if r.width() < 2.0 || r.height() < 2.0 {
                continue;
            }
            let Some(row) = rows.get(k) else {
                let resp = ui.interact(r, ui.scope_id().with("the rest"), Sense::click());
                let name = format!("{} more", shell::thousands((all - shown) as u64));
                draw_block(ui, r, &resp, &name, rest, None, v);
                list |= resp.on_hover_text("Show the list").clicked();
                continue;
            };
            let id = ui.scope_id().with(("block", &row.name, row.dir));
            let resp = ui.interact(r, id, Sense::click());
            draw_block(ui, r, &resp, &row.name, row.bytes, Some(row), v);
            let tip = format!(
                "{}\n{}, {} of this folder",
                row.name,
                shell::big_size(row.bytes),
                percent(row.bytes, v.bytes)
            );
            let resp = resp.on_hover_text(tip);
            ask = act(resp, row, v).or(ask.take());
        }
        if shown == 0 {
            ui.weak("Nothing here takes up space");
        }
        (ask, list)
    }
}

/// What a click on a row does, and its menu.
fn act(resp: Response, row: &Row, v: &View) -> Option<Ask> {
    let mut ask = None;
    if row.dir && resp.clicked() {
        ask = Some(Ask::Into(row.name.clone()));
    }
    if !row.dir && resp.double_clicked() {
        ask = Some(Ask::Show(v.path(row)));
    }
    let drive = v.trail.is_empty();
    resp.context_menu(|ui| {
        compact_menu(ui);
        let path = v.path(row);
        if row.dir && menu_item(ui, symbol::SPACE, "Look inside", "") {
            ask = Some(Ask::Into(row.name.clone()));
        }
        if menu_item(ui, symbol::OPEN_FILE, "Open", "") {
            ask = Some(Ask::Open(path.clone()));
        }
        if !drive && menu_item(ui, symbol::FOLDER_OPEN, "Open file location", "") {
            ask = Some(Ask::Show(path.clone()));
        }
        if row.dir && menu_item(ui, symbol::SEARCH, "Search in this folder", "") {
            ask = Some(Ask::Search(path.clone()));
        }
        if menu_item(ui, symbol::LINK, "Copy full name", "") {
            ask = Some(Ask::Copy(path.clone()));
        }
        ui.separator();
        if !drive {
            if menu_item(ui, symbol::BIN, "Delete", "") {
                ask = Some(Ask::Recycle(path.clone()));
            }
            ui.separator();
        }
        if menu_item(ui, symbol::PROPERTIES, "Properties", "") {
            ask = Some(Ask::Properties(path));
        }
    });
    ask
}

fn draw_row(ui: &egui::Ui, r: Rect, resp: &Response, row: &Row, v: &View) {
    let p = pal(ui);
    resp.widget_info(|| {
        let t = format!("{}, {}", row.name, shell::big_size(row.bytes));
        egui::WidgetInfo::labeled(egui::Role::Button, true, t)
    });
    if resp.hovered() || resp.has_focus() {
        ui.painter()
            .rect_filled(r.shrink2(vec2(0.0, 1.0)), 9.0, p.card_hover);
    }
    let y = r.center().y;
    let top = v.trail.is_empty();
    let tint = if row.dir { p.accent } else { p.faint };
    let icon = symbol_of(row, top);
    theme::icon_at(ui, pos2(r.left() + 22.0, y + 1.0), icon, 16.0, tint);
    let plain = FontId::proportional(13.0);
    let text = |x: f32, t: String, c| {
        ui.painter()
            .text(pos2(x, y), Align2::RIGHT_CENTER, t, plain.clone(), c)
    };
    let mut right = r.right() - 14.0;
    if row.dir {
        theme::icon_at(ui, pos2(right - 4.0, y), symbol::NEXT, 9.0, p.faint);
    }
    right -= 20.0;
    text(right, shell::big_size(row.bytes), p.text);
    right -= 86.0;
    text(right, percent(row.bytes, v.bytes), p.dim);
    right -= 54.0;
    if r.width() > 620.0 {
        let t = match row.drive {
            Some((free, _)) => format!("{} free", shell::big_size(free)),
            None if row.dir => files(row.files as u64),
            None if row.away > 0 => "online-only".into(),
            None => String::new(),
        };
        text(right, t, p.faint);
        right -= 120.0;
    }
    let mut name_end = right;
    if r.width() > 420.0 {
        let wide = (r.width() * 0.24).min(260.0);
        let bar = Rect::from_min_max(pos2(right - wide, y - 3.0), pos2(right, y + 3.0));
        let back = mix(p.solid, p.text, 0.10);
        ui.painter().rect_filled(bar, 3.0, alpha(back, 160));
        let k = share(row.bytes, v.bytes);
        if k > 0.0 {
            let fill = Rect::from_min_size(bar.min, vec2((wide * k).max(3.0), 6.0));
            ui.painter().rect_filled(fill, 3.0, p.accent);
        }
        name_end = bar.left() - 14.0;
    }
    let x = r.left() + 42.0;
    let font = FontId::proportional(14.0);
    theme::one_line(ui, pos2(x, y), &row.name, font, p.text, name_end - x);
}

fn draw_block(
    ui: &egui::Ui,
    r: Rect,
    resp: &Response,
    name: &str,
    bytes: u64,
    row: Option<&Row>,
    v: &View,
) {
    let p = pal(ui);
    resp.widget_info(|| {
        let t = format!("{name}, {}", shell::big_size(bytes));
        egui::WidgetInfo::labeled(egui::Role::Button, true, t)
    });
    let hot = resp.hovered() || resp.has_focus();
    let fill = if row.is_some_and(|r| r.dir) {
        // The larger, the stronger.
        let a = 40.0 + 90.0 * share(bytes, v.bytes).sqrt();
        alpha(p.accent, a as u8)
    } else {
        p.card
    };
    let line = if hot { p.accent } else { p.line };
    ui.painter()
        .rect(r, 8.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    if hot {
        ui.painter().rect_filled(r, 8.0, p.card);
    }
    let room = r.width() - 18.0;
    if room < 34.0 || r.height() < 24.0 {
        return;
    }
    let inside = r.shrink(2.0);
    let ui_paint = ui.painter().with_clip_rect(inside);
    let one = |y: f32, t: &str, font, c| {
        let mut job = egui::text::LayoutJob::simple_singleline(t.to_string(), font, c);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let g = ui_paint.layout_job(job);
        ui_paint.galley(pos2(r.left() + 9.0, y), g, c);
    };
    one(r.top() + 6.0, name, bold(13.0), p.text);
    if r.height() > 44.0 {
        let t = shell::big_size(bytes);
        one(r.top() + 24.0, &t, FontId::proportional(12.0), p.dim);
    }
}

impl App {
    /// Shown instead of the search while looking at what takes up space. True when it was.
    pub(super) fn space(&mut self, ui: &mut egui::Ui) -> bool {
        if !matches!(self.dialog, Some(Dialog::Space)) {
            if self.space.sizes.is_some() {
                self.space.leave();
            }
            return false;
        }
        let ctx = ui.ctx().clone();
        let beside = self.side(ui);
        let frame = self.paper(ui, beside).inner_margin(PAGE);
        let page = &mut self.space;
        page.keep_up(&self.e, &ctx);
        let free = !ctx.any_popup_open();
        let hit = |m, k| free && ctx.input_mut(|i| i.consume_key(m, k));
        let mut leave = hit(Modifiers::NONE, Key::Escape);
        let mut up = hit(Modifiers::NONE, Key::Backspace) || hit(Modifiers::ALT, Key::ArrowUp);
        page.again |= hit(Modifiers::NONE, Key::F5);
        let mut ask = None;
        let map = &mut self.s.space_map;
        let status = self.e.status.lock().clone();
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                if !beside {
                    leave |= back(ui);
                }
                ui.label(egui::RichText::new("Disk Space").font(bold(22.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    theme::segmented(ui, map, &[(false, "List"), (true, "Map")]);
                    page.again |= icon_button(ui, symbol::SYNC, "Refresh (F5)", false).clicked();
                    if !page.trail.is_empty() {
                        let tip = "Up (Backspace)";
                        up |= icon_button(ui, symbol::UP, tip, false).clicked();
                    }
                });
            });
            page.path(ui);
            let Some(v) = page.view.clone() else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Adding up");
                });
                return;
            };
            ui.weak(page.summary(&v));
            if status.indexing {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("The index is being built, so some of it may be missing.");
                });
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            ui.add_space(6.0);
            egui::Panel::bottom("space notes")
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    top: 8,
                    ..Default::default()
                }))
                .show_separator_line(false)
                .show(ui, |ui| {
                    let mut t = String::new();
                    if let Some(n) = v.elsewhere() {
                        t = format!(
                            "{} more is in use on this drive: what Windows keeps to itself, and what isn't in the index. ",
                            shell::big_size(n)
                        );
                    }
                    t += "These are the sizes of the files. Compressed files, and files with more than one name, take less.";
                    ui.add(egui::Label::new(egui::RichText::new(t).size(12.0).weak()).wrap());
                });
            if v.rows.is_empty() {
                ui.weak("This folder is empty");
            } else if *map {
                let (a, list) = page.map(ui, &v);
                ask = a;
                if list {
                    *map = false;
                }
            } else {
                ask = page.list(ui, &v);
            }
        });
        if up && !page.trail.is_empty() {
            let t = page.trail[..page.trail.len() - 1].to_vec();
            page.go(t);
        }
        match ask {
            // The rows may be those of the place before, so it counts from there.
            Some(Ask::Into(name)) if !page.moved => {
                let mut t = page.view.as_ref().map_or(vec![], |v| v.trail.clone());
                t.push(name);
                page.go(t);
            }
            Some(Ask::Open(p)) => shell::open(&p),
            Some(Ask::Show(p)) => shell::open_in_folder(&p),
            Some(Ask::Copy(p)) => shell::copy_text(&p),
            Some(Ask::Recycle(p)) => shell::delete(vec![p], false),
            Some(Ask::Properties(p)) => shell::properties(&p),
            Some(Ask::Search(p)) => {
                self.text = search(&p);
                self.s.filter = 0;
                leave = true;
            }
            _ => {}
        }
        if leave {
            self.dialog = None;
            self.focus_search = true;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares() {
        assert_eq!(percent(0, 0), "0%");
        assert_eq!(percent(0, 10), "0%");
        assert_eq!(percent(1, 10_000), "<0.1%");
        assert_eq!(percent(5, 100), "5.0%");
        assert_eq!(percent(9999, 100_000), "10%");
        assert_eq!(percent(10, 10), "100%");
        assert_eq!(files(1), "1 file");
    }
}
