//! The search box, result list and status bar.
use super::{Act, App, FILTERS, Tab, title};
use crate::index::{ATTR_HIDDEN, Index};
use crate::search::SortKey;
use crate::settings::Settings;
use crate::shell;
use crate::ui::{
    accent, bar, highlight, icon_button, icon_font, opacity, paint_button, shade, symbol,
};
use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Modifiers, Pos2, Rect, Sense, Vec2, pos2,
    vec2,
};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

const HEAD: f32 = 34.0;
const BAR: f32 = 14.0;
/// Between a column's edge and what it shows.
const PAD: f32 = 12.0;

/// One of a few things to choose between.
fn chip(ui: &mut egui::Ui, text: &str, on: bool) -> egui::Response {
    let dark = ui.visuals().dark_mode;
    let color = match (on, dark) {
        (true, true) => Color32::BLACK,
        (true, false) => Color32::WHITE,
        _ => ui.visuals().text_color(),
    };
    let g = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(13.0), color);
    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(24.0, 10.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, text));
    let round = r.height() / 2.0;
    if on {
        ui.painter().rect_filled(r, round, accent(ui));
    } else {
        let a = if resp.hovered() || resp.has_focus() {
            22
        } else {
            12
        };
        ui.painter().rect_filled(r, round, shade(ui, a));
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, color);
    resp
}

struct Look {
    font: FontId,
    bold: FontId,
    text: Color32,
    soft: Color32,
    weak: Color32,
}

