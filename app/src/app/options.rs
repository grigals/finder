//! Settings: a page of its own, where every change counts at once.
use super::{App, Dialog, Tab, pages};
use crate::engine::Msg;
use crate::keys::{self, Hotkey, OFF, SUGGESTED};
use crate::settings::{self, Glass, Settings, Theme};
use crate::theme::{self, body, bold, pal};
use crate::ui::{accent, symbol};
use crate::{popup, shell, tray};
use eframe::egui::{self, Align, Key, Layout, Sense, vec2};
use std::sync::atomic::Ordering::SeqCst;
use std::time::Instant;

/// The pages: name, symbol, what it is about, and what can be found on it.
const TABS: [(Tab, &str, &str, &str, &[&str]); 10] = [
    (
        Tab::General,
        "General",
        symbol::SETTINGS,
        "How Finder starts and behaves",
        &[
            "Start with Windows",
            "Keep running when the window is closed",
            "Open with Win+Alt+Space",
        ],
    ),
    (
        Tab::Appearance,
        "Appearance",
        symbol::COLOR,
        "Colours, glass and size",
        &[
            "Theme",
            "Colour",
            "Size",
            "Glass",
            "See-through",
            "Text size",
            "Compact rows",
            "Striped rows",
            "Preview pane",
            "List at the side",
            "Filters below the search box",
            "Status bar",
            "Columns",
        ],
    ),
    (
        Tab::Search,
        "Search",
        symbol::FILTER,
        "What matches, and how it is listed",
        &[
            "Match case",
            "Match whole words",
            "Match the whole path",
            "Tell é from e",
            "Regular expressions",
            "Kind of files",
            "Sort by",
            "Folders first",
            "Open with a single click",
            "Remember searches",
        ],
    ),
    (
        Tab::Glance,
        "Glance",
        symbol::SEARCH,
        "The quick search that opens over any program",
        &[
            "Keys",
            "How many to list",
            "Rows on show",
            "Installed apps",
            "See-through glass",
        ],
    ),
    (
        Tab::Index,
        "Index",
        symbol::DRIVE,
        "Where Finder looks, and what it leaves out",
        &[
            "All drives in this PC",
            "USB drives",
            "Other folders and network places",
            "Hidden files and folders",
            "System files and folders",
            "Leave out",
            "Rebuild the index",
            "Administrator",
            "Always start as administrator",
        ],
    ),
    (
        Tab::Ai,
        "AI tools",
        symbol::LINK,
        "Let an AI program find files for you",
        &["Most AI programs", "Claude Code"],
    ),
    (
        Tab::Help,
        "Shortcuts",
        symbol::HELP,
        "Keyboard shortcuts and search syntax",
        &["Keyboard shortcuts", "Search syntax"],
    ),
    (
        Tab::Files,
        "Backup and files",
        symbol::FOLDER,
        "Where settings and the index are kept, and starting over",
        &["Settings file", "Index file", "Reset all settings"],
    ),
    (
        Tab::Updates,
        "Updates",
        symbol::SYNC,
        "New versions from GitHub",
        &[
            "Check automatically",
            "Include test versions",
            "GitHub address",
        ],
    ),
    (
        Tab::About,
        "About",
        symbol::INFO,
        "",
        &[
            "Source and releases",
            "Index",
            "Details for a report",
            "Crash reports",
            "Licence",
        ],
    ),
];

/// The settings whose names contain the text, with their pages.
fn look(text: &str) -> Vec<(Tab, &'static str, &'static str)> {
    let t = text.trim().to_lowercase();
    TABS.iter()
        .flat_map(|p| p.4.iter().map(|n| (p.0, p.1, *n)))
        .filter(|f| f.1.to_lowercase().contains(&t) || f.2.to_lowercase().contains(&t))
        .collect()
}

