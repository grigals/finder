//! The menu and the dialogs.
use super::{App, Dialog, Tab};
use crate::kit::Look;
use crate::settings::Bookmark;
use crate::shell;
use crate::theme::{self, pal};
use crate::ui::{icon_button, new_window, paint_button, symbol};
use eframe::egui::{self, Align2, Key, pos2, vec2};

fn item(ui: &mut egui::Ui, on: bool, t: &str, key: &str) -> bool {
    ui.add_enabled(on, egui::Button::new(t).shortcut_text(key))
        .clicked()
}

/// Something that is on or off.
fn check(ui: &mut egui::Ui, on: bool, t: &str, key: &str) -> bool {
    ui.add(egui::Button::selectable(on, t).shortcut_text(key))
        .clicked()
}

/// A dialog in the middle, with a title and a button to close it.
pub(super) fn window(
    ctx: &egui::Context,
    title: &str,
    open: &mut bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(20.0);
    egui::Window::new(title)
        .title_bar(false)
        .resizable(false)
        .frame(frame)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.label(egui::RichText::new(title).heading());
            // Beside the title, without making the dialog any wider.
            let edge = ui.max_rect();
            ui.add_space(10.0);
            add(ui);
            let at = pos2(ui.min_rect().right() - 12.0, edge.top() + 12.0);
            let r = egui::Rect::from_center_size(at, vec2(32.0, 32.0));
            let b = ui.interact(r, ui.scope_id().with("close"), egui::Sense::click());
            paint_button(ui, r, &b, symbol::CLEAR, "Close", false);
            if b.on_hover_text("Close (Esc)").clicked() {
                *open = false;
            }
        });
}

impl App {
    pub(super) fn menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let any = self.count() > 0;
        let button = icon_button(ui, symbol::MORE, "Menu (F10)", false);
        if std::mem::take(&mut self.open_menu) {
            egui::Popup::open_id(&ctx, egui::Popup::default_response_id(&button));
        }
        egui::Popup::menu(&button).show(|ui| {
            ui.set_min_width(230.0);
            if item(ui, true, "New window", "Ctrl+N") {
                new_window();
            }
            if item(ui, true, "Find duplicates", "Ctrl+Shift+D") {
                self.dialog = Some(Dialog::Duplicates);
            }
            if item(ui, true, "Disk space", "Ctrl+Shift+S") {
                self.dialog = Some(Dialog::Space);
            }
            if item(ui, any, "Export results...", "Ctrl+S") {
                self.export();
            }
            if item(ui, true, "Refresh", "F5") {
                self.asked = None;
            }
            ui.separator();
            ui.menu_button("Bookmarks", |ui| self.bookmarks(ui));
            ui.menu_button("Recent searches", |ui| {
                ui.set_min_width(200.0);
                if self.s.history.is_empty() {
                    ui.weak("Searches you open a file from appear here");
                    return;
                }
                let mut recent = self.s.history.iter().take(20);
                let pick = recent.find(|h| ui.button(h.as_str()).clicked()).cloned();
                if let Some(p) = pick {
                    self.text = p;
                }
                ui.separator();
                if ui.button("Clear").clicked() {
                    self.s.history.clear();
                }
            });
            ui.separator();
            if check(ui, self.s.preview, "Preview pane", "Alt+P") {
                self.s.preview = !self.s.preview;
            }
            if check(ui, self.on_top, "Always on top", "Ctrl+T") {
                self.toggle_top(&ctx);
            }
            if check(ui, self.full_screen, "Full screen", "F11") {
                self.toggle_full(&ctx);
            }
            ui.separator();
            if item(ui, true, "Settings", "Ctrl+,") {
                self.open_options(Tab::General);
            }
            if item(ui, true, "Shortcuts", "F1") {
                self.open_options(Tab::Help);
            }
            ui.separator();
            if item(ui, true, "Exit", "Ctrl+Q") {
                self.exit(&ctx);
            }
        });
    }

    fn bookmarks(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(200.0);
        if item(ui, true, "Add...", "Ctrl+D") {
            self.dialog = Some(Dialog::Bookmark {
                name: self.text.clone(),
            });
        }
        if self.s.bookmarks.is_empty() {
            return;
        }
        if item(ui, true, "Organize...", "") {
            self.dialog = Some(Dialog::Organize);
        }
        ui.separator();
        let mut all = self.s.bookmarks.iter();
        let pick = all.find(|b| ui.button(&b.name).clicked()).cloned();
        if let Some(b) = pick {
            self.recall(b);
        }
    }

    pub(super) fn recall(&mut self, b: Bookmark) {
        self.text = b.text;
        self.s.filter = b.filter;
        self.s.opts = b.opts;
        self.focus_search = true;
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else {
            return;
        };
        let mut open = true;
        let mut done = false;
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        match &mut d {
            Dialog::Rename {
                path,
                name,
                error,
                first,
            } => {
                window(ctx, "Rename", &mut open, |ui| {
                    ui.set_width(420.0);
                    ui.weak(path.as_str());
                    let mut out = egui::TextEdit::singleline(name)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(10, 7))
                        .show(ui);
                    if *first {
                        *first = false;
                        out.response.request_focus();
                        let stem = name.rfind('.').filter(|k| *k > 0).unwrap_or(name.len());
                        let end = egui::text::CCursor::new(name[..stem].chars().count());
                        out.state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                end,
                            )));
                        out.state.clone().store(ui.ctx(), out.response.id);
                    }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    if let Some(e) = error {
                        ui.colored_label(pal().danger, e.as_str());
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if theme::button(ui, "", "Rename", Look::Primary, true) || enter {
                            match shell::rename(path, name.trim()) {
                                Ok(()) => done = true,
                                Err(e) => *error = Some(e),
                            }
                        }
                        done |= theme::button(ui, "", "Cancel", Look::Secondary, true);
                    });
                });
            }
            Dialog::Bookmark { name } => {
                window(ctx, "Add to Bookmarks", &mut open, |ui| {
                    ui.set_width(360.0);
                    ui.label("Name");
                    let edit = egui::TextEdit::singleline(name).desired_width(f32::INFINITY);
                    let r = ui.add(edit.margin(egui::Margin::symmetric(10, 7)));
                    if !r.has_focus() && !r.lost_focus() {
                        r.request_focus();
                    }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let add = theme::button(ui, "", "Add", Look::Primary, true);
                        if (add || enter) && !name.trim().is_empty() {
                            self.s.bookmarks.push(Bookmark {
                                name: name.trim().to_string(),
                                text: self.text.clone(),
                                filter: self.s.filter,
                                opts: self.s.opts,
                            });
                            done = true;
                        }
                        done |= theme::button(ui, "", "Cancel", Look::Secondary, true);
                    });
                });
            }
            Dialog::Organize => {
                window(ctx, "Bookmarks", &mut open, |ui| {
                    ui.set_width(380.0);
                    let mut del = None;
                    for (k, b) in self.s.bookmarks.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut b.name).desired_width(290.0));
                            if ui.button("Remove").clicked() {
                                del = Some(k);
                            }
                        });
                    }
                    if let Some(k) = del {
                        self.s.bookmarks.remove(k);
                    }
                    if self.s.bookmarks.is_empty() {
                        ui.weak("No bookmarks yet");
                    }
                    done |= theme::button(ui, "", "Close", Look::Secondary, true);
                });
            }
            Dialog::Options(_) | Dialog::Duplicates | Dialog::Space => {}
        }
        if open && !done && !esc && self.dialog.is_none() {
            self.dialog = Some(d);
        } else {
            self.focus_search = !self.list_focus;
        }
    }
}
