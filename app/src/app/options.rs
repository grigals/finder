//! Settings: a page of its own, where every change counts at once.
use super::{App, Dialog, Tab, pages};
use crate::engine::Msg;
use crate::keys::{self, Hotkey, OFF, SUGGESTED};
use crate::kit::{self, Look};
use crate::settings::{self, Glass, Settings, TEXT_SIZE, TEXT_SIZES, Theme};
use crate::theme;
use crate::ui::symbol;
use crate::{popup, shell, tray};
use eframe::egui::{self, Key};
use std::sync::atomic::Ordering::SeqCst;
use std::time::Instant;

/// The pages: the page, its name, its symbol and what it is about. What can be found on them is read from their rows.
/// The order is the one every grigals app uses: General, Appearance, the app's own pages, Shortcuts, Backup and files,
/// Updates, About.
const TABS: [(Tab, &str, &str, &str); 10] = [
    (
        Tab::General,
        "General",
        symbol::SETTINGS,
        "How Finder starts and behaves",
    ),
    (
        Tab::Appearance,
        "Appearance",
        symbol::BRUSH,
        "Colours, glass and size",
    ),
    (
        Tab::Search,
        "Search",
        symbol::FILTER,
        "What matches, and how it is listed",
    ),
    (
        Tab::Glance,
        "Glance",
        symbol::SEARCH,
        "The quick search that opens over any program",
    ),
    (
        Tab::Index,
        "Index",
        symbol::DRIVE,
        "Where Finder looks, and what it leaves out",
    ),
    (
        Tab::Ai,
        "AI tools",
        symbol::LINK,
        "Let an AI program find files for you",
    ),
    (
        Tab::Help,
        "Shortcuts",
        symbol::KEYBOARD,
        "Keyboard shortcuts and search syntax",
    ),
    (
        Tab::Files,
        "Backup and files",
        symbol::FOLDER,
        "Where settings and the index are kept, and starting over",
    ),
    (
        Tab::Updates,
        "Updates",
        symbol::SYNC,
        "New versions from GitHub",
    ),
    (Tab::About, "About", symbol::INFO, ""),
];

/// The parts of the Shortcuts page, which are tables and not rows, so that they can be found too.
const HELP_PARTS: [&str; 2] = ["Keyboard shortcuts", "Search syntax"];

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

/// A row with a slider from 0 to 100 percent.
fn percent(ui: &mut egui::Ui, v: &mut u8, title: &str, more: &str) {
    kit::row(ui, title, more, |ui| {
        kit::slider(ui, v, 0..=100, "%");
    });
}