/// What the page itself remembers while it is open.
pub(super) struct Page {
    pub tab: Tab,
    pub place: String,
    pub exclude: String,
    /// What is looked for among the settings, and in the help.
    pub find: String,
    pub help: String,
    /// What was copied last.
    pub copied: Option<&'static str>,
    /// Asked to start again as administrator.
    pub elevate: bool,
    /// Another page to show.
    pub next: Option<Tab>,
    /// The address for updates while it is written.
    pub from: Option<String>,
    auto: bool,
    /// Choosing keys, and what was wrong with the last ones.
    choosing: bool,
    /// Choosing has begun or ended.
    turned: bool,
    wrong: Option<String>,
    /// "Reset all settings" was pressed once and waits to be confirmed.
    resetting: bool,
    /// The places when the page was opened; they are only read again once it is left.
    before: Box<Settings>,
}

impl Page {
    pub fn new(tab: Tab, s: &Settings) -> Page {
        Page {
            tab,
            place: String::new(),
            exclude: String::new(),
            find: String::new(),
            help: String::new(),
            copied: None,
            elevate: false,
            next: None,
            from: None,
            auto: shell::starts_with_windows(),
            choosing: false,
            turned: false,
            wrong: None,
            resetting: false,
            before: Box::new(s.clone()),
        }
    }
}

/// A group of rows on a surface of its own.
pub(super) fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let p = pal();
    egui::Frame::new()
        .fill(p.card)
        .stroke((1.0, p.line))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::symmetric(16, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(8.0);
}

pub(super) fn line(ui: &mut egui::Ui) {
    let c = pal().line;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, (1.0, c));
}

/// The setting that was just found, for a moment.
fn mark_id() -> egui::Id {
    egui::Id::unique("found setting")
}

