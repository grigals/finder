//! The page that looks for duplicate files in chosen folders.
use super::menu::window;
use super::options::{PAGE, back, card, heading, line, places, row};
use super::{App, Dialog};
use crate::duplicates::{
    At, Copy, Group, Keep, Outcome, Progress, Report, Want, choose, extensions, find, remove, tidy,
    usable,
};
use crate::preview::{Item, Preview};
use crate::query::{AUDIO, DOC, EXE, PIC, VIDEO, ZIP};
use crate::theme::{self, Look, bold, pal};
use crate::ui::{accent, compact_menu, icon_font, menu_item, paint_button, shade, symbol};
use crate::{recycle, shell};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Rect, Sense, Vec2, pos2, vec2,
};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

/// What "Keep the originals" knows as a copy.
const ORIGINALS_HELP: &str = "Selects the copies that Windows, macOS, Linux, browsers and cloud sync name after \
    the original, such as photo (1).jpg, photo - Copy.jpg, Copy of photo.jpg, photo copy 2.jpg, photo 2.jpg, \
    photo (another copy).jpg, photo-LAPTOP.jpg and conflicted copies. Where it can't tell which one is the \
    original, nothing in that group is selected.";

const SIZES: [(&str, u64); 5] = [
    ("Any size", 1),
    ("100 KB or more", 100 << 10),
    ("1 MB or more", 1 << 20),
    ("10 MB or more", 10 << 20),
    ("100 MB or more", 100 << 20),
];
const KINDS: [(&str, &str); 8] = [
    ("All files", ""),
    ("Pictures", PIC),
    ("Videos", VIDEO),
    ("Audio", AUDIO),
    ("Documents", DOC),
    ("Compressed", ZIP),
    ("Programs", EXE),
    ("Types I choose", ""),
];
/// The kind whose file types are typed in.
const CHOSEN: usize = KINDS.len() - 1;
/// Names that copies are often given, offered as patterns.
const NAMED: [&str; 4] = ["* (1).*", "Copy of *", "* - Copy.*", "*_copy.*"];
const ROW: f32 = 34.0;
/// Reading is mostly waiting for the disk, and searching shouldn't have to wait for it.
const READERS: usize = 4;

struct Scan {
    progress: Arc<Progress>,
    /// The inner one is missing when it was cancelled.
    ready: Arc<Mutex<Option<Option<Report>>>>,
}

struct Removal {
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    total: usize,
    ready: Arc<Mutex<Option<Outcome>>>,
}

#[derive(Default)]
enum Now {
    #[default]
    Asking,
    Scanning(Scan),
    Showing,
    Removing(Removal),
}

/// What the page remembers, also while something else is shown.
#[derive(Default)]
pub(super) struct Page {
    folders: Vec<String>,
    folder: String,
    skip: Vec<String>,
    skipped: String,
    size: usize,
    kind: usize,
    /// File types for [`CHOSEN`], as typed.
    types: String,
    wrong: Option<String>,
    now: Now,
    report: Arc<Report>,
    /// The results as rows: a group, or one of its copies.
    rows: Vec<(usize, Option<usize>)>,
    chosen: HashSet<At>,
    selected: Option<At>,
    pub confirm: bool,
    /// The group whose copies the Recycle Bin button beside it moves; all groups when missing.
    scope: Option<usize>,
    /// The copy that would leave its group without any; asks before it is selected.
    every: Option<At>,
    /// Asking for name patterns, and what is typed.
    naming: bool,
    pattern: String,
    said: Option<(String, Vec<(String, String)>)>,
    preview: Option<Preview>,
    /// For screenshots: choose some and ask at once.
    pub rehearse: bool,
}

fn files(n: usize) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{} files", shell::thousands(n as u64))
    }
}

fn rows(groups: &[Group]) -> Vec<(usize, Option<usize>)> {
    let mut v = vec![];
    for (g, group) in groups.iter().enumerate() {
        v.push((g, None));
        v.extend((0..group.copies.len()).map(|k| (g, Some(k))));
    }
    v
}

