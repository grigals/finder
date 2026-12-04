//! The search box, result list and status bar.
use super::{Act, App, FILTERS, Tab, title};
use crate::index::{ATTR_HIDDEN, Index};
use crate::search::SortKey;
use crate::settings::{Column, Settings, TEXT_SIZE, TEXT_SIZES};
use crate::shell;
use crate::theme::{self, alpha, bold, pal};
use crate::ui::{
    bar, compact_menu, highlight, icon_button, icon_font, menu_item, menu_strip, paint_button,
    shade, symbol,
};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Modifiers, Pos2, Rect, Sense, Vec2, pos2, vec2,
};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

const HEAD: f32 = 34.0;
const BAR: f32 = 14.0;
/// Between a column's edge and what it shows.
const PAD: f32 = 12.0;

/// Smaller and larger, laid out from the right; the number puts the usual size back.
pub(super) fn text_size(ui: &mut egui::Ui, n: &mut u8) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let was = *n;
    let mut step = |ui: &mut egui::Ui, t: &str, tip: &str, to: u8| {
        let on = TEXT_SIZES.contains(&to);
        let b = egui::Button::new(t).min_size(Vec2::splat(30.0));
        if ui.add_enabled(on, b).on_hover_text(tip).clicked() {
            *n = to;
        }
    };
    step(ui, "+", "Larger text", was + 1);
    step(ui, &was.to_string(), "Back to the usual size", TEXT_SIZE);
    step(ui, "\u{2212}", "Smaller text", was - 1);
}

/// How wide to show each column: the paths, then the names, give way where not everything fits.
fn widths(columns: &[Column], room: f32) -> Vec<f32> {
    let mut v: Vec<f32> = columns.iter().map(|c| c.width).collect();
    let shown = |k: usize| k == 0 || columns[k].shown;
    let total: f32 = (0..v.len()).filter(|&k| shown(k)).map(|k| v[k]).sum();
    let mut over = total - room;
    for (key, least) in [(SortKey::Path, 160.0f32), (SortKey::Name, 200.0)] {
        let at = (0..v.len()).find(|&k| columns[k].key == key && shown(k));
        if let Some(k) = at.filter(|_| over > 0.0) {
            let give = (v[k] - least).clamp(0.0, over);
            v[k] -= give;
            over -= give;
        }
    }
    v
}

struct Look {
    font: FontId,
    bold: FontId,
    text: Color32,
    soft: Color32,
    weak: Color32,
    mark: Color32,
}

