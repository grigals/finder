//! The options: a page of its own, where every change counts at once.
use super::{App, Dialog, Tab, pages};
use crate::engine::Msg;
use crate::keys::{self, Hotkey, OFF, SUGGESTED};
use crate::settings::{self, Settings, Theme};
use crate::ui::{accent, icon_font, shade, symbol};
use crate::{popup, shell, tray};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Key, Layout, Sense, vec2,
};
use std::sync::atomic::Ordering::SeqCst;
use std::time::Instant;

/// The pages: name, symbol, what it is about, and what can be found on it.
const TABS: [(Tab, &str, &str, &str, &[&str]); 8] = [
    (
        Tab::General,
        "General",
        symbol::SETTINGS,
        "How Swiftfind starts and behaves",
        &[
            "Start with Windows",
            "Keep running when the window is closed",
            "Open with Win+Alt+Space",
            "Look for a new version once a day",
            "settings.json",
        ],
    ),
    (
        Tab::Appearance,
        "Appearance",
        symbol::COLOR,
        "Colours, glass and size",
        &[
            "Theme",
            "Size",
            "Glass in this window",
            "See-through",
            "Compact rows",
            "Striped rows",
            "Preview pane",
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
        "Where Swiftfind looks, and what it leaves out",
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
        "Help",
        symbol::HELP,
        "Keyboard shortcuts and search syntax",
        &["Keyboard shortcuts", "Search syntax"],
    ),
    (
        Tab::About,
        "About",
        symbol::INFO,
        "",
        &["Updates", "For a report", "Crash reports"],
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
    pub icon: Option<egui::TextureHandle>,
    auto: bool,
    /// Choosing keys, and what was wrong with the last ones.
    choosing: bool,
    /// Choosing has begun or ended.
    turned: bool,
    wrong: Option<String>,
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
            icon: None,
            auto: shell::starts_with_windows(),
            choosing: false,
            turned: false,
            wrong: None,
            before: Box::new(s.clone()),
        }
    }
}

/// A switch, as Windows draws it.
fn switch(ui: &mut egui::Ui, on: &mut bool, name: &str) -> egui::Response {
    let (r, mut resp) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let value = *on;
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), value, name)
    });
    let t = ui.ctx().animate_bool(resp.id, *on);
    let dark = ui.visuals().dark_mode;
    let line = if dark {
        Color32::from_gray(150)
    } else {
        Color32::from_gray(120)
    };
    let radius = r.height() / 2.0;
    if *on {
        ui.painter().rect_filled(r, radius, accent(ui));
    } else {
        ui.painter()
            .rect_stroke(r, radius, (1.0, line), egui::StrokeKind::Inside);
    }
    let knob = match (*on, dark) {
        (true, true) => Color32::BLACK,
        (true, false) => Color32::WHITE,
        _ => line,
    };
    let x = egui::lerp(r.left() + radius..=r.right() - radius, t);
    let size = if resp.hovered() { 7.0 } else { 6.0 };
    ui.painter()
        .circle_filled(egui::pos2(x, r.center().y), size, knob);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            r.expand(2.0),
            radius + 2.0,
            (1.0, accent(ui)),
            egui::StrokeKind::Outside,
        );
    }
    resp
}

/// A group of rows on a surface of its own.
pub(super) fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let (fill, line) = if ui.visuals().dark_mode {
        (Color32::from_white_alpha(10), Color32::from_black_alpha(60))
    } else {
        (
            Color32::from_white_alpha(150),
            Color32::from_black_alpha(18),
        )
    };
    egui::Frame::new()
        .fill(fill)
        .stroke((1.0, line))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(16, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(8.0);
}

pub(super) fn line(ui: &mut egui::Ui) {
    let c = if ui.visuals().dark_mode {
        Color32::from_white_alpha(14)
    } else {
        Color32::from_black_alpha(14)
    };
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
    let c = accent(ui).gamma_multiply(0.25 * (1.0 - age / 2.0));
    ui.painter().rect_filled(r.expand2(vec2(8.0, 0.0)), 5.0, c);
    ui.ctx().request_repaint();
}