/// Brings a setting into view when it is the one that was found.
fn found(ui: &egui::Ui, name: &str, r: egui::Rect) {
    let Some((n, at)) = ui.data(|d| d.get_temp::<(&'static str, Instant)>(mark_id())) else {
        return;
    };
    let age = at.elapsed().as_secs_f32();
    if n != name || age > 2.0 {
        return;
    }
    if age < 0.3 {
        ui.scroll_to_rect(r, Some(Align::Center));
    }
    let c = accent().gamma_multiply(0.25 * (1.0 - age / 2.0));
    ui.painter().rect_filled(r.expand2(vec2(8.0, 0.0)), 5.0, c);
    ui.ctx().request_repaint();
}

/// One thing to choose: what it is on the left, the choice on the right.
pub(super) fn row(ui: &mut egui::Ui, title: &str, more: &str, right: impl FnOnce(&mut egui::Ui)) {
    let all = ui.horizontal(|ui| {
        ui.set_min_height(if more.is_empty() { 42.0 } else { 56.0 });
        let width = (ui.available_width() - 300.0).max(ui.available_width() * 0.45);
        ui.allocate_ui_with_layout(
            vec2(width, ui.available_height()),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(if more.is_empty() { 11.0 } else { 9.0 });
                ui.label(egui::RichText::new(title).font(body(&pal(), 0.0)));
                if !more.is_empty() {
                    ui.label(egui::RichText::new(more).font(body(&pal(), -2.0)).weak());
                }
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    found(ui, title, all.response.rect);
}

pub(super) fn toggle(ui: &mut egui::Ui, on: &mut bool, title: &str, more: &str) -> bool {
    let mut changed = false;
    row(ui, title, more, |ui| {
        changed = theme::toggle(ui, on, title).changed();
    });
    changed
}

fn percent(ui: &mut egui::Ui, v: &mut u8, title: &str, more: &str) {
    row(ui, title, more, |ui| {
        ui.spacing_mut().slider_width = 130.0;
        theme::slider(ui);
        ui.add(egui::Slider::new(v, 0..=100).suffix("%"));
    });
}

pub(super) fn heading(ui: &mut egui::Ui, t: &str) {
    ui.add_space(6.0);
    let p = pal();
    let r = ui
        .label(egui::RichText::new(t).font(bold(&pal(), -1.0)).color(p.dim))
        .rect;
    found(ui, t, r);
    ui.add_space(2.0);
}

pub(super) fn places(ui: &mut egui::Ui, v: &mut Vec<String>, add: &mut String, none: &str) {
    card(ui, |ui| {
        if v.is_empty() {
            row(ui, none, "", |_| {});
        }
        let mut gone = None;
        for (k, p) in v.iter().enumerate() {
            row(ui, p, "", |ui| {
                if ui.button("Remove").clicked() {
                    gone = Some(k);
                }
            });
            line(ui);
        }
        if let Some(k) = gone {
            v.remove(k);
        }
        ui.horizontal(|ui| {
            ui.set_min_height(44.0);
            let room = (ui.available_width() - 150.0).max(80.0);
            let r = ui.add(
                egui::TextEdit::singleline(add)
                    .hint_text("C:\\Folder")
                    .desired_width(room),
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.button("Add").clicked() || enter) && !add.trim().is_empty() {
                v.push(add.trim().to_string());
                add.clear();
            }
            if ui.button("Browse...").clicked()
                && let Some(p) = rfd::FileDialog::new().pick_folder()
            {
                v.push(p.to_string_lossy().into_owned());
            }
        });
    });
}

/// The options, if they are what is open. The other dialogs stay where they are.
fn take_page(d: &mut Option<Dialog>) -> Option<Page> {
    match d.take_if(|d| matches!(d, Dialog::Options(_))) {
        Some(Dialog::Options(p)) => Some(p),
        _ => None,
    }
}

/// The room around what is on a page.
pub(super) const PAGE: egui::Margin = egui::Margin {
    left: 22,
    right: 14,
    top: 16,
    bottom: 12,
};

impl App {
    /// Shown instead of the search while the options are open. True when it was.
    pub(super) fn options(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(mut page) = take_page(&mut self.dialog) else {
            return false;
        };
        let mut s = self.s.clone();
        let room = ui.available_width();
        let wide = room >= theme::SIDE_LEAST;
        let mut leave = ui.input(|i| i.key_pressed(Key::Escape)) && !page.choosing;
        for text in [&mut page.find, &mut page.help] {
            if leave && !text.is_empty() {
                text.clear();
                leave = false;
            }
        }
        if wide {
            let narrow = theme::side_narrow(s.side_narrow, room);
            theme::side_panel("options", narrow).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                theme::side_button(ui, &mut s.side_narrow, room);
                leave |= theme::nav(ui, symbol::BACK, "Back to search", None, false)
                    .on_hover_text("Esc")
                    .clicked();
                ui.add_space(6.0);
                if narrow {
                    // Out of sight, it would keep hiding the page.
                    page.find.clear();
                } else {
                    page.finder(ui);
                    ui.add_space(8.0);
                }
                for (t, name, icon, _, _) in TABS {
                    let on = page.tab == t && page.find.is_empty();
                    if theme::nav(ui, icon, name, None, on).clicked() {
                        page.go(t);
                    }
                }
            });
        }
        egui::CentralPanel::default()
            .frame(self.paper(wide).inner_margin(PAGE))
            .show(ui, |ui| {
                if !wide {
                    ui.horizontal_wrapped(|ui| {
                        leave |= back(ui);
                        for (t, name, _, _, _) in TABS {
                            if ui.selectable_label(page.tab == t, name).clicked() {
                                page.go(t);
                            }
                        }
                    });
                    page.finder(ui);
                    ui.add_space(8.0);
                }
                if !page.find.trim().is_empty() {
                    page.findings(ui);
                    return;
                }
                let Some((_, name, _, about, _)) = TABS.into_iter().find(|t| t.0 == page.tab)
                else {
                    return;
                };
                ui.label(egui::RichText::new(name).heading());
                if !about.is_empty() {
                    ui.label(egui::RichText::new(about).weak());
                }
                self.notice_line(ui);
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .id_salt(name)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(760.0));
                        match page.tab {
                            Tab::General => self.general(ui, &mut s, &mut page),
                            Tab::Appearance => appearance(ui, &mut s),
                            Tab::Glance => self.glance(ui, &mut s, &mut page),
                            Tab::Search => pages::searching(ui, &mut s),
                            Tab::Index => self.indexed(ui, &mut s, &mut page),
                            Tab::Ai => pages::ai(ui, &mut page),
                            Tab::Help => pages::help(ui, &mut page),
                            Tab::Files => self.files(ui, &mut s, &mut page),
                            Tab::Updates => self.updates(ui, &mut s, &mut page),
                            Tab::About => self.about(ui, &mut page),
                        }
                    });
            });
        if let Some(t) = page.next.take() {
            page.go(t);
        }
        if page.choosing && !ui.input(|i| i.focused) {
            page.choose(false);
        }
        self.take(s);
        if std::mem::take(&mut page.elevate) {
            let ctx = ui.ctx().clone();
            self.elevate(&ctx);
        }
        if std::mem::take(&mut page.turned) {
            if page.choosing && self.popup.is_some() {
                // The keys in use now would otherwise open Glance.
                tray::configure(self.s.tray, false, OFF);
            } else {
                self.listen();
            }
        }
        if leave {
            page.go(Tab::General);
            for (v, t) in [
                (&mut self.s.folders, &page.place),
                (&mut self.s.excluded, &page.exclude),
            ] {
                if !t.trim().is_empty() {
                    v.push(t.trim().to_string());
                }
            }
            self.moved(&page.before);
            self.listen();
            self.save();
            self.focus_search = true;
        } else {
            self.dialog = Some(Dialog::Options(page));
        }
        true
    }

    /// Puts changed settings to work.
    pub(super) fn take(&mut self, s: Settings) {
        let keys = |s: &Settings| (s.tray, s.hotkey, s.quick);
        let other = keys(&s) != keys(&self.s);
        self.s = s;
        if other {
            self.listen();
        }
    }

    /// Reads the places anew, if they aren't the same as before.
    pub(super) fn moved(&mut self, before: &Settings) {
        if before.roots() != self.s.roots() || before.rules() != self.s.rules() {
            self.e.send(Msg::Configure(Box::new(self.s.clone())));
        }
    }

    /// Takes the keys that work everywhere.
    fn listen(&mut self) {
        if self.popup.is_some() {
            self.quick_told = true; // the page says so itself
            tray::configure(self.s.tray, self.s.hotkey, self.s.quick);
        }
    }

    fn general(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        heading(ui, "Startup");
        card(ui, |ui| {
            let on = page.auto;
            if toggle(
                ui,
                &mut page.auto,
                "Start with Windows",
                "Waits in the background until you need it",
            ) {
                if self.transient || !shell::start_with_windows(page.auto) {
                    page.auto = on;
                    self.notice = Some((
                        "Windows didn't allow changing what starts with it".into(),
                        Instant::now(),
                    ));
                } else if page.auto {
                    s.tray = true;
                }
            }
            line(ui);
            toggle(
                ui,
                &mut s.tray,
                "Keep running when the window is closed",
                "Stays in the notification area, so Glance is always there",
            );
        });
        heading(ui, "Shortcut");
        card(ui, |ui| {
            toggle(
                ui,
                &mut s.hotkey,
                "Open with Win+Alt+Space",
                "Brings up this window from any program",
            );
        });
    }

    fn glance(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        heading(ui, "Shortcut");
        card(ui, |ui| {
            let state = if page.choosing {
                "Press the keys together. Esc cancels.".to_string()
            } else if let Some(w) = &page.wrong {
                w.clone()
            } else if s.quick == OFF {
                "No keys open Glance".into()
            } else if tray::QUICK_TAKEN.load(SeqCst) {
                "Another program already uses these keys".into()
            } else {
                "Opens Glance from any program".into()
            };
            row(ui, "Keys", &state, |ui| {
                let text = if page.choosing {
                    "Press keys...".to_string()
                } else {
                    s.quick.to_string()
                };
                let b = egui::Button::new(egui::RichText::new(text).font(body(&pal(), 0.0)))
                    .min_size(vec2(150.0, 30.0))
                    .selected(page.choosing);
                if ui
                    .add(b)
                    .on_hover_text("Click, then press the keys you want")
                    .clicked()
                {
                    page.choose(!page.choosing);
                }
            });
            if page.choosing {
                if let Some(k) = keys::caught() {
                    page.choose(false);
                    if k.vk == ESC && k.mods == 0 {
                        // as it was
                    } else if k.usable() {
                        s.quick = k;
                    } else {
                        page.wrong = Some(format!("Add Ctrl, Alt or Win to {k}"));
                    }
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
            }
            line(ui);
            ui.horizontal_wrapped(|ui| {
                ui.set_min_height(44.0);
                ui.weak("Suggested");
                for k in SUGGESTED.into_iter().chain([OFF]) {
                    let set: Hotkey = k;
                    if ui
                        .selectable_label(s.quick == set, set.to_string())
                        .clicked()
                    {
                        page.choose(false);
                        s.quick = set;
                    }
                }
            });
        });
        heading(ui, "Results");
        card(ui, |ui| {
            row(
                ui,
                "How many to list",
                "Scroll or use the arrow keys for the ones below",
                |ui| {
                    ui.add(
                        egui::DragValue::new(&mut s.glance_results)
                            .range(1..=settings::MOST_RESULTS)
                            .speed(1),
                    );
                },
            );
            line(ui);
            row(
                ui,
                "Rows on show",
                "Fewer where the screen has no room",
                |ui| {
                    ui.spacing_mut().slider_width = 130.0;
                    theme::slider(ui);
                    ui.add(egui::Slider::new(&mut s.glance_rows, 3..=30));
                },
            );
            line(ui);
            toggle(
                ui,
                &mut s.glance_apps,
                "Installed apps",
                "List matching apps before files",
            );
        });
        heading(ui, "Look");
        card(ui, |ui| {
            percent(ui, &mut s.glance_clear, "See-through glass", "0% is solid");
            line(ui);
            row(ui, "Try it", "", |ui| {
                if ui
                    .add_enabled(self.popup.is_some(), egui::Button::new("Open Glance"))
                    .clicked()
                {
                    tray::ask_quick();
                }
            });
        });
    }

    fn files(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        let path = settings::file()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let index = settings::db_file()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        heading(ui, "Files");
        card(ui, |ui| {
            // Not the full path: it holds the person's name, also in pictures of the page.
            row(
                ui,
                "Settings file",
                "settings.json in %APPDATA%\\Finder",
                |ui| {
                    if ui.button("Edit").clicked() && !self.transient {
                        self.save();
                        if let Some(p) = shell::system_program("notepad.exe") {
                            let _ = std::process::Command::new(p).arg(&path).spawn();
                        }
                    }
                    if ui.button("Show in folder").clicked() && !self.transient {
                        self.save();
                        shell::open_in_folder(&path);
                    }
                },
            );
            line(ui);
            row(
                ui,
                "Index file",
                "index.db in %LOCALAPPDATA%\\Finder; made again when it is missing",
                |ui| {
                    if ui.button("Show in folder").clicked()
                        && !self.transient
                        && std::path::Path::new(&index).exists()
                    {
                        shell::open_in_folder(&index);
                    }
                },
            );
        });
        ui.label(egui::RichText::new("Changes you save in the settings file count at once, while Finder runs, so a copy of it is a backup. A value it can't use is replaced by the usual one. If the file can't be read at all, it is kept as settings.bad.json.").weak());
        heading(ui, "Start over");
        card(ui, |ui| {
            row(
                ui,
                "Reset all settings",
                "Where Finder looks, bookmarks and recent searches stay",
                |ui| {
                    if !page.resetting {
                        page.resetting = ui.button("Reset...").clicked();
                        return;
                    }
                    if ui.button("Reset now").clicked() {
                        *s = reset(s);
                        page.resetting = false;
                    }
                    if ui.button("Cancel").clicked() {
                        page.resetting = false;
                    }
                },
            );
        });
    }
}