pub(super) fn places(ui: &mut egui::Ui, v: &mut Vec<String>, add: &mut String, none: &str) {
    kit::group(ui, "", |ui| {
        if v.is_empty() {
            kit::row(ui, none, "", |_| {});
        }
        let mut gone = None;
        for (k, p) in v.iter().enumerate() {
            kit::row(ui, p, "", |ui| {
                if kit::button(ui, "", "Remove", Look::Secondary, true) {
                    gone = Some(k);
                }
            });
        }
        if let Some(k) = gone {
            v.remove(k);
        }
        if kit::collecting(ui) {
            return;
        }
        if !v.is_empty() {
            kit::line(ui);
        }
        ui.horizontal(|ui| {
            ui.set_min_height(44.0);
            let room = (ui.available_width() - 190.0).max(80.0);
            let r = kit::field(ui, add, symbol::FOLDER, "C:\\Folder", room);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (kit::button(ui, "", "Add", Look::Secondary, true) || enter)
                && !add.trim().is_empty()
            {
                v.push(add.trim().to_string());
                add.clear();
            }
            if kit::button(ui, "", "Browse...", Look::Secondary, true)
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

/// The widest a page of settings gets.
const COLUMN: f32 = 720.0;
/// The least room left empty at each side of the column when the window is narrow.
const MARGIN: f32 = 32.0;

/// Where the column goes in `room`: in the middle, as wide as `COLUMN` but with `MARGIN` at each side.
fn column_rect(room: egui::Rect) -> egui::Rect {
    let wide = COLUMN.min((room.width() - 2.0 * MARGIN).max(1.0));
    let left = room.left() + (room.width() - wide) / 2.0;
    egui::Rect::from_min_size(
        egui::pos2(left, room.top()),
        egui::vec2(wide, room.height()),
    )
}

/// Puts what `add` draws in the column.
fn column(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let rect = column_rect(ui.available_rect_before_wrap());
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_width(rect.width());
        add(ui);
    });
}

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
                theme::side_button(ui, &mut s.side_narrow, room, "Settings");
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
                for (t, name, icon, _) in TABS {
                    let on = page.tab == t && page.find.is_empty();
                    if theme::nav(ui, icon, name, None, on).clicked() {
                        page.go(t);
                    }
                }
            });
        }
        let panel = self
            .paper(wide)
            .outer_margin(egui::Margin {
                left: if wide { 4 } else { 12 },
                right: 12,
                top: 12,
                bottom: 12,
            })
            .inner_margin(egui::Margin {
                left: 0,
                right: 0,
                top: 16,
                bottom: 12,
            });
        egui::CentralPanel::default().frame(panel).show(ui, |ui| {
            column(ui, |ui| {
                if !wide {
                    ui.horizontal_wrapped(|ui| {
                        leave |= back(ui);
                        for (t, name, _, _) in TABS {
                            if theme::chip(ui, name, page.tab == t) {
                                page.go(t);
                            }
                        }
                    });
                    page.finder(ui);
                    ui.add_space(8.0);
                }
                if !page.find.trim().is_empty() {
                    self.findings(ui, &mut s, &mut page);
                    return;
                }
                let Some((_, name, _, about)) = TABS.into_iter().find(|t| t.0 == page.tab) else {
                    return;
                };
                ui.label(egui::RichText::new(name).heading());
                if !about.is_empty() {
                    kit::dim(ui, about);
                }
                self.notice_line(ui);
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .id_salt(name)
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.show_page(ui, page.tab, &mut s, &mut page));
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

    /// The rows of one page.
    fn show_page(&mut self, ui: &mut egui::Ui, tab: Tab, s: &mut Settings, page: &mut Page) {
        match tab {
            Tab::General => self.general(ui, s, page),
            Tab::Appearance => appearance(ui, s),
            Tab::Glance => self.glance(ui, s, page),
            Tab::Search => pages::searching(ui, s),
            Tab::Index => self.indexed(ui, s, page),
            Tab::Ai => pages::ai(ui, page),
            Tab::Help => pages::help(ui, page),
            Tab::Files => self.files(ui, s, page),
            Tab::Updates => self.updates(ui, s, page),
            Tab::About => self.about(ui, page),
        }
    }

    fn general(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        kit::group(ui, "Startup", |ui| {
            let on = page.auto;
            if kit::switch(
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
            kit::switch(
                ui,
                &mut s.tray,
                "Keep running when the window is closed",
                "Stays in the notification area, so Glance is always there",
            );
        });
        kit::group(ui, "Shortcut", |ui| {
            kit::switch(
                ui,
                &mut s.hotkey,
                "Open with Win+Alt+Space",
                "Brings up this window from any program",
            );
        });
    }

    fn glance(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        kit::group(ui, "Shortcut", |ui| {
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
            kit::row(ui, "Keys", &state, |ui| {
                let (text, look) = if page.choosing {
                    ("Press keys...".to_string(), Look::Primary)
                } else {
                    (s.quick.to_string(), Look::Secondary)
                };
                if kit::button(ui, symbol::SETTINGS, &text, look, true) {
                    page.choose(!page.choosing);
                }
            });
            if page.choosing && !kit::collecting(ui) {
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
            if !kit::collecting(ui) {
                kit::line(ui);
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_height(44.0);
                    kit::dim(ui, "Suggested");
                    for k in SUGGESTED.into_iter().chain([OFF]) {
                        let set: Hotkey = k;
                        if theme::chip(ui, &set.to_string(), s.quick == set) {
                            page.choose(false);
                            s.quick = set;
                        }
                    }
                });
            }
        });
        kit::group(ui, "Results", |ui| {
            kit::row(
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
            kit::row(
                ui,
                "Rows on show",
                "Fewer where the screen has no room",
                |ui| {
                    kit::slider(ui, &mut s.glance_rows, 3..=30, "");
                },
            );
            kit::switch(
                ui,
                &mut s.glance_apps,
                "Installed apps",
                "List matching apps before files",
            );
        });
        kit::group(ui, "Look", |ui| {
            percent(ui, &mut s.glance_clear, "See-through glass", "0% is solid");
            kit::row(ui, "Try it", "", |ui| {
                let on = self.popup.is_some();
                if kit::button(ui, symbol::SEARCH, "Open Glance", Look::Secondary, on) {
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
        kit::group(ui, "Files", |ui| {
            // Not the full path: it holds the person's name, also in pictures of the page.
            kit::row(
                ui,
                "Settings file",
                "settings.json in %APPDATA%\\Finder",
                |ui| {
                    if kit::button(ui, symbol::FOLDER, "Show in folder", Look::Secondary, true)
                        && !self.transient
                    {
                        self.save();
                        shell::open_in_folder(&path);
                    }
                    if kit::button(ui, symbol::OPEN_FILE, "Edit", Look::Secondary, true)
                        && !self.transient
                    {
                        self.save();
                        if let Some(p) = shell::system_program("notepad.exe") {
                            let _ = std::process::Command::new(p).arg(&path).spawn();
                        }
                    }
                },
            );
            kit::row(
                ui,
                "Index file",
                "index.db in %LOCALAPPDATA%\\Finder; made again when it is missing",
                |ui| {
                    if kit::button(ui, symbol::FOLDER, "Show in folder", Look::Secondary, true)
                        && !self.transient
                        && std::path::Path::new(&index).exists()
                    {
                        shell::open_in_folder(&index);
                    }
                },
            );
        });
        kit::dim(
            ui,
            "Changes you save in the settings file count at once, while Finder runs, so a copy of it is a backup. A value it can't use is replaced by the usual one. If the file can't be read at all, it is kept as settings.bad.json.",
        );
        kit::group(ui, "Start over", |ui| {
            kit::row(
                ui,
                "Reset all settings",
                "Where Finder looks, bookmarks and recent searches stay",
                |ui| {
                    if !page.resetting {
                        page.resetting = kit::button(ui, "", "Reset...", Look::Secondary, true);
                        return;
                    }
                    if kit::button(ui, "", "Reset now", Look::Primary, true) {
                        *s = reset(s);
                        page.resetting = false;
                    }
                    if kit::button(ui, "", "Cancel", Look::Secondary, true) {
                        page.resetting = false;
                    }
                },
            );
        });
    }

    /// The settings that were found, by looking through the rows of every page.
    fn findings(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        ui.label(egui::RichText::new("Settings").heading());
        ui.add_space(10.0);
        let query = page.find.clone();
        let mut hits: Vec<(Tab, &str, kit::Found)> = vec![];
        for (t, name, _, _) in TABS {
            let mut rows = kit::rows_of(ui, |ui| self.show_page(ui, t, s, page));
            if t == Tab::Help {
                rows.extend(HELP_PARTS.map(|title| kit::Found {
                    title: title.into(),
                    ..Default::default()
                }));
            }
            for f in rows {
                if kit::matches(&query, &[&f.title, &f.about, &f.group, name]) {
                    hits.push((t, name, f));
                }
            }
        }
        if hits.is_empty() {
            kit::dim(ui, "Nothing found");
            return;
        }
        let mut go = None;
        egui::ScrollArea::vertical()
            .id_salt("findings")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                kit::group(ui, "", |ui| {
                    for (t, name, f) in &hits {
                        let place = if f.group.is_empty() {
                            (*name).to_string()
                        } else {
                            format!("{name}  ·  {}", f.group)
                        };
                        kit::row(ui, &f.title, &place, |ui| {
                            if kit::button(ui, "", "Show", Look::Secondary, true) {
                                go = Some((*t, f.title.clone()));
                            }
                        });
                    }
                });
            });
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        if let Some((t, title)) = go.or(hits
            .first()
            .filter(|_| enter)
            .map(|h| (h.0, h.2.title.clone())))
        {
            page.go(t);
            kit::seek(ui.ctx(), Some(&title));
        }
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
        kit::field(ui, &mut self.find, symbol::SEARCH, "Find a setting", width);
    }
}

pub(super) fn back(ui: &mut egui::Ui) -> bool {
    crate::ui::icon_button(ui, symbol::BACK, "Back (Esc)", false).clicked()
}

/// Theme, colour, glass and the size of text, and nothing else.
fn appearance(ui: &mut egui::Ui, s: &mut Settings) {
    kit::group(ui, "Colours", |ui| {
        kit::row(ui, "Theme", "", |ui| {
            let all = [
                (Theme::System, "Same as Windows"),
                (Theme::Light, "Light"),
                (Theme::Dark, "Dark"),
            ];
            kit::segmented(ui, &mut s.theme, &all);
        });
        kit::row(ui, "Accent colour", "Of what is chosen", |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let own = !theme::ACCENTS
                .iter()
                .any(|a| s.accent.eq_ignore_ascii_case(a.0));
            // Right to left, so the colour of one's own is the last of them.
            theme::custom_swatch(ui, &mut s.accent, own);
            for (c, name) in theme::ACCENTS.into_iter().rev() {
                if theme::swatch(ui, c, name, s.accent.eq_ignore_ascii_case(c)) {
                    s.accent = c.into();
                }
            }
        });
        kit::row(
            ui,
            "Size",
            "Of everything in the window, in percent",
            |ui| {
                kit::size_stepper(ui, &mut s.zoom);
            },
        );
    });
    kit::group(ui, "Glass", |ui| {
        kit::row(
            ui,
            "Glass",
            "Acrylic blurs what is behind, Mica takes the wallpaper's colours",
            |ui| {
                kit::segmented(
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
        ui.add_enabled_ui(s.glass != Glass::Off, |ui| {
            // 0 is the clearest glass: the other way round from what is kept, which is how much shows through.
            let mut solid = 100 - s.clear.min(100);
            percent(
                ui,
                &mut solid,
                "See-through",
                "0 is the clearest glass, 100 nearly solid",
            );
            s.clear = 100 - solid;
        });
    });
    kit::group(ui, "Text", |ui| {
        kit::row(ui, "Text size", "Of the list of results", |ui| {
            kit::stepper(ui, &mut s.text_size, TEXT_SIZES, TEXT_SIZE, "text");
        });
    });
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

    /// The column is in the middle, at most 720 wide, and keeps 32 free at each side in a narrow window.
    #[test]
    fn the_column_is_centred() {
        let room = |w: f32| egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(w, 500.0));
        let wide = column_rect(room(1200.0));
        assert_eq!(wide.width(), 720.0);
        assert_eq!(wide.left() - 100.0, 1200.0 - wide.right() + 100.0);
        let narrow = column_rect(room(500.0));
        assert_eq!(narrow.left() - 100.0, 32.0);
        assert_eq!(narrow.width(), 436.0);
    }

    /// Every page has something to find, and none is there twice.
    #[test]
    fn pages_are_listed_once() {
        for (k, t) in TABS.iter().enumerate() {
            assert!(TABS[..k].iter().all(|o| o.0 != t.0 && o.1 != t.1));
        }
    }

    /// The rows of a page as the search sees them.
    fn rows(add: impl FnOnce(&mut egui::Ui)) -> Vec<kit::Found> {
        let ctx = egui::Context::default();
        let mut found = vec![];
        let mut add = Some(add);
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some(add) = add.take() {
                found = kit::rows_of(ui, add);
            }
        });
        found
    }

    /// Appearance holds the theme, the accent, the glass and the size of text, and nothing else.
    #[test]
    fn appearance_has_only_its_own_rows() {
        let mut s = Settings::default();
        let titles: Vec<_> = rows(|ui| appearance(ui, &mut s))
            .into_iter()
            .map(|f| f.title)
            .collect();
        assert_eq!(
            titles,
            [
                "Theme",
            [
                "Theme",
                "Accent colour",
                "Size",
                "Glass",
                "See-through",
                "Text size"
            ]
                "Size",
                "Glass",
                "See-through",
                "Text size"
            ]
        );
    }

    #[test]
    fn rows_are_found_by_what_they_say() {
        let mut s = Settings::default();
        let found = rows(|ui| pages::searching(ui, &mut s));
        assert!(found.iter().any(|f| f.title == "Match case"));
        let hit = |q| {
            found
                .iter()
                .filter(|f| kit::matches(q, &[&f.title, &f.about, &f.group]))
                .count()
        };
        assert_eq!(hit("match case"), 1);
        assert_eq!(hit("no such setting"), 0);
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