impl App {
    pub(super) fn search_row(&mut self, ui: &mut egui::Ui, beside: bool) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let buttons = if beside { 3.0 } else { 4.0 };
            let width = (ui.available_width() - 38.0 * buttons).max(60.0);
            let (pill, _) = ui.allocate_exact_size(vec2(width, 38.0), Sense::hover());
            self.search_box(ui, pill);
            self.view(ui);
            if icon_button(ui, symbol::PREVIEW, "Preview (Alt+P)", self.s.preview).clicked() {
                self.s.preview = !self.s.preview;
            }
            if !beside && icon_button(ui, symbol::SETTINGS, "Settings (Ctrl+,)", false).clicked() {
                self.open_options(Tab::General);
            }
            self.menu(ui);
        });
        if self.s.filter_bar && !beside {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (k, f) in FILTERS.iter().enumerate() {
                    if theme::chip(ui, f.0, self.s.filter == k) {
                        self.s.filter = k;
                    }
                }
            });
        }
    }

    /// How results are shown.
    fn view(&mut self, ui: &mut egui::Ui) {
        let button = icon_button(ui, symbol::VIEW, "View", false);
        if std::mem::take(&mut self.open_view) {
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&button));
        }
        egui::Popup::menu(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(250.0);
                row(ui, "Compact rows", |ui| {
                    theme::toggle(ui, &mut self.s.compact, "Compact rows");
                });
                row(ui, "Striped rows", |ui| {
                    theme::toggle(ui, &mut self.s.stripes, "Striped rows");
                });
                row(ui, "Text size", |ui| text_size(ui, &mut self.s.text_size));
                fn row(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui)) {
                    ui.horizontal(|ui| {
                        ui.set_min_height(38.0);
                        ui.add_space(6.0);
                        ui.label(name);
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), add);
                    });
                }
            });
    }

    fn search_box(&mut self, ui: &mut egui::Ui, pill: Rect) {
        let o = self.s.opts;
        let flags: Vec<(usize, &str, &str)> = [
            (o.case, "Aa", "Match Case"),
            (o.word, "ab", "Match Whole Word"),
            (o.path, "\\", "Match Path"),
            (o.diacritics, "é", "Match Diacritics"),
            (o.regex, ".*", "Regex"),
        ]
        .iter()
        .enumerate()
        .filter(|(_, f)| f.0)
        .map(|(k, f)| (k, f.1, f.2))
        .collect();
        let p = pal(ui);
        let id = ui.scope_id().with("search box");
        let focused = ui.memory(|m| m.has_focus(id));
        theme::well(ui, pill, focused);
        let tint = if focused { p.accent } else { p.faint };
        let at = pos2(pill.left() + 20.0, pill.center().y);
        theme::icon_at(ui, at, symbol::SEARCH, 14.0, tint);
        let inner = Rect::from_min_max(
            pos2(pill.left() + 38.0, pill.top()),
            pos2(pill.right() - 4.0, pill.bottom()),
        );
        let mut inside = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::left_to_right(Align::Center)),
        );
        let ui_ = &mut inside;
        ui_.spacing_mut().item_spacing.x = 4.0;
        let width = inner.width()
            - flags.len() as f32 * 36.0
            - if self.text.is_empty() { 4.0 } else { 36.0 };
        let edit = egui::TextEdit::singleline(&mut self.text)
            .id(id)
            .hint_text("Search files and folders by name")
            .desired_width(width.max(40.0))
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .margin(egui::Margin::symmetric(0, 4))
            .font(FontId::proportional(15.0));
        let mut out = edit.show(ui_);
        if self.focus_search {
            self.focus_search = false;
            self.list_focus = false;
            out.response.request_focus();
            if self.select_text {
                let end = egui::text::CCursor::new(self.text.chars().count());
                out.state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        end,
                    )));
                out.state.clone().store(ui_.ctx(), out.response.id);
            }
            self.select_text = false;
        } else if out.response.gained_focus() || out.response.clicked() {
            self.list_focus = false;
        }
        if self.list_focus && out.response.has_focus() {
            out.response.surrender_focus();
        }
        if !self.text.is_empty() {
            let (r, b) = ui_.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
            let tip = "Clear the search (Esc)";
            paint_button(ui_, r, &b, symbol::CLEAR, tip, false);
            if b.on_hover_text(tip).clicked() {
                self.text.clear();
                self.focus_search = true;
            }
        }
        for (k, t, tip) in flags {
            if ui_
                .add(egui::Button::selectable(true, t).min_size(vec2(32.0, 26.0)))
                .on_hover_text(format!("{tip} is on. Click to turn it off"))
                .clicked()
            {
                let o = &mut self.s.opts;
                if let Some(v) = [
                    &mut o.case,
                    &mut o.word,
                    &mut o.path,
                    &mut o.diacritics,
                    &mut o.regex,
                ]
                .into_iter()
                .nth(k)
                {
                    *v = false;
                }
            }
        }
    }

    pub(super) fn status(&mut self, ui: &mut egui::Ui) {
        let st = self.e.status.lock().clone();
        ui.horizontal(|ui| {
            ui.set_min_height(20.0);
            if let Some((t, at)) = &self.notice {
                if at.elapsed() < Duration::from_secs(5) {
                    ui.label(t);
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                    return;
                }
                self.notice = None;
            }
            if let Some(err) = self.res.as_ref().and_then(|r| r.error.clone()) {
                ui.colored_label(pal(ui).danger, err);
                return;
            }
            let found = shell::thousands(self.e.found.load(Relaxed) as u64);
            if st.indexing && self.e.index.read().alive == 0 {
                ui.spinner();
                ui.label(format!("Indexing... {found} found"));
                ui.ctx().request_repaint_after(Duration::from_millis(100));
                return;
            }
            let n = self.count();
            ui.style_mut().override_font_id = Some(FontId::proportional(12.5));
            ui.visuals_mut().override_text_color = Some(pal(ui).dim);
            ui.label(if n == 1 {
                "1 object".to_string()
            } else {
                format!("{} objects", shell::thousands(n as u64))
            });
            if !self.sel.is_empty() {
                let (files, bytes) = *self.sel_bytes.get_or_insert_with(|| {
                    let ix = self.e.index.read();
                    self.sel
                        .iter()
                        .filter(|i| (**i as usize) < ix.len() && !ix.is_dir(**i))
                        .fold((0, 0), |a, i| (a.0 + 1, a.1 + ix.size[*i as usize]))
                });
                ui.separator();
                ui.label(format!(
                    "{} selected",
                    shell::thousands(self.sel.len() as u64)
                ));
                if files > 0 {
                    ui.separator();
                    ui.label(shell::big_size(bytes));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if st.indexing {
                    ui.spinner();
                    ui.weak(format!("Updating... {found}"));
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                } else if self.e.searching.load(Relaxed) {
                    ui.spinner();
                    ui.weak("Searching...");
                }
                if let Some(r) = &self.res {
                    ui.weak(format!("{:.1} ms", r.took.as_secs_f64() * 1000.0))
                        .on_hover_text("How long the last search took");
                }
            });
        });
    }

    /// A new version, and how its update is going.
    fn update_hint(&mut self, ui: &mut egui::Ui) {
        let Some(r) = self.news.clone() else { return };
        let stage = crate::update::stage();
        egui::Frame::new()
            .fill(pal(ui).soft())
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| match &stage {
                    crate::update::Stage::Getting(share) => {
                        ui.label(format!("Downloading Swiftfind {}", r.version));
                        let bar = egui::ProgressBar::new(*share)
                            .desired_width(120.0)
                            .show_percentage();
                        ui.add(bar);
                    }
                    crate::update::Stage::Installing => {
                        ui.spinner();
                        ui.label(format!(
                            "Installing Swiftfind {}. It opens again by itself.",
                            r.version
                        ));
                    }
                    _ => {
                        if let crate::update::Stage::Failed(e) = &stage {
                            ui.colored_label(pal(ui).warn, e);
                        } else {
                            ui.label(format!("Swiftfind {} is available.", r.version));
                        }
                        if r.installable(&self.s.update_from) {
                            if ui.button("Update").clicked() {
                                let ctx = ui.ctx().clone();
                                crate::update::install(r.clone(), move || ctx.request_repaint());
                            }
                        } else if ui.button("Show").clicked() {
                            crate::update::open_page(&self.s.update_from, &r.version);
                            self.news = None;
                        }
                        if ui.button("Not now").clicked() {
                            self.news = None;
                        }
                    }
                });
            });
    }

    pub(super) fn hint(&mut self, ui: &mut egui::Ui) {
        self.update_hint(ui);
        let took = self.e.status.lock().last_scan.unwrap_or_default();
        if self.hint_closed || self.transient || shell::elevated() || took < Duration::from_secs(8)
        {
            return;
        }
        let ctx = ui.ctx().clone();
        egui::Frame::new().fill(pal(ui).soft()).corner_radius(10.0).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("Indexing took {} seconds. As administrator, NTFS drives are indexed much faster.", took.as_secs()));
                if ui.button("Restart as administrator").clicked() {
                    self.elevate(&ctx);
                }
                if ui.button("Not now").clicked() {
                    self.hint_closed = true;
                }
            });
        });
    }

    pub(super) fn table(&mut self, ui: &mut egui::Ui) {
        let card = ui.available_rect_before_wrap();
        ui.allocate_rect(card, Sense::hover());
        let full = card.shrink(1.0);
        let size = self.s.text_size as f32;
        let row_h = size + if self.s.compact { 10.0 } else { 20.0 };
        let p = pal(ui);
        let line = p.line;
        let look = Look {
            font: FontId::proportional(size),
            bold: bold(size),
            text: p.text,
            soft: p.dim,
            weak: p.faint,
            mark: p.accent_text(),
        };
        let cols: Vec<usize> = (0..self.s.columns.len())
            .filter(|&k| k == 0 || self.s.columns[k].shown)
            .collect();
        self.widths = widths(&self.s.columns, full.width() - BAR);
        let total: f32 = cols.iter().map(|&k| self.widths[k]).sum();
        let n = self.count();
        let hbar = total > full.width() - BAR;
        let body = Rect::from_min_max(
            pos2(full.left(), full.top() + HEAD),
            pos2(
                full.right() - BAR,
                full.bottom() - if hbar { BAR } else { 0.0 },
            ),
        );
        self.left = self.left.clamp(0.0, (total - body.width()).max(0.0));
        let fit = (body.height() / row_h).max(1.0) as f64;
        let max_top = (n as f64 - fit.floor()).max(0.0);

        // ---- column headings ----
        let head = Rect::from_min_size(full.min, vec2(full.width(), HEAD));
        ui.painter()
            .hline(head.x_range(), head.bottom() - 0.5, (1.0, line));
        let hp = ui.painter().with_clip_rect(head);
        let mut x = full.left() - self.left;
        for &k in &cols {
            let (w, key) = (self.widths[k], self.s.columns[k].key);
            let cell = Rect::from_min_size(pos2(x, head.top()), vec2(w, HEAD));
            x += w;
            if cell.right() < head.left() - 4.0 || cell.left() > head.right() {
                continue;
            }
            let r = ui.interact(
                cell.intersect(head),
                ui.scope_id().with(("head", k)),
                Sense::click(),
            );
            if r.hovered() {
                hp.rect_filled(cell.shrink2(vec2(3.0, 4.0)), 7.0, p.card_hover);
            }
            if r.clicked() {
                self.sort_by(key);
            }
            r.context_menu(|ui| {
                compact_menu(ui);
                for (t, desc) in [("Sort ascending", false), ("Sort descending", true)] {
                    let on = self.s.sort == key && self.s.desc == desc;
                    if ui.selectable_label(on, t).clicked() {
                        self.s.sort = key;
                        self.s.desc = desc;
                    }
                }
                ui.checkbox(&mut self.s.folders_first, "Folders first");
                ui.separator();
                for c in self.s.columns.iter_mut().skip(1) {
                    ui.checkbox(&mut c.shown, title(c.key));
                }
            });
            let (px, al) = if key == SortKey::Size {
                (cell.right() - 8.0, Align2::RIGHT_CENTER)
            } else {
                (cell.left() + PAD, Align2::LEFT_CENTER)
            };
            let at = hp.with_clip_rect(cell.intersect(head)).text(
                pos2(px, cell.center().y),
                al,
                title(key),
                FontId::proportional(12.5),
                if self.s.sort == key {
                    look.text
                } else {
                    look.weak
                },
            );
            if self.s.sort == key {
                let icon = if self.s.desc {
                    symbol::DOWN
                } else {
                    symbol::UP
                };
                let x = if key == SortKey::Size {
                    at.left() - 12.0
                } else {
                    at.right() + 12.0
                };
                hp.text(
                    pos2(x, cell.center().y),
                    Align2::CENTER_CENTER,
                    icon,
                    icon_font(9.0),
                    look.weak,
                );
            }
            hp.vline(cell.right(), head.y_range().shrink(10.0), (1.0, line));
            let grip = Rect::from_min_max(
                pos2(cell.right() - 4.0, head.top()),
                pos2(cell.right() + 4.0, head.bottom()),
            );
            let g = ui.interact(
                grip.intersect(head),
                ui.scope_id().with(("grip", k)),
                Sense::click_and_drag(),
            );
            if g.hovered() || g.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
            }
            if g.dragged() {
                self.s.columns[k].width = (w + g.drag_delta().x).clamp(40.0, 3000.0);
            }
            if g.double_clicked() {
                self.s.columns[k].width = Settings::default()
                    .columns
                    .iter()
                    .find(|c| c.key == key)
                    .map_or(150.0, |c| c.width);
            }
        }

        // ---- scrolling and clicking ----
        let resp = ui.interact(body, ui.scope_id().with("rows"), Sense::click_and_drag());
        if resp.contains_pointer() && !ui.ctx().any_popup_open() && self.dialog.is_none() {
            let (d, m, z) = ui.input(|i| (i.smooth_scroll_delta(), i.modifiers, i.zoom_delta()));
            if m.command {
                self.s.zoom = (self.s.zoom * z).clamp(0.5, 3.0);
            } else {
                self.top -= (d.y / row_h) as f64;
                self.left -= d.x;
            }
        }
        if self.reveal {
            self.reveal = false;
            let c = self.cursor as f64;
            if c < self.top {
                self.top = c;
            } else if c + 1.0 > self.top + fit {
                self.top = c + 1.0 - fit;
            }
        }
        self.top = self.top.clamp(0.0, max_top);
        let top = self.top;
        let row_at = |p: Pos2| -> Option<usize> {
            let r = (top + ((p.y - body.top()) / row_h) as f64).floor();
            (r >= 0.0 && (r as usize) < n).then_some(r as usize)
        };
        let mods = ui.input(|i| i.modifiers);
        let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
        let hit = pointer.and_then(row_at);
        let open = if self.path_cell(pointer, body, &cols) {
            Act::OpenFolder
        } else {
            Act::Open
        };
        let mut act = None;
        if resp.clicked() || resp.secondary_clicked() {
            self.list_focus = true;
            match hit {
                Some(r) => {
                    let id = self.res.as_ref().map(|x| x.ids[r]);
                    if resp.secondary_clicked() && id.is_some_and(|i| self.sel.contains(&i)) {
                        self.cursor = r;
                    } else {
                        self.select_row(
                            r,
                            if resp.secondary_clicked() {
                                Modifiers::NONE
                            } else {
                                mods
                            },
                        );
                    }
                    if resp.clicked() && self.s.single_click && mods.is_none() {
                        act = Some(open);
                    }
                }
                None => {
                    self.sel.clear();
                    self.sel_bytes = None;
                }
            }
        }
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(r) = ui.input(|i| i.pointer.press_origin()).and_then(row_at)
        {
            self.list_focus = true;
            if self
                .res
                .as_ref()
                .is_some_and(|x| !self.sel.contains(&x.ids[r]))
            {
                self.select_row(r, Modifiers::NONE);
            } else {
                self.cursor = r;
            }
            self.drag_files = true;
        }
        if resp.double_clicked() && !self.s.single_click && hit.is_some() {
            act = Some(open);
        }
        resp.context_menu(|ui| {
            if self.sel.is_empty() {
                ui.weak("Nothing selected");
                return;
            }
            compact_menu(ui);
            let strip = [
                (Act::Cut, symbol::CUT, "Cut (Ctrl+X)"),
                (Act::Copy, symbol::COPIES, "Copy (Ctrl+C)"),
                (Act::Rename, symbol::RENAME, "Rename (F2)"),
                (Act::Delete, symbol::BIN, "Delete (Del)"),
            ];
            let tips: Vec<(&str, &str)> = strip.iter().map(|s| (s.1, s.2)).collect();
            if let Some(k) = menu_strip(ui, &tips) {
                act = Some(strip[k].0);
            }
            let groups: [&[(Act, &str, &str, &str)]; 3] = [
                &[
                    (Act::Open, symbol::OPEN_FILE, "Open", "Enter"),
                    (
                        Act::OpenFolder,
                        symbol::FOLDER_OPEN,
                        "Open file location",
                        "Ctrl+Enter",
                    ),
                    (Act::Explore, symbol::FOLDER, "Explore", ""),
                    (Act::Admin, symbol::ADMIN, "Run as administrator", ""),
                ],
                &[
                    (
                        Act::CopyPath,
                        symbol::LINK,
                        "Copy full name",
                        "Ctrl+Shift+C",
                    ),
                    (Act::CopyName, "", "Copy name", ""),
                    (Act::CopyFolder, "", "Copy folder path", ""),
                ],
                &[(Act::DeleteForever, "", "Delete permanently", "Shift+Del")],
            ];
            for g in groups {
                ui.separator();
                for (a, icon, t, key) in g {
                    if menu_item(ui, icon, t, key) {
                        act = Some(*a);
                    }
                }
            }
            ui.separator();
            if menu_item(ui, "", "Select all", "Ctrl+A") {
                self.select_all();
            }
            if menu_item(ui, "", "Invert selection", "Ctrl+Shift+A") {
                self.select_others();
            }
            ui.separator();
            if menu_item(ui, symbol::PROPERTIES, "Properties", "Alt+Enter") {
                act = Some(Act::Properties);
            }
        });
        if let Some(a) = act {
            self.act(a);
        }

        // ---- rows ----
        let first = self.top.floor() as usize;
        let shift = (self.top - first as f64) as f32 * row_h;
        let hover = if ui.ctx().any_popup_open() {
            None
        } else {
            resp.hover_pos().and_then(row_at)
        };
        let bp = ui.painter().with_clip_rect(body);
        let pointer_at = resp.hover_pos().filter(|_| hover.is_some());
        let mut cut_off = None;
        let engine = self.e.clone();
        let ix = engine.index.read();
        if let Some(r) = self.res.clone().filter(|r| r.epoch == ix.epoch) {
            for row in first..n.min(first + fit as usize + 2) {
                let id = r.ids[row];
                let y = body.top() + (row - first) as f32 * row_h - shift;
                let rr = Rect::from_min_size(pos2(body.left(), y), vec2(body.width(), row_h));
                let chosen = self.sel.contains(&id);
                let inset = rr.shrink2(vec2(4.0, 1.0));
                if chosen {
                    bp.rect_filled(inset, 9.0, p.soft());
                } else if hover == Some(row) {
                    bp.rect_filled(inset, 9.0, p.card_hover);
                } else if self.s.stripes && row % 2 == 1 {
                    bp.rect_filled(inset, 9.0, shade(ui, 5));
                }
                if chosen && row == self.cursor && self.list_focus {
                    let edge = alpha(p.accent, 150);
                    bp.rect_stroke(inset, 9.0, (1.0, edge), egui::StrokeKind::Inside);
                }
                let over = pointer_at.filter(|_| hover == Some(row));
                cut_off = cut_off.or(self.row(&bp, &ix, id, rr, &cols, &r.marks, &look, over));
            }
        }
        let loading = ix.alive == 0;
        drop(ix);
        if let Some(t) = cut_off {
            resp.on_hover_text_at_pointer(t);
        }
        if n == 0 {
            let st = self.e.status.lock().clone();
            let t = match (loading, st.indexing) {
                (true, true) => format!("Reading file names from {}", st.drives),
                (false, _) if self.res.as_ref().is_some_and(|r| r.text == self.text) => {
                    let area = Rect::from_min_max(body.min + vec2(0.0, 56.0), body.max);
                    self.nothing(ui, area);
                    "No files or folders match this search".into()
                }
                _ => String::new(),
            };
            bp.text(
                pos2(body.center().x, body.top() + 40.0),
                Align2::CENTER_CENTER,
                t,
                FontId::proportional(14.0),
                look.weak,
            );
        }

        // ---- scroll bars ----
        let vb = Rect::from_min_max(
            pos2(body.right(), head.bottom()),
            pos2(full.right(), body.bottom()),
        );
        let mut t = self.top;
        bar(
            ui,
            "v",
            vb,
            true,
            &mut t,
            fit,
            n as f64,
            &mut self.drag_from,
        );
        self.top = t.clamp(0.0, max_top);
        if hbar {
            let hb = Rect::from_min_max(
                pos2(full.left(), body.bottom()),
                pos2(body.right(), full.bottom()),
            );
            let mut l = self.left as f64;
            bar(
                ui,
                "h",
                hb,
                false,
                &mut l,
                body.width() as f64,
                total as f64,
                &mut self.drag_from,
            );
            self.left = l as f32;
        }
    }

    fn path_cell(&self, p: Option<Pos2>, body: Rect, cols: &[usize]) -> bool {
        let Some(p) = p else { return false };
        let mut x = body.left() - self.left;
        for &k in cols {
            let w = self.widths[k];
            if p.x >= x && p.x < x + w {
                return self.s.columns[k].key == SortKey::Path;
            }
            x += w;
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        bp: &egui::Painter,
        ix: &Index,
        id: u32,
        rr: Rect,
        cols: &[usize],
        marks: &[Vec<u8>],
        look: &Look,
        over: Option<Pos2>,
    ) -> Option<String> {
        let mut cut_off = None;
        let k = id as usize;
        let dir = ix.is_dir(id);
        let hidden = ix.attr[k] & ATTR_HIDDEN != 0;
        let color = if hidden || !ix.is_alive(id) {
            look.weak
        } else {
            look.text
        };
        let ext = String::from_utf8_lossy(ix.ext(id)).into_owned();
        let mut x = rr.left() - self.left;
        for &c in cols {
            let (w, key) = (self.widths[c], self.s.columns[c].key);
            let cell = Rect::from_min_size(pos2(x, rr.top()), vec2(w, rr.height()));
            x += w;
            if cell.right() < rr.left() || cell.left() > rr.right() {
                continue;
            }
            let clip = bp.with_clip_rect(cell.intersect(bp.clip_rect()));
            let mut left = cell.left() + PAD;
            let mut job = LayoutJob::default();
            if key == SortKey::Name {
                let side = (look.font.size * 1.15).round().max(16.0);
                if let Some(t) = self.icons.get(&ix.full_path(id), &ext, dir) {
                    let r = Rect::from_center_size(
                        pos2(left + side / 2.0, cell.center().y),
                        Vec2::splat(side),
                    );
                    let tint = if hidden {
                        Color32::from_white_alpha(140)
                    } else {
                        Color32::WHITE
                    };
                    clip.image(
                        t.id(),
                        r,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        tint,
                    );
                }
                left += side + 8.0;
                let name = ix.name(id);
                if self.east_asian.is_none() && name.chars().any(|c| c >= '\u{2E80}') {
                    self.east_asian = Some(true);
                    bp.ctx().request_repaint();
                }
                let mut at = 0;
                let mut add =
                    |s: &str, f: &FontId, c| job.append(s, 0.0, TextFormat::simple(f.clone(), c));
                for (a, b) in highlight(name, marks) {
                    add(&name[at..a], &look.font, color);
                    add(&name[a..b], &look.bold, look.mark);
                    at = b;
                }
                add(&name[at..], &look.font, color);
            } else {
                let t = match key {
                    SortKey::Path => ix.folder(id),
                    SortKey::Size if dir => String::new(),
                    SortKey::Size => shell::size(ix.size[k]),
                    SortKey::Ext => ext.clone(),
                    SortKey::Type => self.icons.type_name(&ext, dir),
                    SortKey::Modified => shell::date(ix.mtime[k]),
                    SortKey::Created => shell::date(ix.ctime[k]),
                    _ => shell::attributes(ix.attr[k]),
                };
                job.append(&t, 0.0, TextFormat::simple(look.font.clone(), look.soft));
            }
            job.break_on_newline = false;
            job.wrap = TextWrapping::truncate_at_width((cell.right() - left - 6.0).max(8.0));
            let g = bp.layout_job(job);
            if g.elided && over.is_some_and(|p| cell.contains(p)) {
                cut_off = Some(if key == SortKey::Name {
                    ix.name(id).to_string()
                } else {
                    g.text().to_string()
                });
            }
            let px = if key == SortKey::Size {
                cell.right() - 8.0 - g.size().x
            } else {
                left
            };
            let p = pos2(px, cell.center().y - g.size().y / 2.0);
            clip.galley(p, g, color);
        }
        cut_off
    }

    /// Ways on when a search finds nothing.
    fn nothing(&mut self, ui: &mut egui::Ui, area: Rect) {
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::top_down(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let o = self.s.opts;
                let limits: Vec<&str> = [
                    (o.case, "Match Case"),
                    (o.word, "Match Whole Word"),
                    (o.path, "Match Path"),
                    (o.diacritics, "Match Diacritics"),
                    (o.regex, "Regex"),
                ]
                .iter()
                .filter(|l| l.0)
                .map(|l| l.1)
                .collect();
                if self.s.filter != 0
                    && ui
                        .button(format!(
                            "Search all files, not only {}",
                            FILTERS[self.s.filter.min(FILTERS.len() - 1)].0
                        ))
                        .clicked()
                {
                    self.s.filter = 0;
                    self.focus_search = true;
                }
                if !limits.is_empty()
                    && ui
                        .button(format!("Turn off {}", limits.join(", ")))
                        .clicked()
                {
                    self.s.opts = Default::default();
                    self.focus_search = true;
                }
                if !self.text.is_empty() && ui.button("Clear the search").clicked() {
                    self.text.clear();
                    self.focus_search = true;
                }
                ui.add_space(8.0);
                ui.weak("Or try one of these");
                for (t, what) in [
                    ("dm:today", "changed today"),
                    ("size:>100mb", "larger than 100 MB"),
                    ("*.pdf", "PDF files"),
                    ("pic: holiday", "pictures named holiday"),
                ] {
                    if ui.button(format!("{t}   ({what})")).clicked() {
                        self.text = t.to_string();
                        self.s.filter = 0;
                        self.s.opts = Default::default();
                        self.focus_search = true;
                    }
                }
                if ui.button("All search options   (F1)").clicked() {
                    self.open_options(Tab::Help);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_give_way() {
        let c = Settings::default().columns;
        let total = |room| -> f32 {
            let w = widths(&c, room);
            (0..c.len()).filter(|&k| c[k].shown).map(|k| w[k]).sum()
        };
        assert_eq!(total(2000.0), total(5000.0));
        assert_eq!(total(700.0), 700.0);
        let w = widths(&c, 100.0);
        assert_eq!((w[0], w[1], w[2]), (200.0, 160.0, c[2].width));
    }
}