const ESC: u32 = windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE as u32;

impl Page {
    fn choose(&mut self, on: bool) {
        self.turned |= self.choosing != on;
        self.choosing = on;
        self.wrong = None;
        keys::caught();
        keys::CAPTURE.store(on, SeqCst);
    }

    fn go(&mut self, t: Tab) {
        self.choose(false);
        self.find.clear();
        self.copied = None;
        self.tab = t;
    }

    /// The box that looks for a setting.
    fn finder(&mut self, ui: &mut egui::Ui) {
        let width = ui.available_width();
        theme::field(ui, &mut self.find, symbol::SEARCH, "Find a setting", width);
    }

    /// The settings that were found.
    fn findings(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Settings").heading());
        ui.add_space(10.0);
        let v = look(&self.find);
        if v.is_empty() {
            ui.weak("Nothing found");
            return;
        }
        let mut go = None;
        egui::ScrollArea::vertical()
            .id_salt("findings")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(760.0));
                card(ui, |ui| {
                    for (k, &(t, name, what)) in v.iter().enumerate() {
                        if k > 0 {
                            line(ui);
                        }
                        row(ui, what, name, |ui| {
                            if ui.button("Show").clicked() {
                                go = Some((t, what));
                            }
                        });
                    }
                });
            });
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        if let Some((t, what)) = go.or(v.first().filter(|_| enter).map(|f| (f.0, f.2))) {
            self.go(t);
            ui.data_mut(|d| d.insert_temp(mark_id(), (what, Instant::now())));
        }
    }
}