/// One thing to choose: what it is on the left, the choice on the right.
pub(super) fn row(ui: &mut egui::Ui, title: &str, more: &str, right: impl FnOnce(&mut egui::Ui)) {
    let all = ui.horizontal(|ui| {
        ui.set_min_height(if more.is_empty() { 42.0 } else { 56.0 });
        let width = (ui.available_width() - 240.0).max(ui.available_width() * 0.45);
        ui.allocate_ui_with_layout(
            vec2(width, ui.available_height()),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(if more.is_empty() { 11.0 } else { 9.0 });
                ui.label(egui::RichText::new(title).size(14.0));
                if !more.is_empty() {
                    ui.label(egui::RichText::new(more).size(12.0).weak());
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
        changed = switch(ui, on, title).changed();
        ui.label(egui::RichText::new(if *on { "On" } else { "Off" }).weak());
    });
    changed
}

fn percent(ui: &mut egui::Ui, v: &mut u8, title: &str, more: &str) {
    row(ui, title, more, |ui| {
        ui.spacing_mut().slider_width = 130.0;
        ui.add(egui::Slider::new(v, 0..=100).suffix("%"));
    });
}

pub(super) fn heading(ui: &mut egui::Ui, t: &str) {
    ui.add_space(6.0);
    let bold = FontId::new(13.0, FontFamily::Name("bold".into()));
    let r = ui.label(egui::RichText::new(t).font(bold)).rect;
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

impl App {
    /// Shown instead of the search while the options are open. True when it was.
    pub(super) fn options(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(mut page) = take_page(&mut self.dialog) else {
            return false;
        };
        let mut s = self.s.clone();
        let wide = ui.available_width() > 640.0;
        let mut leave = ui.input(|i| i.key_pressed(Key::Escape)) && !page.choosing;
        for text in [&mut page.find, &mut page.help] {
            if leave && !text.is_empty() {
                text.clear();
                leave = false;
            }
        }
        if wide {
            egui::Panel::left("options")
                .frame(egui::Frame::new().inner_margin(egui::Margin::same(12)))
                .exact_size(200.0)
                .resizable(false)
                .show_separator_line(false)
                .show(ui, |ui| {
                    leave |= back(ui);
                    ui.add_space(6.0);
                    page.finder(ui);
                    ui.add_space(6.0);
                    for (t, name, icon, _, _) in TABS {
                        if side(ui, page.tab == t && page.find.is_empty(), icon, name) {
                            page.go(t);
                        }
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin::same(16)))
            .show(ui, |ui| {
                ui.spacing_mut().button_padding = vec2(10.0, 5.0);
                ui.spacing_mut().interact_size.y = 26.0;
                let round = CornerRadius::same(5);
                let w = &mut ui.visuals_mut().widgets;
                for v in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
                    v.corner_radius = round;
                }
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
                let (_, name, _, about, _) = TABS.into_iter().find(|t| t.0 == page.tab).unwrap();
                ui.label(egui::RichText::new(name).size(26.0));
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
                            Tab::About => self.about(ui, &mut page),
                        }
                    });
            });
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
        heading(ui, "Updates");
        card(ui, |ui| {
            toggle(
                ui,
                &mut s.updates,
                "Look for a new version once a day",
                "Asks github.com; nothing is downloaded",
            );
        });
        heading(ui, "Settings file");
        self.advanced(ui);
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
                let b = egui::Button::new(egui::RichText::new(text).size(14.0))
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

    fn advanced(&mut self, ui: &mut egui::Ui) {
        let path = settings::file()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        // A picture never shows whose PC it was taken on.
        let shown = if self.transient {
            "%APPDATA%\\Swiftfind\\settings.json"
        } else {
            &path
        };
        card(ui, |ui| {
            row(ui, "settings.json", shown, |ui| {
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
            });
        });
        ui.label(egui::RichText::new("Changes you save in the file count at once, while Swiftfind runs. A value it can't use is replaced by the usual one. If the file can't be read at all, it is kept as settings.bad.json.").weak());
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
        ui.add(
            egui::TextEdit::singleline(&mut self.find)
                .hint_text("Find a setting")
                .margin(egui::Margin::symmetric(10, 6))
                .desired_width(f32::INFINITY),
        );
    }

    /// The settings that were found.
    fn findings(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("Settings").size(26.0));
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

fn side(ui: &mut egui::Ui, on: bool, icon: &str, name: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    if on || resp.hovered() || resp.has_focus() {
        let a = if on { 18 } else { 9 };
        ui.painter().rect_filled(r, 5.0, shade(ui, a));
    }
    if on {
        let mark =
            egui::Rect::from_center_size(egui::pos2(r.left() + 2.0, r.center().y), vec2(3.0, 16.0));
        ui.painter().rect_filled(mark, 1.5, accent(ui));
    }
    ui.painter().text(
        egui::pos2(r.left() + 22.0, r.center().y),
        egui::Align2::CENTER_CENTER,
        icon,
        icon_font(15.0),
        ui.visuals().text_color(),
    );
    ui.painter().text(
        egui::pos2(r.left() + 40.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        FontId::proportional(14.0),
        ui.visuals().text_color(),
    );
    resp.clicked()
}

fn appearance(ui: &mut egui::Ui, s: &mut Settings) {
    card(ui, |ui| {
        row(ui, "Theme", "", |ui| {
            // From the right.
            for (t, n) in [
                (Theme::System, "Same as Windows"),
                (Theme::Dark, "Dark"),
                (Theme::Light, "Light"),
            ] {
                ui.selectable_value(&mut s.theme, t, n);
            }
        });
        line(ui);
        row(ui, "Size", "", |ui| {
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
        toggle(
            ui,
            &mut s.glass,
            "Glass in this window",
            "Needs Windows 11; solid while another window is in use",
        );
        line(ui);
        ui.add_enabled_ui(s.glass, |ui| {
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
        toggle(ui, &mut s.compact, "Compact rows", "More of them at once");
        line(ui);
        toggle(ui, &mut s.stripes, "Striped rows", "");
        line(ui);
        toggle(ui, &mut s.preview, "Preview pane", "");
        line(ui);
        toggle(ui, &mut s.filter_bar, "Filters below the search box", "");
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
    #[test]
    fn only_the_options_are_taken() {
        let mut d = Some(Dialog::Organize);
        assert!(take_page(&mut d).is_none() && matches!(d, Some(Dialog::Organize)));
        let page = Page::new(Tab::General, &Settings::default());
        d = Some(Dialog::Options(page));
        assert!(take_page(&mut d).is_some() && d.is_none());
    }
}