impl App {
    pub(super) fn search_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.menu(ui);
            let width = (ui.available_width() - 80.0).max(60.0);
            let (pill, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
            self.search_box(ui, pill);
            if icon_button(ui, symbol::PREVIEW, "Preview (Alt+P)", self.s.preview).clicked() {
                self.s.preview = !self.s.preview;
            }
            if icon_button(ui, symbol::SETTINGS, "Options (Ctrl+P)", false).clicked() {
                self.open_options(Tab::General);
            }
        });
        if self.s.filter_bar {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                ui.add_space(4.0);
                for (k, f) in FILTERS.iter().enumerate() {
                    if chip(ui, f.0, self.s.filter == k).clicked() {
                        self.s.filter = k;
                    }
                }
            });
        }
    }

    fn search_box(&mut self, ui: &mut egui::Ui, pill: Rect) {
        let dark = ui.visuals().dark_mode;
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
        let fill = if dark {
            Color32::from_black_alpha(90)
        } else {
            Color32::from_white_alpha(230)
        };
        ui.painter().rect_filled(pill, 8.0, fill);
        ui.painter().text(
            pos2(pill.left() + 18.0, pill.center().y),
            Align2::CENTER_CENTER,
            symbol::SEARCH,
            icon_font(14.0),
            ui.visuals().weak_text_color(),
        );
        let inner = Rect::from_min_max(
            pos2(pill.left() + 36.0, pill.top()),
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
            .hint_text("Search files and folders by name")
            .desired_width(width.max(40.0))
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .margin(egui::Margin::symmetric(0, 4))
            .font(FontId::proportional(15.0));
        let mut out = edit.show(ui_);
        let focused = out.response.has_focus();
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
                *[
                    &mut o.case,
                    &mut o.word,
                    &mut o.path,
                    &mut o.diacritics,
                    &mut o.regex,
                ]
                .into_iter()
                .nth(k)
                .unwrap() = false;
            }
        }
        let edge = shade(ui, if dark { 30 } else { 34 });
        ui.painter()
            .rect_stroke(pill, 8.0, (1.0, edge), egui::StrokeKind::Inside);
        if focused {
            // The line below, as in Windows' own boxes.
            let under = pill.x_range().shrink(6.0);
            ui.painter()
                .hline(under, pill.bottom() - 1.0, (2.0, accent(ui)));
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
                ui.colored_label(Color32::from_rgb(200, 60, 40), err);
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

    pub(super) fn hint(&mut self, ui: &mut egui::Ui) {
        if let Some(v) = self.news.clone() {
            egui::Frame::new()
                .fill(shade(ui, 10))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("Swiftfind {v} is available."));
                        if ui.button("Show").clicked() {
                            crate::update::open_page();
                            self.news = None;
                        }
                        if ui.button("Not now").clicked() {
                            self.news = None;
                        }
                    });
                });
        }
        let took = self.e.status.lock().last_scan.unwrap_or_default();
        if self.hint_closed || self.transient || shell::elevated() || took < Duration::from_secs(8)
        {
            return;
        }
        let ctx = ui.ctx().clone();
        egui::Frame::new().fill(shade(ui, 10)).corner_radius(8.0).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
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
        let row_h = if self.s.compact { 22.0 } else { 30.0 };
        let dark = ui.visuals().dark_mode;
        let (glass, see) = (self.is_glass(), self.s.clear);
        let clear = |c: Color32| {
            if glass {
                c.gamma_multiply(opacity(if dark { 0.35 } else { 0.5 }, see))
            } else {
                c
            }
        };
        let back = clear(if dark {
            Color32::from_gray(25)
        } else {
            Color32::WHITE
        });
        let line = if dark {
            Color32::from_gray(60)
        } else {
            Color32::from_gray(224)
        };
        let look = Look {
            font: FontId::proportional(13.0),
            bold: FontId::new(13.0, FontFamily::Name("bold".into())),
            text: ui.visuals().text_color(),
            soft: ui.visuals().text_color().gamma_multiply(0.85),
            weak: ui.visuals().weak_text_color(),
        };
        let cols: Vec<usize> = (0..self.s.columns.len())
            .filter(|&k| k == 0 || self.s.columns[k].shown)
            .collect();
        let total: f32 = cols.iter().map(|&k| self.s.columns[k].width).sum();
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
        ui.painter().rect_filled(card, 8.0, back);
        let edge = shade(ui, if dark { 20 } else { 22 });
        ui.painter()
            .rect_stroke(card, 8.0, (1.0, edge), egui::StrokeKind::Inside);
        ui.painter()
            .hline(head.x_range(), head.bottom() - 0.5, (1.0, line));
        let hp = ui.painter().with_clip_rect(head);
        let mut x = full.left() - self.left;
        for &k in &cols {
            let (w, key) = (self.s.columns[k].width, self.s.columns[k].key);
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
                hp.rect_filled(cell.shrink2(vec2(3.0, 4.0)), 5.0, shade(ui, 14));
            }
            if r.clicked() {
                self.sort_by(key);
            }
            r.context_menu(|ui| {
                ui.set_min_width(180.0);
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
            ui.set_min_width(220.0);
            let groups: [&[(Act, &str, &str)]; 4] = [
                &[
                    (Act::Open, "Open", "Enter"),
                    (Act::OpenFolder, "Open Path", "Ctrl+Enter"),
                    (Act::Explore, "Explore", ""),
                    (Act::Admin, "Run as Administrator", ""),
                ],
                &[
                    (Act::Cut, "Cut", "Ctrl+X"),
                    (Act::Copy, "Copy", "Ctrl+C"),
                    (Act::CopyPath, "Copy Full Name", "Ctrl+Shift+C"),
                    (Act::CopyName, "Copy Name", ""),
                    (Act::CopyFolder, "Copy Path", ""),
                ],
                &[
                    (Act::Rename, "Rename...", "F2"),
                    (Act::Delete, "Delete", "Del"),
                    (Act::DeleteForever, "Delete Permanently", "Shift+Del"),
                ],
                &[(Act::Properties, "Properties", "Alt+Enter")],
            ];
            for (k, g) in groups.iter().enumerate() {
                if k > 0 {
                    ui.separator();
                }
                for (a, t, key) in g.iter() {
                    if ui.add(egui::Button::new(*t).shortcut_text(*key)).clicked() {
                        act = Some(*a);
                    }
                }
            }
            ui.separator();
            for (t, key, all) in [
                ("Select All", "Ctrl+A", true),
                ("Invert Selection", "Ctrl+Shift+A", false),
            ] {
                if ui.add(egui::Button::new(t).shortcut_text(key)).clicked() {
                    if all {
                        self.select_all();
                    } else {
                        self.select_others();
                    }
                }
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
        let mark = accent(ui);
        let sel_fill = mark.gamma_multiply(if dark { 0.22 } else { 0.14 });
        let hover_fill = shade(ui, 10);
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
                    bp.rect_filled(inset, 5.0, sel_fill);
                } else if hover == Some(row) {
                    bp.rect_filled(inset, 5.0, hover_fill);
                } else if self.s.stripes && row % 2 == 1 {
                    bp.rect_filled(inset, 5.0, shade(ui, 5));
                }
                if chosen && row == self.cursor && self.list_focus {
                    let line = Rect::from_center_size(
                        pos2(inset.left() + 2.0, rr.center().y),
                        vec2(3.0, rr.height() * 0.5),
                    );
                    bp.rect_filled(line, 1.5, mark);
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
            let c = &self.s.columns[k];
            if p.x >= x && p.x < x + c.width {
                return c.key == SortKey::Path;
            }
            x += c.width;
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
            let (w, key) = (self.s.columns[c].width, self.s.columns[c].key);
            let cell = Rect::from_min_size(pos2(x, rr.top()), vec2(w, rr.height()));
            x += w;
            if cell.right() < rr.left() || cell.left() > rr.right() {
                continue;
            }
            let clip = bp.with_clip_rect(cell.intersect(bp.clip_rect()));
            let mut left = cell.left() + PAD;
            let mut job = LayoutJob::default();
            if key == SortKey::Name {
                if let Some(t) = self.icons.get(&ix.full_path(id), &ext, dir) {
                    let r = Rect::from_center_size(
                        pos2(left + 8.0, cell.center().y),
                        Vec2::splat(16.0),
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
                left += 24.0;
                let name = ix.name(id);
                if self.east_asian.is_none() && name.chars().any(|c| c >= '\u{2E80}') {
                    self.east_asian = Some(true);
                    bp.ctx().request_repaint();
                }
                let mut at = 0;
                let mut add =
                    |s: &str, f: &FontId| job.append(s, 0.0, TextFormat::simple(f.clone(), color));
                for (a, b) in highlight(name, marks) {
                    add(&name[at..a], &look.font);
                    add(&name[a..b], &look.bold);
                    at = b;
                }
                add(&name[at..], &look.font);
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