pub(super) fn back(ui: &mut egui::Ui) -> bool {
    crate::ui::icon_button(ui, symbol::BACK, "Back (Esc)", false).clicked()
}

fn appearance(ui: &mut egui::Ui, s: &mut Settings) {
    card(ui, |ui| {
        row(ui, "Theme", "", |ui| {
            let all = [
                (Theme::System, "Same as Windows"),
                (Theme::Light, "Light"),
                (Theme::Dark, "Dark"),
            ];
            theme::segmented(ui, &mut s.theme, &all);
        });
        line(ui);
        row(ui, "Colour", "Of what is chosen", |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (c, name) in theme::ACCENTS.into_iter().rev() {
                if theme::swatch(ui, c, name, s.accent.eq_ignore_ascii_case(c)) {
                    s.accent = c.into();
                }
            }
        });
        line(ui);
        row(ui, "Size", "Everything in the window", |ui| {
            let mut p = (s.zoom * 100.0).round() as u32;
            if ui
                .add(egui::DragValue::new(&mut p).range(50..=300).suffix("%"))
                .changed()
            {
                s.zoom = p as f32 / 100.0;
            }
        });
    });
    heading(ui, "Glass");
    card(ui, |ui| {
        row(
            ui,
            "Glass",
            "Needs Windows 11; solid while another window is in use",
            |ui| {
                theme::segmented(
                    ui,
                    &mut s.glass,
                    &[
                        (Glass::Acrylic, "Acrylic"),
                        (Glass::Mica, "Mica"),
                        (Glass::DeepMica, "Deep Mica"),
                        (Glass::Off, "Off"),
                    ],
                );
            },
        );
        line(ui);
        ui.add_enabled_ui(s.glass != Glass::Off, |ui| {
            percent(
                ui,
                &mut s.clear,
                "See-through",
                "Glance has its own setting",
            );
        });
    });
    heading(ui, "List");
    card(ui, |ui| {
        row(
            ui,
            "Text size",
            "Of everything, from the search box to the results",
            |ui| {
                super::list::text_size(ui, &mut s.text_size);
            },
        );
        line(ui);
        toggle(ui, &mut s.compact, "Compact rows", "More of them at once");
        line(ui);
        toggle(ui, &mut s.stripes, "Striped rows", "");
        line(ui);
        toggle(ui, &mut s.preview, "Preview pane", "");
        line(ui);
        toggle(
            ui,
            &mut s.side_list,
            "List at the side",
            "Kinds of files and bookmarks",
        );
        line(ui);
        toggle(
            ui,
            &mut s.filter_bar,
            "Filters below the search box",
            "While there is no list at the side",
        );
        line(ui);
        toggle(ui, &mut s.status_bar, "Status bar", "");
    });
    pages::columns(ui, s);
}