/// Adds or takes away one copy; false for the last of a group, which can't be added.
fn toggle(groups: &[Group], chosen: &mut HashSet<At>, at: At) -> bool {
    if chosen.remove(&at) {
        return true;
    }
    let all = groups[at.0].copies.len();
    let n = (0..all).filter(|&k| chosen.contains(&(at.0, k))).count();
    if n + 1 < all {
        chosen.insert(at);
    }
    n + 1 < all
}

/// Folder and name.
fn parts(c: &Copy) -> (&str, &str) {
    c.path.rsplit_once('\\').unwrap_or(("", &c.path))
}

impl Page {
    pub(super) fn at(folder: String) -> Page {
        Page {
            folders: vec![folder],
            ..Default::default()
        }
    }

    /// A dialog is open over the page.
    pub(super) fn busy(&self) -> bool {
        self.confirm || self.naming || self.every.is_some()
    }

    fn bytes(&self) -> u64 {
        let size = |a: &At| self.report.groups[a.0].size;
        self.chosen.iter().map(size).sum()
    }

    /// The chosen copies the Recycle Bin button would move.
    fn going(&self) -> HashSet<At> {
        let s = self.scope;
        let mine = |a: &&At| s.is_none_or(|g| a.0 == g);
        self.chosen.iter().filter(mine).copied().collect()
    }

    /// Groups of which every copy would go.
    fn whole(&self, going: &HashSet<At>) -> HashSet<usize> {
        let groups = &self.report.groups;
        let all = |g: usize| (0..groups[g].copies.len()).all(|k| going.contains(&(g, k)));
        going.iter().map(|a| a.0).filter(|&g| all(g)).collect()
    }

    fn show(&mut self, r: Report) {
        self.rows = rows(&r.groups);
        self.report = Arc::new(r);
        self.chosen.clear();
        self.selected = None;
        self.scope = None;
        self.every = None;
        self.now = Now::Showing;
    }

    pub(super) fn scan(&mut self, ctx: &egui::Context) {
        for (v, t) in [
            (&mut self.folders, &mut self.folder),
            (&mut self.skip, &mut self.skipped),
        ] {
            v.push(std::mem::take(t));
            v.iter_mut().for_each(|f| *f = tidy(f));
            let mut seen = HashSet::new();
            v.retain(|f| !f.is_empty() && seen.insert(f.to_lowercase()));
        }
        if self.folders.is_empty() {
            self.wrong = Some("Add a folder first".into());
            return;
        }
        if let Some(f) = self.folders.iter().find(|f| !usable(f)) {
            self.wrong = Some(format!("{f} can't be opened"));
            return;
        }
        let kinds = if self.kind == CHOSEN {
            extensions(&self.types)
        } else {
            KINDS[self.kind].1.to_string()
        };
        if self.kind == CHOSEN && kinds.is_empty() {
            self.wrong = Some("Type the file types to look for, such as exe; dll".into());
            return;
        }
        self.wrong = None;
        self.said = None;
        let want = Want {
            folders: self.folders.clone(),
            skip: self.skip.clone(),
            least: SIZES[self.size].1,
            kinds,
        };
        let s = Scan {
            progress: Default::default(),
            ready: Default::default(),
        };
        let (p, out, ctx) = (s.progress.clone(), s.ready.clone(), ctx.clone());
        std::thread::spawn(move || {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(READERS).build();
            let r = pool.ok().and_then(|pool| pool.install(|| find(&want, &p)));
            *out.lock() = Some(r);
            ctx.request_repaint();
        });
        self.now = Now::Scanning(s);
    }

    fn recycle(&mut self, ctx: &egui::Context) {
        let chosen = self.going();
        let whole = self.whole(&chosen);
        let r = Removal {
            cancel: Default::default(),
            done: Default::default(),
            total: chosen.len(),
            ready: Default::default(),
        };
        let (cancel, done, out) = (r.cancel.clone(), r.done.clone(), r.ready.clone());
        let (report, ctx) = (self.report.clone(), ctx.clone());
        std::thread::spawn(move || {
            let groups = &report.groups;
            let list = chosen
                .iter()
                .map(|a| (groups[a.0].copies[a.1].path.as_str(), groups[a.0].size));
            let o = match recycle::fits(list) {
                Err(e) => Outcome {
                    stopped: Some(e),
                    ..Default::default()
                },
                Ok(()) => {
                    let s = recycle::Shell::new();
                    remove(groups, &chosen, &whole, &cancel, &done, |p| s.recycle(p))
                }
            };
            *out.lock() = Some(o);
            ctx.request_repaint();
        });
        self.now = Now::Removing(r);
    }

