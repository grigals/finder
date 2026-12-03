//! The menu and the dialogs.
use super::{Act, App, Dialog, FILTERS, Tab, title};
use crate::engine::Msg;
use crate::search::SortKey;
use crate::settings::{Bookmark, Theme};
use crate::ui::{KEYS, SYNTAX, icon_button, new_window, paint_button, symbol, table_text};
use crate::{shell, update};
use eframe::egui::{self, Align2, Color32, Key, pos2, vec2};
use std::time::Duration;

fn item(ui: &mut egui::Ui, on: bool, t: &str, key: &str) -> bool {
    ui.add_enabled(on, egui::Button::new(t).shortcut_text(key))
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
            ui.label(egui::RichText::new(title).size(20.0));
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
        let has = !self.sel.is_empty();
        let any = self.count() > 0;
        let button = icon_button(ui, symbol::MENU, "Menu", false);
        if std::mem::take(&mut self.open_menu) {
            egui::Popup::open_id(&ctx, egui::Popup::default_response_id(&button));
        }
        egui::Popup::menu(&button).show(|ui| {
            ui.set_min_width(170.0);
            ui.menu_button("File", |ui| {
                ui.set_min_width(220.0);
                if item(ui, true, "New Search Window", "Ctrl+N") {
                    new_window();
                }
                if item(ui, any, "Export Results...", "Ctrl+S") {
                    self.export();
                }
                ui.separator();
                for (a, t, k) in [
                    (Act::Open, "Open", "Enter"),
                    (Act::OpenFolder, "Open Path", "Ctrl+Enter"),
                    (Act::Explore, "Explore", ""),
                    (Act::Admin, "Run as Administrator", ""),
                ] {
                    if item(ui, has, t, k) {
                        self.act(a);
                    }
                }
                ui.separator();
                if item(ui, true, "Close", "Ctrl+W") {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if item(ui, true, "Exit", "Ctrl+Q") {
                    self.exit(&ctx);
                }
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(240.0);
                for (a, t, k) in [
                    (Act::Cut, "Cut", "Ctrl+X"),
                    (Act::Copy, "Copy", "Ctrl+C"),
                    (Act::CopyPath, "Copy Full Name", "Ctrl+Shift+C"),
                    (Act::CopyName, "Copy Name", ""),
                    (Act::CopyFolder, "Copy Path", ""),
                ] {
                    if item(ui, has, t, k) {
                        self.act(a);
                    }
                }
                ui.separator();
                for (a, t, k) in [
                    (Act::Rename, "Rename...", "F2"),
                    (Act::Delete, "Delete", "Del"),
                    (Act::DeleteForever, "Delete Permanently", "Shift+Del"),
                    (Act::Properties, "Properties", "Alt+Enter"),
                ] {
                    if item(ui, has, t, k) {
                        self.act(a);
                    }
                }
                ui.separator();
                if item(ui, any, "Select All", "Ctrl+A") {
                    self.select_all();
                    self.list_focus = true;
                }
                if item(ui, any, "Invert Selection", "")
                    && let Some(r) = &self.res
                {
                    self.sel = r
                        .ids
                        .iter()
                        .copied()
                        .filter(|i| !self.sel.contains(i))
                        .collect();
                    self.sel_bytes = None;
                }
            });
            ui.menu_button("View", |ui| {
                ui.set_min_width(220.0);
                ui.checkbox(&mut self.s.filter_bar, "Filters");
                ui.checkbox(&mut self.s.status_bar, "Status Bar");
                ui.checkbox(&mut self.s.compact, "Compact Rows");
                ui.checkbox(&mut self.s.stripes, "Striped Rows");
                ui.checkbox(&mut self.s.glass, "Glass");
                ui.checkbox(&mut self.s.preview, "Preview   (Alt+P)");
                ui.menu_button("Columns", |ui| {
                    for c in self.s.columns.iter_mut().skip(1) {
                        ui.checkbox(&mut c.shown, title(c.key));
                    }
                });
                ui.menu_button("Sort By", |ui| {
                    ui.set_min_width(180.0);
                    for (k, t) in [
                        (SortKey::Name, "Ctrl+1"),
                        (SortKey::Path, "Ctrl+2"),
                        (SortKey::Size, "Ctrl+3"),
                        (SortKey::Ext, "Ctrl+4"),
                        (SortKey::Type, "Ctrl+5"),
                        (SortKey::Modified, "Ctrl+6"),
                        (SortKey::Created, "Ctrl+7"),
                        (SortKey::Attributes, ""),
                    ] {
                        if ui
                            .add(
                                egui::Button::selectable(self.s.sort == k, title(k))
                                    .shortcut_text(t),
                            )
                            .clicked()
                            && self.s.sort != k
                        {
                            self.sort_by(k);
                        }
                    }
                    ui.separator();
                    ui.radio_value(&mut self.s.desc, false, "Ascending");
                    ui.radio_value(&mut self.s.desc, true, "Descending");
                    ui.separator();
                    ui.checkbox(&mut self.s.folders_first, "Folders First");
                });
                ui.menu_button("Theme", |ui| {
                    for (t, n) in [
                        (Theme::Light, "Light"),
                        (Theme::Dark, "Dark"),
                        (Theme::System, "Same as Windows"),
                    ] {
                        ui.radio_value(&mut self.s.theme, t, n);
                    }
                });
                ui.menu_button("Text Size", |ui| {
                    for (z, n) in [
                        (0.85, "Smaller"),
                        (1.0, "Normal"),
                        (1.2, "Larger"),
                        (1.5, "Largest"),
                    ] {
                        ui.radio_value(&mut self.s.zoom, z, n);
                    }
                });
                ui.separator();
                if item(ui, true, "Refresh", "F5") {
                    self.asked = None;
                }
                let mut top = self.on_top;
                if ui.checkbox(&mut top, "Always on Top").clicked() {
                    self.toggle_top(&ctx);
                }
                if item(ui, true, "Full Screen", "F11") {
                    self.toggle_full(&ctx);
                }
            });
            ui.menu_button("Search", |ui| {
                ui.set_min_width(230.0);
                let o = &mut self.s.opts;
                ui.checkbox(&mut o.case, "Match Case   (Ctrl+I)");
                ui.checkbox(&mut o.word, "Match Whole Word   (Ctrl+B)");
                ui.checkbox(&mut o.path, "Match Path   (Ctrl+U)");
                ui.checkbox(&mut o.diacritics, "Match Diacritics   (Ctrl+M)");
                ui.checkbox(&mut o.regex, "Enable Regex   (Ctrl+R)");
                ui.separator();
                for (k, f) in FILTERS.iter().enumerate() {
                    ui.radio_value(&mut self.s.filter, k, f.0);
                }
                ui.separator();
                ui.menu_button("Search History", |ui| {
                    if self.s.history.is_empty() {
                        ui.weak("Searches you open a file from appear here");
                        return;
                    }
                    let pick = self
                        .s
                        .history
                        .iter()
                        .take(20)
                        .find(|h| ui.button(h.as_str()).clicked())
                        .cloned();
                    if let Some(p) = pick {
                        self.text = p;
                    }
                    ui.separator();
                    if ui.button("Clear History").clicked() {
                        self.s.history.clear();
                    }
                });
            });
            ui.menu_button("Bookmarks", |ui| {
                ui.set_min_width(200.0);
                if item(ui, true, "Add to Bookmarks...", "Ctrl+D") {
                    self.dialog = Some(Dialog::Bookmark {
                        name: self.text.clone(),
                    });
                }
                if item(
                    ui,
                    !self.s.bookmarks.is_empty(),
                    "Organize Bookmarks...",
                    "",
                ) {
                    self.dialog = Some(Dialog::Organize);
                }
                if !self.s.bookmarks.is_empty() {
                    ui.separator();
                }
                let pick = self
                    .s
                    .bookmarks
                    .iter()
                    .find(|b| ui.button(&b.name).clicked())
                    .cloned();
                if let Some(b) = pick {
                    self.text = b.text;
                    self.s.filter = b.filter;
                    self.s.opts = b.opts;
                }
            });
            ui.menu_button("Tools", |ui| {
                ui.set_min_width(290.0);
                if item(ui, true, "Options...", "Ctrl+P") {
                    self.open_options(Tab::General);
                }
                if item(ui, true, "Places to Index...", "") {
                    self.open_options(Tab::Places);
                }
                if item(ui, true, "Find Duplicates in Folders...", "") {
                    self.dialog = Some(Dialog::Duplicates);
                }
                if item(ui, true, "Duplicates Among Results", "") {
                    let t = self.text.trim().to_string();
                    if !t.to_lowercase().contains("dupecontent:") {
                        self.text = format!("dupecontent: {t}").trim().to_string();
                    }
                    self.s.sort = SortKey::Size;
                    self.s.desc = true;
                }
                if item(ui, true, "Connect an AI...", "") {
                    self.dialog = Some(Dialog::Ai { copied: None });
                }
                let idle = !self.e.status.lock().indexing;
                if item(ui, idle, "Rebuild Index Now", "") {
                    self.e.send(Msg::Rescan);
                }
                ui.separator();
                if item(
                    ui,
                    !shell::elevated(),
                    "Restart as Administrator (fastest indexing)",
                    "",
                ) {
                    self.elevate(&ctx);
                }
            });
            ui.menu_button("Help", |ui| {
                ui.set_min_width(180.0);
                if item(ui, true, "Search Syntax", "F1") {
                    self.dialog = Some(Dialog::Syntax);
                }
                if item(ui, true, "Keyboard Shortcuts", "") {
                    self.dialog = Some(Dialog::Keys);
                }
                if item(
                    ui,
                    crate::crash::dir().is_some_and(|d| d.exists()),
                    "Open Crash Reports",
                    "",
                ) && let Some(d) = crate::crash::dir()
                {
                    shell::explore(&d.to_string_lossy());
                }
                if item(ui, true, "Check for Updates", "") {
                    let c = ctx.clone();
                    update::check(true, move || c.request_repaint());
                }
                if item(ui, true, "About", "") {
                    self.dialog = Some(Dialog::About);
                }
            });
        });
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
                        ui.colored_label(Color32::from_rgb(200, 60, 40), e.as_str());
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Rename").clicked() || enter {
                            match shell::rename(path, name.trim()) {
                                Ok(()) => done = true,
                                Err(e) => *error = Some(e),
                            }
                        }
                        done |= ui.button("Cancel").clicked();
                    });
                });
            }
            Dialog::Bookmark { name } => {
                window(ctx, "Add to Bookmarks", &mut open, |ui| {
                    ui.set_width(360.0);
                    ui.label("Name");
                    let r = ui.text_edit_singleline(name);
                    if !r.has_focus() && !r.lost_focus() {
                        r.request_focus();
                    }
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if (ui.button("Add").clicked() || enter) && !name.trim().is_empty() {
                            self.s.bookmarks.push(Bookmark {
                                name: name.trim().to_string(),
                                text: self.text.clone(),
                                filter: self.s.filter,
                                opts: self.s.opts,
                            });
                            done = true;
                        }
                        done |= ui.button("Cancel").clicked();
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
                    done |= ui.button("Close").clicked();
                });
            }
            Dialog::Options(_) | Dialog::Duplicates => {}
            Dialog::Ai { copied } => {
                window(ctx, "Connect an AI", &mut open, |ui| {
                    ui.set_width(540.0);
                    ui.label("An AI program that supports MCP can find files for you through Swiftfind. It sees file and folder names, places, sizes and dates. It can't read what is inside files, or open, change or delete anything.");
                    ui.add_space(6.0);
                    ui.strong("Most AI programs: add this to their MCP settings");
                    let mut t = crate::mcp::config();
                    ui.add(
                        egui::TextEdit::multiline(&mut t)
                            .code_editor()
                            .desired_rows(8)
                            .desired_width(f32::INFINITY),
                    );
                    if ui
                        .button(if *copied == Some("json") {
                            "Copied"
                        } else {
                            "Copy settings"
                        })
                        .clicked()
                    {
                        shell::copy_text(&t);
                        *copied = Some("json");
                    }
                    ui.add_space(6.0);
                    ui.strong("Claude Code: run this once in a terminal");
                    let mut c = crate::mcp::claude_code();
                    ui.add(
                        egui::TextEdit::multiline(&mut c)
                            .code_editor()
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    if ui
                        .button(if *copied == Some("code") {
                            "Copied"
                        } else {
                            "Copy command"
                        })
                        .clicked()
                    {
                        shell::copy_text(&c);
                        *copied = Some("code");
                    }
                    ui.add_space(6.0);
                    ui.label("Then restart the AI program and ask, for example, \"find the PDFs I changed this week\".");
                    ui.weak("It works best while Swiftfind is open. If Swiftfind is closed, the AI connection keeps an index of its own.");
                });
            }
            Dialog::Syntax => {
                window(ctx, "Search Syntax", &mut open, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, |ui| table_text(ui, "syntax", &SYNTAX));
                });
            }
            Dialog::Keys => {
                window(ctx, "Keyboard Shortcuts", &mut open, |ui| {
                    let room = (ui.ctx().content_rect().height() - 120.0).max(100.0);
                    egui::ScrollArea::vertical()
                        .max_height(room)
                        .show(ui, |ui| table_text(ui, "keys", &KEYS));
                });
            }
            Dialog::About => {
                let st = self.e.status.lock().clone();
                let (count, bytes) = {
                    let ix = self.e.index.read();
                    (ix.alive as u64, ix.memory() as u64)
                };
                let ms = |d: Option<Duration>| {
                    d.map_or("-".to_string(), |d| {
                        if d.as_secs() > 0 {
                            format!("{:.1} s", d.as_secs_f64())
                        } else {
                            format!("{} ms", d.as_millis())
                        }
                    })
                };
                let rows = [
                    ("Files and folders", shell::thousands(count)),
                    ("Places", st.drives.clone()),
                    ("Last full index", ms(st.last_scan)),
                    ("Saved index opened in", ms(st.loaded_in)),
                    (
                        "Index method",
                        if st.fast {
                            "Drive file table".into()
                        } else {
                            "Folder by folder".into()
                        },
                    ),
                    ("Index size in memory", shell::big_size(bytes)),
                    ("Program memory", shell::big_size(shell::memory())),
                    (
                        "Administrator",
                        if shell::elevated() {
                            "Yes".into()
                        } else {
                            "No".into()
                        },
                    ),
                ];
                window(ctx, "About", &mut open, |ui| {
                    ui.set_width(360.0);
                    ui.heading("Swiftfind");
                    ui.label("Finds files and folders by name, instantly. Written in Rust.");
                    ui.add_space(6.0);
                    egui::Grid::new("about").num_columns(2).show(ui, |ui| {
                        for (a, b) in rows {
                            ui.label(a);
                            ui.label(b);
                            ui.end_row();
                        }
                    });
                });
            }
        }
        if open && !done && !esc && self.dialog.is_none() {
            self.dialog = Some(d);
        } else {
            self.focus_search = !self.list_focus;
        }
    }
}