/// What the popup needs to know, every frame.
pub(super) fn tell_glance(s: &Settings) {
    popup::CLEAR.store(s.glance_clear, SeqCst);
    popup::RESULTS.store(s.glance_results.clamp(1, settings::MOST_RESULTS), SeqCst);
    popup::ROWS.store(s.glance_rows.clamp(1, 100), SeqCst);
    popup::APPS.store(s.glance_apps, SeqCst);
}

/// The usual settings, keeping what would be work to set up again: where to look, bookmarks, recent searches and the
/// window's size.
fn reset(s: &Settings) -> Settings {
    Settings {
        all_drives: s.all_drives,
        usb: s.usb,
        drives: s.drives.clone(),
        folders: s.folders.clone(),
        excluded: s.excluded.clone(),
        skip_hidden: s.skip_hidden,
        skip_system: s.skip_system,
        bookmarks: s.bookmarks.clone(),
        history: s.history.clone(),
        window: s.window,
        ..Settings::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn finds_settings() {
        assert_eq!(look("compact")[0].2, "Compact rows");
        assert!(look(" GLANCE ").iter().all(|f| f.0 == Tab::Glance));
        assert!(look("no such setting").is_empty());
        for (k, t) in TABS.iter().enumerate() {
            assert!(!t.4.is_empty() && TABS[..k].iter().all(|o| o.0 != t.0));
        }
    }
    /// Every setting that can be found is on its page.
    #[test]
    fn every_setting_is_there() {
        let source = concat!(include_str!("options.rs"), include_str!("pages.rs"));
        for n in TABS.iter().flat_map(|t| t.4) {
            let quoted = format!("\"{n}\"");
            assert!(source.matches(&quoted).count() > 1, "{n}");
        }
    }
    /// The shared pages come in the order every grigals app uses (app-standards, look-and-feel.md).
    #[test]
    fn pages_come_in_the_shared_order() {
        let names: Vec<&str> = TABS.iter().map(|t| t.1).collect();
        let at = |name| names.iter().position(|n| *n == name).unwrap_or(usize::MAX);
        let shared = [
            "General",
            "Appearance",
            "Shortcuts",
            "Backup and files",
            "Updates",
            "About",
        ];
        assert!(shared.windows(2).all(|w| at(w[0]) < at(w[1])), "{names:?}");
        assert_eq!(
            (at("General"), at("Appearance"), at("About")),
            (0, 1, names.len() - 1)
        );
        assert_eq!(at("Backup and files") + 1, at("Updates"));
    }

    #[test]
    fn reset_keeps_the_places() {
        let mut s = Settings::default();
        s.folders = vec!["D:\\Work".into()];
        s.compact = !s.compact;
        s.zoom += 0.5;
        let r = reset(&s);
        assert_eq!(r.folders, s.folders);
        assert_eq!(
            (r.compact, r.zoom),
            (Settings::default().compact, Settings::default().zoom)
        );
    }

    #[test]
    fn only_the_options_are_taken() {
        let mut d = Some(Dialog::Organize);
        assert!(take_page(&mut d).is_none() && matches!(d, Some(Dialog::Organize)));
        let page = Page::new(Tab::General, &Settings::default());
        d = Some(Dialog::Options(page));
        assert!(take_page(&mut d).is_some() && d.is_none());
    }
}