    /// Takes over what other threads have finished.
    fn receive(&mut self, ctx: &egui::Context) {
        let mut scanned = None;
        let mut removed = None;
        match &self.now {
            Now::Scanning(s) => scanned = s.ready.lock().take(),
            Now::Removing(r) => removed = r.ready.lock().take(),
            _ => return,
        }
        match scanned {
            Some(Some(r)) => {
                self.show(r);
                if std::mem::take(&mut self.rehearse) && !self.report.groups.is_empty() {
                    self.chosen = (0..self.report.groups.len()).map(|g| (g, 1)).collect();
                    self.selected = Some((0, 1));
                    self.confirm = true;
                }
            }
            Some(None) => self.now = Now::Asking,
            None => {}
        }
        if let Some(o) = removed {
            let mut t = format!("{} moved to the Recycle Bin", files(o.removed.len()));
            if !o.left.is_empty() {
                t += &format!(", {} left alone", files(o.left.len()));
            }
            if let Some(s) = &o.stopped {
                t += &format!(". {s}");
            }
            // What else was chosen stays chosen, found again by path once the rows have moved.
            let groups = &self.report.groups;
            let path = |a: &At| groups[a.0].copies[a.1].path.clone();
            let still: HashSet<String> = self
                .chosen
                .iter()
                .filter(|a| !o.removed.contains(a))
                .map(path)
                .collect();
            let r = self.report.without(&o.removed);
            self.show(r);
            for (g, group) in self.report.groups.iter().enumerate() {
                for (k, c) in group.copies.iter().enumerate() {
                    if still.contains(&c.path) {
                        self.chosen.insert((g, k));
                    }
                }
            }
            self.said = Some((t, o.left));
        }
        if matches!(self.now, Now::Scanning(_) | Now::Removing(_)) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn asking(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(760.0));
                heading(ui, "Folders to look in");
                ui.push_id("in", |ui| {
                    places(ui, &mut self.folders, &mut self.folder, "None yet")
                });
                heading(ui, "What to look for");
                card(ui, |ui| {
                    row(ui, "Size", "", |ui| {
                        egui::ComboBox::from_id_salt("size")
                            .width(150.0)
                            .selected_text(SIZES[self.size].0)
                            .show_ui(ui, |ui| {
                                for (k, s) in SIZES.iter().enumerate() {
                                    ui.selectable_value(&mut self.size, k, s.0);
                                }
                            });
                    });
                    line(ui);
                    row(ui, "Kind", "", |ui| {
                        egui::ComboBox::from_id_salt("kind")
                            .width(150.0)
                            .selected_text(KINDS[self.kind].0)
                            .show_ui(ui, |ui| {
                                for (k, s) in KINDS.iter().enumerate() {
                                    ui.selectable_value(&mut self.kind, k, s.0);
                                }
                            });
                    });
                    if self.kind == CHOSEN {
                        line(ui);
                        row(ui, "File types", "Separated by semicolons", |ui| {
                            let edit = egui::TextEdit::singleline(&mut self.types)
                                .hint_text("exe; dll; msi")
                                .desired_width(150.0);
                            ui.add(edit);
                        });
                    }
                });
                heading(ui, "Folders to leave out");
                ui.push_id("out", |ui| {
                    places(ui, &mut self.skip, &mut self.skipped, "None")
                });
                ui.add_space(6.0);
                if let Some(w) = &self.wrong {
                    ui.colored_label(pal(ui).danger, w);
                }
                if ui.horizontal(|ui| primary(ui, symbol::SEARCH, "Scan", true)).inner {
                    let ctx = ui.ctx().clone();
                    self.scan(&ctx);
                }
                ui.add_space(4.0);
                ui.weak("Scanning changes nothing. Files marked online-only are left out, so they aren't downloaded.");
            });
    }

    fn working(&mut self, ui: &mut egui::Ui) {
        let (text, share, cancel) = match &self.now {
            Now::Scanning(s) => {
                let p = &s.progress;
                let found = files(p.found.load(Relaxed));
                let (done, total) = (p.meter.done.load(Relaxed), p.meter.total.load(Relaxed));
                if total > 0 {
                    let t = format!(
                        "Comparing: {} of {} read",
                        shell::big_size(done.min(total)),
                        shell::big_size(total)
                    );
                    (t, Some(done as f32 / total as f32), &p.cancel)
                } else if p.comparing.load(Relaxed) {
                    (format!("Comparing the starts of {found}"), None, &p.cancel)
                } else {
                    (format!("Listing: {found} so far"), None, &p.cancel)
                }
            }
            Now::Removing(r) => {
                let n = r.done.load(Relaxed);
                let t = format!("Checked and moved: {n} of {}", files(r.total));
                (t, Some(n as f32 / r.total.max(1) as f32), &*r.cancel)
            }
            _ => return,
        };
        let stopping = cancel.load(Relaxed);
        card(ui, |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if stopping { "Stopping..." } else { &text });
            });
            ui.add_space(4.0);
            if let Some(s) = share {
                let bar = egui::ProgressBar::new(s.clamp(0.0, 1.0))
                    .desired_height(6.0)
                    .fill(accent(ui));
                ui.add(bar);
                ui.add_space(4.0);
            }
            if ui
                .add_enabled(!stopping, egui::Button::new("Cancel"))
                .clicked()
            {
                cancel.store(true, Relaxed);
            }
            ui.add_space(8.0);
        });
    }

    fn summary(&self) -> String {
        let r = &self.report;
        let wasted: u64 = r.groups.iter().map(Group::wasted).sum();
        let copies: usize = r.groups.iter().map(|g| g.copies.len() - 1).sum();
        let mut t = match r.groups.len() {
            0 => "No duplicates".into(),
            _ => format!("{} to spare, {}", files(copies), shell::big_size(wasted)),
        };
        t += &format!("  ·  {} looked at", files(r.files));
        if r.away > 0 {
            t += &format!("  ·  {} online-only, not compared", files(r.away));
        }
        if r.unread > 0 {
            t += &format!(
                "  ·  {} couldn't be read",
                shell::thousands(r.unread as u64)
            );
        }
        t
    }

    fn tools(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if theme::button(ui, symbol::SEARCH, "New scan", Look::Quiet, true) {
                self.now = Now::Asking;
            }
            let any = !self.report.groups.is_empty();
            let mut keep = None;
            ui.add_enabled_ui(any, |ui| {
                let chevron = egui::RichText::new(symbol::DOWN).font(icon_font(10.0));
                ui.menu_button(("Select duplicates", chevron), |ui| {
                    ui.set_min_width(200.0);
                    ui.weak(
                        "Copies in program, system and project folders are never selected here.",
                    );
                    ui.separator();
                    for (t, k) in [
                        ("Keep the newest", Keep::Newest),
                        ("Keep the oldest", Keep::Oldest),
                        ("Keep the shortest path", Keep::ShortestPath),
                    ] {
                        if ui.button(t).clicked() {
                            keep = Some(k);
                        }
                    }
                    ui.separator();
                    if ui
                        .button("Keep the originals, not copies named after them")
                        .on_hover_text(ORIGINALS_HELP)
                        .clicked()
                    {
                        keep = Some(Keep::Originals);
                    }
                    if ui.button("Select names like...").clicked() {
                        self.naming = true;
                    }
                    ui.separator();
                    for f in &self.folders {
                        if ui.button(format!("Keep those in {f}")).clicked() {
                            keep = Some(Keep::In(f.clone()));
                        }
                    }
                    if ui.button("Keep those in another folder...").clicked()
                        && let Some(p) = rfd::FileDialog::new().pick_folder()
                    {
                        keep = Some(Keep::In(p.to_string_lossy().into_owned()));
                    }
                });
            });
            if let Some(k) = keep {
                self.chosen = choose(&self.report.groups, &k);
            }
            let some = !self.chosen.is_empty();
            if ui
                .add_enabled(some, egui::Button::new("Select none"))
                .clicked()
            {
                self.chosen.clear();
            }
            if ui
                .add_enabled(any, egui::Button::new("Export..."))
                .clicked()
            {
                let text = self.report.csv(&self.chosen);
                std::thread::spawn(move || {
                    let d = rfd::FileDialog::new().add_filter("CSV file", &["csv"]);
                    if let Some(f) = d.set_file_name("duplicates.csv").save_file() {
                        let _ = std::fs::write(f, text);
                    }
                });
            }
        });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let report = self.report.clone();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, ROW, self.rows.len(), |ui, range| {
                for k in range {
                    let (g, copy) = self.rows[k];
                    let group = &report.groups[g];
                    let width = ui.available_width() - 10.0;
                    let (r, _) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
                    match copy {
                        None => self.head(ui, r, g, group),
                        Some(c) => {
                            let id = ui.scope_id().with(("copy", g, c));
                            let resp = ui.interact(r, id, Sense::click());
                            self.copy(ui, r, resp, group, (g, c));
                        }
                    }
                }
            });
    }

    fn copy(&mut self, ui: &mut egui::Ui, r: Rect, resp: egui::Response, group: &Group, at: At) {
        let c = &group.copies[at.1];
        let (folder, file) = parts(c);
        let low = if at.1 + 1 == group.copies.len() {
            10
        } else {
            0
        };
        let round = CornerRadius {
            sw: low,
            se: low,
            ..CornerRadius::ZERO
        };
        ui.painter().rect_filled(r, round, surface(ui));
        if self.selected == Some(at) {
            ui.painter().rect_filled(r, round, shade(ui, 18));
        } else if resp.hovered() {
            ui.painter().rect_filled(r, round, shade(ui, 9));
        }
        let tick = Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), Vec2::splat(18.0));
        let t = ui.interact(tick.expand(5.0), resp.id.with("tick"), Sense::click());
        let on = self.chosen.contains(&at);
        t.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &c.path));
        let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        if on {
            p.rect_filled(tick, 4.0, accent(ui));
            let a = tick.min;
            let points = vec![a + vec2(4.0, 9.5), a + vec2(7.5, 13.0), a + vec2(14.0, 5.5)];
            p.line(points, (1.8, on_accent(ui)));
        } else {
            let edge = if t.hovered() || t.has_focus() {
                accent(ui)
            } else {
                shade(ui, 130)
            };
            p.rect_stroke(tick, 4.0, (1.0, edge), egui::StrokeKind::Inside);
        }
        let weak = ui.visuals().weak_text_color();
        let y = r.center().y;
        let font = FontId::proportional(13.0);
        let date = p.text(
            pos2(r.right() - 14.0, y),
            Align2::RIGHT_CENTER,
            shell::date(c.modified),
            font.clone(),
            weak,
        );
        let mut right = date.left() - 16.0;
        if c.delicate {
            let w = p.text(
                pos2(right, y),
                Align2::RIGHT_CENTER,
                "May be needed here",
                FontId::proportional(12.0),
                caution(ui),
            );
            right = w.left() - 16.0;
        }
        let room = Rect::from_x_y_ranges(r.left()..=right, r.y_range());
        let p = p.with_clip_rect(room.intersect(p.clip_rect()));
        // The folders of a group start in one column, so they are easy to compare.
        let name_x = r.left() + 46.0;
        let widest = group
            .copies
            .iter()
            .map(|c| {
                let g = p.layout_no_wrap(parts(c).1.to_string(), font.clone(), weak);
                g.size().x
            })
            .fold(0.0f32, f32::max)
            .min(r.width() * 0.45);
        let names = Rect::from_x_y_ranges(name_x..=name_x + widest, r.y_range());
        p.with_clip_rect(names.intersect(p.clip_rect())).text(
            pos2(name_x, y),
            Align2::LEFT_CENTER,
            file,
            font.clone(),
            ui.visuals().text_color(),
        );
        p.text(
            pos2(name_x + widest + 16.0, y),
            Align2::LEFT_CENTER,
            folder,
            font,
            weak,
        );
        if t.clicked() && !toggle(&self.report.groups, &mut self.chosen, at) {
            self.every = Some(at);
        }
        if resp.clicked() {
            self.selected = Some(at);
        }
        if resp.double_clicked() {
            shell::open(&c.path);
        }
        resp.on_hover_text(&c.path).context_menu(|ui| {
            compact_menu(ui);
            if menu_item(ui, symbol::OPEN_FILE, "Open", "") {
                shell::open(&c.path);
            }
            if menu_item(ui, symbol::FOLDER_OPEN, "Open file location", "") {
                shell::open_in_folder(&c.path);
            }
            if menu_item(ui, symbol::LINK, "Copy full name", "") {
                shell::copy_text(&c.path);
            }
            ui.separator();
            if menu_item(ui, symbol::PROPERTIES, "Properties", "") {
                shell::properties(&c.path);
            }
        });
    }

    /// What was done, and what wasn't.
    fn news(&mut self, ui: &mut egui::Ui) {
        let Some((t, left)) = &self.said else { return };
        let mut close = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                let width = (ui.available_width() - 70.0).max(80.0);
                ui.allocate_ui_with_layout(
                    vec2(width, 34.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_width(width);
                        ui.add(egui::Label::new(t).wrap());
                    },
                );
                close = ui.button("OK").clicked();
            });
            if !left.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt("left")
                    .max_height(90.0)
                    .show_rows(ui, 18.0, left.len(), |ui, range| {
                        for (p, why) in &left[range] {
                            ui.add(egui::Label::new(format!("{why}: {p}")).truncate());
                        }
                    });
            }
        });
        if close {
            self.said = None;
        }
    }

    fn showing(&mut self, ui: &mut egui::Ui) {
        self.tools(ui);
        ui.add_space(6.0);
        self.news(ui);
        if self.report.groups.is_empty() {
            return;
        }
        egui::Panel::bottom("remove")
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                top: 10,
                ..Default::default()
            }))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let some = !self.chosen.is_empty();
                    if primary(ui, symbol::BIN, "Move to Recycle Bin...", some) {
                        self.scope = None;
                        self.confirm = true;
                    }
                    ui.add_space(8.0);
                    ui.weak(if some {
                        format!(
                            "{} selected, {}",
                            files(self.chosen.len()),
                            shell::big_size(self.bytes())
                        )
                    } else {
                        "Nothing selected".into()
                    });
                });
            });
        if ui.available_width() > 800.0 {
            let item = self.selected.map(|a| {
                let g = &self.report.groups[a.0];
                Item {
                    path: g.copies[a.1].path.clone(),
                    size: g.size,
                    modified: g.copies[a.1].modified,
                    dir: false,
                }
            });
            let ctx = ui.ctx().clone();
            let p = self.preview.get_or_insert_with(|| Preview::new(ctx));
            egui::Panel::right("duplicate")
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    left: 10,
                    top: 6,
                    ..Default::default()
                }))
                .show_separator_line(false)
                .resizable(false)
                .exact_size(280.0)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(surface(ui))
                        .stroke((1.0, pal(ui).line))
                        .corner_radius(12.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            p.show(ui, item);
                        });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| self.list(ui));
    }

    fn asks(&mut self, ctx: &egui::Context) {
        let going = self.going();
        let groups = &self.report.groups;
        let delicate = going
            .iter()
            .filter(|a| groups[a.0].copies[a.1].delicate)
            .count();
        let whole = self.whole(&going);
        let lost: usize = whole.iter().map(|&g| groups[g].copies.len()).sum();
        let bytes: u64 = going.iter().map(|a| groups[a.0].size).sum();
        let mut open = true;
        let (mut go, mut no) = (false, false);
        window(ctx, "Move to Recycle Bin?", &mut open, |ui| {
            ui.set_width(420.0);
            let from = if self.scope.is_some() {
                "From this group: "
            } else {
                ""
            };
            let stays = if whole.is_empty() {
                " One copy of each stays."
            } else {
                ""
            };
            ui.label(format!(
                "{from}{}, {}.{stays}",
                files(going.len()),
                shell::big_size(bytes)
            ));
            if !whole.is_empty() {
                ui.add_space(4.0);
                ui.colored_label(
                    pal(ui).danger,
                    format!(
                        "No copy is left of {}: you selected all {}.",
                        files(whole.len()),
                        files(lost)
                    ),
                );
            }
            ui.add_space(4.0);
            ui.label("Each is compared again with the copy that stays, byte by byte, just before it is moved. Files that changed are left alone.");
            ui.add_space(4.0);
            ui.label(
                "In a folder synced with a cloud such as Google Drive, they are removed there too.",
            );
            if delicate > 0 {
                ui.add_space(4.0);
                ui.colored_label(
                    caution(ui),
                    format!(
                        "{} in program, system or project folders. Programs may stop working without them.",
                        files(delicate)
                    ),
                );
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                go = primary(ui, symbol::BIN, "Move to Recycle Bin", true) || enter;
                no = theme::button(ui, "", "Cancel", Look::Quiet, true);
            });
        });
        if go || no || !open {
            self.confirm = false;
        }
        if no || !open {
            self.scope = None;
        }
        if go {
            self.said = None;
            self.recycle(ctx);
        }
    }

    /// Asks before the last copy of a file is selected. Asked every time.
    fn every_ask(&mut self, ctx: &egui::Context) {
        let Some(at) = self.every else { return };
        let group = &self.report.groups[at.0];
        let name = parts(&group.copies[at.1]).1.to_string();
        let n = group.copies.len();
        let mut open = true;
        let (mut go, mut no) = (false, false);
        window(ctx, "Select every copy?", &mut open, |ui| {
            ui.set_width(420.0);
            ui.label(format!(
                "Then all {n} copies of {name} go to the Recycle Bin and none is left anywhere."
            ));
            ui.add_space(4.0);
            ui.colored_label(
                pal(ui).danger,
                "Only do this for a file you don't need at all.",
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                go = primary(ui, "", "Select all copies", true) || enter;
                no = theme::button(ui, "", "Cancel", Look::Quiet, true);
            });
        });
        if go {
            self.chosen.insert(at);
        }
        if go || no || !open {
            self.every = None;
        }
    }

    /// Asks for name patterns and selects the copies they match.
    fn naming_ask(&mut self, ctx: &egui::Context) {
        if !self.naming {
            return;
        }
        let mut open = true;
        let (mut go, mut no) = (false, false);
        window(ctx, "Select names like", &mut open, |ui| {
            ui.set_width(420.0);
            ui.label("Copies whose names match are selected, and the others in their group stay. Where every name in a group matches, nothing there is selected.");
            ui.add_space(8.0);
            let edit = egui::TextEdit::singleline(&mut self.pattern)
                .hint_text("* (1).*; Copy of *")
                .desired_width(f32::INFINITY);
            let r = ui.add(edit);
            if !r.has_focus() && self.pattern.is_empty() {
                r.request_focus();
            }
            go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(4.0);
            ui.weak("* is any text and ? one character. Separate patterns with semicolons.");
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.weak("Add:");
                for p in NAMED {
                    if ui.small_button(p).clicked() {
                        let t = self.pattern.trim().trim_end_matches(';').trim();
                        self.pattern = if t.is_empty() {
                            p.to_string()
                        } else {
                            format!("{t}; {p}")
                        };
                    }
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let some = !self.pattern.trim().is_empty();
                go |= primary(ui, "", "Select", some);
                no = theme::button(ui, "", "Cancel", Look::Quiet, true);
            });
        });
        if go && !self.pattern.trim().is_empty() {
            self.chosen = choose(&self.report.groups, &Keep::Unlike(self.pattern.clone()));
            if self.chosen.is_empty() {
                self.said = Some(("No copy has a name like that".into(), vec![]));
            }
            self.naming = false;
        }
        if no || !open {
            self.naming = false;
        }
    }

    /// The row above a group's copies, with a button that moves just this group's selected copies.
    fn head(&mut self, ui: &egui::Ui, r: Rect, g: usize, group: &Group) {
        let r = Rect::from_min_max(r.min + vec2(0.0, 6.0), r.max);
        let round = CornerRadius {
            nw: 10,
            ne: 10,
            ..CornerRadius::ZERO
        };
        let p = ui.painter();
        p.rect_filled(r, round, surface(ui));
        p.rect_filled(r, round, shade(ui, 8));
        let weak = ui.visuals().weak_text_color();
        let y = r.center().y;
        let t = p.text(
            pos2(r.left() + 14.0, y),
            Align2::LEFT_CENTER,
            format!("{} copies", group.copies.len()),
            bold(13.5),
            ui.visuals().text_color(),
        );
        p.text(
            pos2(t.right() + 12.0, y),
            Align2::LEFT_CENTER,
            format!("{} each", shell::big_size(group.size)),
            FontId::proportional(13.0),
            weak,
        );
        let mut right = r.right() - 14.0;
        let picked = (0..group.copies.len())
            .filter(|&k| self.chosen.contains(&(g, k)))
            .count();
        if picked > 0 {
            let b = Rect::from_center_size(pos2(r.right() - 20.0, y), Vec2::splat(26.0));
            let id = ui.scope_id().with(("bin", g));
            let resp = ui.interact(b, id, Sense::click());
            let tip = if picked == 1 {
                "Move the selected copy to the Recycle Bin".to_string()
            } else {
                format!("Move the {picked} selected copies to the Recycle Bin")
            };
            paint_button(ui, b, &resp, symbol::BIN, &tip, false);
            if resp.on_hover_text(tip).clicked() {
                self.scope = Some(g);
                self.confirm = true;
            }
            right = b.left() - 8.0;
        }
        p.text(
            pos2(right, y),
            Align2::RIGHT_CENTER,
            format!("{} to spare", shell::big_size(group.wasted())),
            FontId::proportional(13.0),
            weak,
        );
    }
}

fn surface(ui: &egui::Ui) -> Color32 {
    pal(ui).card
}

fn caution(ui: &egui::Ui) -> Color32 {
    pal(ui).warn
}

fn on_accent(ui: &egui::Ui) -> Color32 {
    pal(ui).on_accent()
}

/// The button that does what the page is for.
fn primary(ui: &mut egui::Ui, icon: &str, text: &str, on: bool) -> bool {
    theme::button(ui, icon, text, Look::Primary, on)
}

impl App {
    /// Shown instead of the search while looking for duplicates. True when it was.
    pub(super) fn duplicates(&mut self, ui: &mut egui::Ui) -> bool {
        if !matches!(self.dialog, Some(Dialog::Duplicates)) {
            return false;
        }
        let ctx = ui.ctx().clone();
        let beside = self.side(ui);
        let frame = self.paper(ui, beside).inner_margin(PAGE);
        let page = &mut self.duplicates;
        page.receive(&ctx);
        let esc = !ctx.any_popup_open() && ui.input(|i| i.key_pressed(Key::Escape));
        let mut leave = esc && !page.busy();
        if esc {
            page.confirm = false;
            page.scope = None;
            page.every = None;
            page.naming = false;
        }
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            if page.busy() {
                ui.disable();
            }
            ui.horizontal(|ui| {
                if !beside {
                    leave |= back(ui);
                }
                ui.label(egui::RichText::new("Duplicates").font(bold(22.0)));
            });
            ui.weak(match page.now {
                Now::Showing => page.summary(),
                _ => "Files with the same contents, in the folders you choose".into(),
            });
            ui.add_space(8.0);
            match page.now {
                Now::Asking => page.asking(ui),
                Now::Showing => page.showing(ui),
                _ => page.working(ui),
            }
        });
        if page.confirm {
            page.asks(&ctx);
        }
        page.every_ask(&ctx);
        page.naming_ask(&ctx);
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
    fn one_copy_always_stays() {
        let c = Copy {
            path: "D:\\a".into(),
            modified: 0,
            delicate: false,
        };
        let g = [Group {
            size: 1,
            copies: vec![c.clone(), c.clone(), c],
        }];
        let mut chosen = HashSet::new();
        assert!(toggle(&g, &mut chosen, (0, 0)) && toggle(&g, &mut chosen, (0, 1)));
        assert!(!toggle(&g, &mut chosen, (0, 2)));
        assert!(toggle(&g, &mut chosen, (0, 0)) && toggle(&g, &mut chosen, (0, 2)));
        assert_eq!(chosen.len(), 2);
        assert_eq!(rows(&g).len(), 4);
    }
}
