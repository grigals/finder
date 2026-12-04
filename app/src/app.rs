//! The window's state and what its commands do. The menu, dialogs and list are drawn in the modules below.
use crate::engine::{Engine, Request, Results};
use crate::icons::Icons;
use crate::popup::{self, Popup};
use crate::preview::{Item, Preview};
use crate::query::Opts;
use crate::search::{Order, SortKey};
use crate::settings::{self, Glass, Settings, Theme};
use crate::{Args, com, glass, shell, theme, titlebar, tray, ui, update};
use eframe::egui::{self, Key, Modifiers};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

mod duplicates;
mod list;
mod menu;
mod options;
mod pages;
mod space;

pub const FILTERS: [(&str, &str); 8] = [
    ("All files", ""),
    ("Audio", "audio:"),
    ("Compressed", "zip:"),
    ("Document", "doc:"),
    ("Executable", "exe:"),
    ("Folder", "folder:"),
    ("Picture", "pic:"),
    ("Video", "video:"),
];

pub fn title(k: SortKey) -> &'static str {
    match k {
        SortKey::Name => "Name",
        SortKey::Path => "Path",
        SortKey::Size => "Size",
        SortKey::Ext => "Extension",
        SortKey::Type => "Type",
        SortKey::Modified => "Date Modified",
        SortKey::Created => "Date Created",
        SortKey::Attributes => "Attributes",
    }
}

fn preference(t: Theme) -> egui::ThemePreference {
    match t {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    General,
    Appearance,
    Glance,
    Search,
    Index,
    Ai,
    Help,
    Updates,
    About,
}

/// What came of looking for a newer version.
#[derive(PartialEq, Clone, Copy)]
enum Looking {
    No,
    Now,
    Latest,
    Failed,
}

enum Dialog {
    Rename {
        path: String,
        name: String,
        error: Option<String>,
        first: bool,
    },
    Bookmark {
        name: String,
    },
    Organize,
    Options(options::Page),
    Duplicates,
    Space,
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Open,
    OpenFolder,
    Explore,
    Admin,
    Copy,
    Cut,
    CopyPath,
    CopyName,
    CopyFolder,
    Rename,
    Delete,
    DeleteForever,
    Properties,
}

/// How much of the window's own colour is left on glass. Dark needs more, or bright things behind it turn it a muddy
/// grey.
fn tint(dark: bool) -> f32 {
    if dark { 0.74 } else { 0.62 }
}

/// The settings file was changed by someone else.
static EDITED: AtomicBool = AtomicBool::new(false);

pub struct App {
    e: Arc<Engine>,
    s: Settings,
    saved: Settings,
    saved_at: Instant,
    transient: bool,
    text: String,
    asked: Option<(String, Opts, usize, SortKey, bool, bool)>,
    res: Option<Arc<Results>>,
    sel: HashSet<u32>,
    sel_bytes: Option<(u64, u64)>,
    anchor: usize,
    cursor: usize,
    top: f64,
    left: f32,
    /// How wide the columns are now; less than was chosen where there is no room.
    widths: Vec<f32>,
    drag_from: Option<(f32, f64)>,
    reveal: bool,
    list_focus: bool,
    focus_search: bool,
    select_text: bool,
    dialog: Option<Dialog>,
    duplicates: duplicates::Page,
    space: space::Page,
    /// The menu is to open.
    open_menu: bool,
    /// So is the list of ways to show results.
    open_view: bool,
    notice: Option<(String, Instant)>,
    icons: Icons,
    logo: egui::TextureHandle,
    preview: Option<Preview>,
    popup: Option<Arc<Popup>>,
    /// Glance, drawn in this window for a picture of it.
    posing: Option<Arc<Popup>>,
    hwnd: isize,
    /// Whether glass was asked for, and whether Windows gave it.
    glass: Option<(Glass, bool)>,
    /// Started out of sight and not hidden yet.
    background: bool,
    typist: Option<crate::typist::Typist>,
    drag_files: bool,
    /// Windows took the mouse button's release while files were dragged out.
    dragged: bool,
    quick_told: bool,
    news: Option<String>,
    looking: Looking,
    hint_closed: bool,
    full_screen: bool,
    on_top: bool,
    east_asian: Option<bool>,
    start: Instant,
    shot: Option<std::path::PathBuf>,
    frames: u32,
    shot_sent: bool,
    shot_done: Arc<AtomicBool>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        engine: Arc<Engine>,
        settings: Settings,
        args: Args,
        transient: bool,
    ) -> App {
        let ctx = cc.egui_ctx.clone();
        ui::fonts(&ctx, false);
        theme::choose(&settings.accent);
        theme::styles(&ctx);
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let c = ctx.clone();
        engine.set_wake(move || c.request_repaint());
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let hwnd = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(w)) => Some(w.hwnd.get()),
            _ => None,
        };
        // The window is still hidden here, so it never shows in the wrong colours.
        ctx.set_theme(preference(settings.theme));
        if let Some(h) = hwnd {
            titlebar::attach(h);
            match settings.theme {
                Theme::Light => titlebar::set(false, true),
                Theme::Dark => titlebar::set(true, true),
                Theme::System => {}
            }
        }
        if !transient && !args.new_window {
            if let Some(h) = hwnd {
                tray::set_main(h);
            }
            if args.background
                && let Some(h) = hwnd
            {
                tray::cloak(h, true);
            }
            tray::configure(
                settings.tray || args.background,
                settings.hotkey,
                settings.quick,
            );
            tray::start(ctx.clone());
        }
        let mut settings = settings;
        settings.space_map |= args.dialog.as_deref() == Some("space-map");
        settings.preview |= args.dialog.as_deref() == Some("preview");
        if args.background {
            settings.tray = true;
        }
        let main = !transient && !args.new_window;
        let popup = main.then(|| Popup::new(engine.clone(), &ctx));
        if main && settings.updates && update::due(settings.update_checked) {
            let c = ctx.clone();
            let wake = move || c.request_repaint();
            update::check(&settings.update_from, settings.update_early, false, wake);
        }
        let pose = args.screenshot.is_some() && args.quick.is_some();
        let posing = pose.then(|| Popup::new(engine.clone(), &ctx));
        if pose {
            tray::QUICK_SHOWN.store(true, SeqCst);
        }
        *popup::FIRST.lock() = args.quick.clone();
        if main {
            let c = ctx.clone();
            settings::watch(move || {
                EDITED.store(true, SeqCst);
                c.request_repaint();
            });
        }
        let first = settings.clone();
        let page = |t| Some(Dialog::Options(options::Page::new(t, &first)));
        let mut duplicates = duplicates::Page::default();
        if let Some(d @ ("duplicates" | "duplicates-confirm")) = args.dialog.as_deref()
            && let Some(f) = args.screenshot.as_ref().and(args.search.clone())
        {
            duplicates = duplicates::Page::at(f);
            duplicates.rehearse = d == "duplicates-confirm";
            duplicates.scan(&ctx);
        }
        let large = ctx.native_pixels_per_point().unwrap_or(1.0) > 1.25;
        App {
            e: engine,
            saved: settings.clone(),
            saved_at: Instant::now(),
            s: settings,
            transient,
            text: args.search.unwrap_or_default(),
            asked: None,
            res: None,
            sel: HashSet::new(),
            sel_bytes: None,
            anchor: 0,
            cursor: 0,
            top: 0.0,
            left: 0.0,
            widths: vec![],
            drag_from: None,
            reveal: false,
            list_focus: false,
            focus_search: true,
            select_text: false,
            open_view: args.dialog.as_deref() == Some("view"),
            open_menu: args.dialog.as_deref() == Some("menu"),
            dialog: match args.dialog.as_deref() {
                Some("find") => {
                    let mut p = options::Page::new(Tab::General, &first);
                    p.find = "size".into();
                    Some(Dialog::Options(p))
                }
                Some("settings" | "options") => page(Tab::General),
                Some("appearance") => page(Tab::Appearance),
                Some("glance") => page(Tab::Glance),
                Some("search") => page(Tab::Search),
                Some("places" | "exclude" | "index") => page(Tab::Index),
                Some("ai") => page(Tab::Ai),
                Some("syntax" | "keys" | "help") => page(Tab::Help),
                Some("updates") => page(Tab::Updates),
                Some("about") => page(Tab::About),
                Some("duplicates" | "duplicates-confirm") => Some(Dialog::Duplicates),
                Some("space" | "space-map") => Some(Dialog::Space),
                Some("bookmark") => Some(Dialog::Bookmark {
                    name: String::new(),
                }),
                _ => None,
            },
            duplicates,
            space: Default::default(),
            notice: None,
            logo: {
                const N: usize = 72;
                let i = egui::ColorImage::from_rgba_unmultiplied([N, N], &glass::draw(N));
                ctx.load_texture("logo", i, egui::TextureOptions::LINEAR)
            },
            preview: None,
            popup,
            posing,
            hwnd: hwnd.unwrap_or(0),
            glass: None,
            background: main && args.background,
            typist: args.typed.as_deref().map(|t| {
                let ctx = ctx.clone();
                crate::typist::Typist::new(t, move || {
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                    ctx.request_repaint_of(popup::id());
                })
            }),
            drag_files: false,
            dragged: false,
            quick_told: false,
            news: None,
            looking: Looking::No,
            icons: Icons::new(ctx, egui::ViewportId::ROOT, large),
            hint_closed: false,
            full_screen: false,
            on_top: false,
            east_asian: None,
            start: Instant::now(),
            shot: args.screenshot,
            frames: 0,
            shot_sent: false,
            shot_done: Default::default(),
        }
    }

    fn ask(&mut self) {
        let now = (
            self.text.clone(),
            self.s.opts,
            self.s.filter,
            self.s.sort,
            self.s.desc,
            self.s.folders_first,
        );
        if self.asked.as_ref() == Some(&now) {
            return;
        }
        if let Some(a) = &self.asked {
            let fresh = (&a.0, a.1, a.2) != (&now.0, now.1, now.2);
            if fresh {
                self.sel.clear();
                self.sel_bytes = None;
            }
            self.top = 0.0;
            self.anchor = 0;
            self.cursor = 0;
        }
        self.e.search(Request {
            text: self.text.clone(),
            filter: FILTERS.get(self.s.filter).map_or("", |f| f.1).to_string(),
            opts: self.s.opts,
            order: Order {
                key: self.s.sort,
                desc: self.s.desc,
                folders_first: self.s.folders_first,
            },
        });
        self.asked = Some(now);
    }

    fn receive(&mut self) {
        let new = self.e.results.lock().clone();
        let Some(new) = new else { return };
        if self.res.as_ref().is_some_and(|r| r.serial == new.serial) {
            return;
        }
        if self.res.as_ref().is_some_and(|r| r.epoch != new.epoch) {
            self.sel.clear();
            self.sel_bytes = None;
        }
        // Keep the cursor on the same file when the list changes around it.
        if self.sel.len() == 1
            && let Some(id) = self.sel.iter().next()
            && new.ids.get(self.cursor) != Some(id)
            && let Some(p) = new.ids.iter().position(|i| i == id)
        {
            self.top = (self.top + p as f64 - self.cursor as f64).max(0.0);
            self.cursor = p;
            self.anchor = p;
        }
        if self.shot.is_some() && self.s.preview && self.sel.is_empty() {
            self.sel.extend(new.ids.first());
        }
        let last = new.ids.len().saturating_sub(1);
        self.cursor = self.cursor.min(last);
        self.anchor = self.anchor.min(last);
        self.res = Some(new);
    }

    fn count(&self) -> usize {
        self.res.as_ref().map_or(0, |r| r.ids.len())
    }

    /// The one selected entry, for the preview.
    fn single(&self) -> Option<Item> {
        let r = self.res.as_ref().filter(|_| self.sel.len() == 1)?;
        let i = *self.sel.iter().next()?;
        let ix = self.e.index.read();
        (ix.epoch == r.epoch && (i as usize) < ix.len() && ix.is_alive(i)).then(|| Item {
            path: ix.full_path(i),
            size: ix.meta(i).size,
            modified: ix.meta(i).mtime,
            dir: ix.is_dir(i),
        })
    }

    /// The selected entries in list order, with their paths.
    fn chosen(&self, most: usize) -> Vec<(String, bool)> {
        let Some(r) = &self.res else { return vec![] };
        let ix = self.e.index.read();
        if ix.epoch != r.epoch {
            return vec![];
        }
        let one = |i: u32| (ix.full_path(i), ix.is_dir(i));
        if self.sel.len() == 1
            && let Some(&i) = r.ids.get(self.cursor)
            && self.sel.contains(&i)
        {
            return vec![one(i)];
        }
        r.ids
            .iter()
            .filter(|i| self.sel.contains(i))
            .take(most)
            .map(|&i| one(i))
            .collect()
    }

    fn act(&mut self, a: Act) {
        let few = matches!(
            a,
            Act::Open | Act::OpenFolder | Act::Explore | Act::Properties | Act::Admin
        );
        let items = self.chosen(if few { 20 } else { usize::MAX });
        if items.is_empty() {
            return;
        }
        let paths = || items.iter().map(|i| i.0.clone()).collect::<Vec<_>>();
        let lines = |f: &dyn Fn(&str) -> String| {
            items
                .iter()
                .map(|i| f(&i.0))
                .collect::<Vec<_>>()
                .join("\r\n")
        };
        let parent = |p: &str| {
            p.rsplit_once('\\').map_or(String::new(), |x| {
                if x.0.ends_with(':') {
                    format!("{}\\", x.0)
                } else {
                    x.0.to_string()
                }
            })
        };
        match a {
            Act::Open => {
                self.remember();
                items.iter().for_each(|i| shell::open(&i.0));
            }
            Act::OpenFolder => {
                self.remember();
                items.iter().for_each(|i| shell::open_in_folder(&i.0));
            }
            Act::Explore => items.iter().for_each(|i| {
                if i.1 {
                    shell::explore(&i.0)
                } else {
                    shell::explore(&parent(&i.0))
                }
            }),
            Act::Admin => items.iter().for_each(|i| shell::run_as_admin(&i.0)),
            Act::Copy => shell::copy_files(&paths(), false),
            Act::Cut => shell::copy_files(&paths(), true),
            Act::CopyPath => shell::copy_text(&lines(&|p| p.to_string())),
            Act::CopyName => shell::copy_text(&lines(&|p| {
                p.rsplit('\\')
                    .find(|x| !x.is_empty())
                    .unwrap_or(p)
                    .to_string()
            })),
            Act::CopyFolder => shell::copy_text(&lines(&parent)),
            Act::Rename => {
                let path = items[0].0.clone();
                let name = path.rsplit('\\').next().unwrap_or("").to_string();
                if !name.is_empty() {
                    self.dialog = Some(Dialog::Rename {
                        path,
                        name,
                        error: None,
                        first: true,
                    });
                }
            }
            Act::Delete => shell::delete(paths(), false),
            Act::DeleteForever => shell::delete(paths(), true),
            Act::Properties => items.iter().for_each(|i| shell::properties(&i.0)),
        }
    }

    fn remember(&mut self) {
        let t = self.text.trim().to_string();
        if self.s.keep_history && !t.is_empty() && !self.transient {
            self.s.history.retain(|h| *h != t);
            self.s.history.insert(0, t);
            self.s.history.truncate(50);
        }
    }

    fn sort_by(&mut self, k: SortKey) {
        if self.s.sort == k {
            self.s.desc = !self.s.desc;
        } else {
            self.s.sort = k;
            // Newest and biggest first is what people expect from these.
            self.s.desc = matches!(k, SortKey::Size | SortKey::Modified | SortKey::Created);
        }
    }

    fn select_row(&mut self, row: usize, m: Modifiers) {
        let Some(r) = self.res.clone() else { return };
        if r.ids.is_empty() {
            return;
        }
        let last = r.ids.len() - 1;
        let row = row.min(last);
        if m.shift {
            if !m.command {
                self.sel.clear();
            }
            let a = self.anchor.min(last);
            self.sel.extend(&r.ids[a.min(row)..=a.max(row)]);
        } else if m.command {
            if !self.sel.remove(&r.ids[row]) {
                self.sel.insert(r.ids[row]);
            }
            self.anchor = row;
        } else {
            self.sel.clear();
            self.sel.insert(r.ids[row]);
            self.anchor = row;
        }
        self.cursor = row;
        self.sel_bytes = None;
    }

    fn select_all(&mut self) {
        if let Some(r) = &self.res {
            self.sel = r.ids.iter().copied().collect();
            self.sel_bytes = None;
        }
    }

    fn select_others(&mut self) {
        if let Some(r) = &self.res {
            let others = r.ids.iter().copied().filter(|i| !self.sel.contains(i));
            self.sel = others.collect();
            self.sel_bytes = None;
        }
    }

    fn export(&self) {
        let Some(r) = self.res.clone() else { return };
        let e = self.e.clone();
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new()
                .add_filter("CSV file", &["csv"])
                .add_filter("File list", &["efu"])
                .add_filter("Text file", &["txt"]);
            let Some(f) = dialog.set_file_name("results.csv").save_file() else {
                return;
            };
            let kind = f
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let text = {
                let ix = e.index.read();
                if ix.epoch != r.epoch {
                    return; // the list was replaced meanwhile
                }
                ui::export_text(&ix, &r.ids, &kind)
            };
            let _ = std::fs::write(f, text);
        });
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() || ctx.any_popup_open() {
            return;
        }
        let list = self.list_focus;
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        const CTRL: Modifiers = Modifiers::COMMAND;
        const SHIFT: Modifiers = Modifiers::SHIFT;
        const ALT: Modifiers = Modifiers::ALT;
        const PLAIN: Modifiers = Modifiers::NONE;
        if hit(PLAIN, Key::F10) {
            self.open_menu = true;
        }
        // More specific shortcuts first: a plain key also accepts extra Shift.
        if list {
            if hit(CTRL | SHIFT, Key::C) {
                self.act(Act::CopyPath);
            } else {
                let (copy, cut) = ctx.input(|i| {
                    (
                        i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                        i.events.iter().any(|e| matches!(e, egui::Event::Cut)),
                    )
                });
                if copy {
                    self.act(Act::Copy);
                }
                if cut {
                    self.act(Act::Cut);
                }
            }
            if hit(SHIFT, Key::Delete) {
                self.act(Act::DeleteForever);
            } else if hit(PLAIN, Key::Delete) {
                self.act(Act::Delete);
            }
            if hit(CTRL | SHIFT, Key::A) {
                self.select_others();
            } else if hit(CTRL, Key::A) {
                self.select_all();
            }
        }
        if hit(PLAIN, Key::F2) {
            self.act(Act::Rename);
        }
        let first = |s: &mut Self| {
            if s.sel.is_empty() && s.count() > 0 {
                s.select_row(0, PLAIN);
            }
        };
        if hit(ALT, Key::Enter) || hit(CTRL | ALT, Key::Enter) {
            self.act(Act::Properties);
        } else if hit(CTRL, Key::Enter) {
            first(self);
            self.act(Act::OpenFolder);
        } else if hit(PLAIN, Key::Enter) {
            first(self);
            self.act(Act::Open);
        }
        if hit(PLAIN, Key::Escape) {
            if !self.text.is_empty() && !list {
                self.text.clear();
            } else if self.s.tray && !self.transient {
                tray::hide();
            }
            self.focus_search = true;
        }
        if hit(CTRL, Key::F) || hit(PLAIN, Key::F3) || hit(ALT, Key::D) || hit(CTRL, Key::L) {
            self.focus_search = true;
            self.select_text = true;
        }
        for (k, f) in [
            (Key::I, 0),
            (Key::B, 1),
            (Key::U, 2),
            (Key::M, 3),
            (Key::R, 4),
        ] {
            if hit(CTRL, k) {
                let o = &mut self.s.opts;
                if let Some(v) = [
                    &mut o.case,
                    &mut o.word,
                    &mut o.path,
                    &mut o.diacritics,
                    &mut o.regex,
                ]
                .into_iter()
                .nth(f)
                {
                    *v = !*v;
                }
            }
        }
        let sorts = [
            SortKey::Name,
            SortKey::Path,
            SortKey::Size,
            SortKey::Ext,
            SortKey::Type,
            SortKey::Modified,
            SortKey::Created,
        ];
        for (k, key) in [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
        ]
        .into_iter()
        .zip(sorts)
        {
            if hit(CTRL, k) {
                self.sort_by(key);
            }
        }
        if hit(CTRL | SHIFT, Key::D) {
            self.dialog = Some(Dialog::Duplicates);
        } else if hit(CTRL, Key::D) {
            self.dialog = Some(Dialog::Bookmark {
                name: self.text.clone(),
            });
        }
        if hit(CTRL | SHIFT, Key::S) {
            self.dialog = Some(Dialog::Space);
        } else if hit(CTRL, Key::S) {
            self.export();
        }
        // Ctrl+, opens Settings in all the grigals apps; Ctrl+P stays for those used to it.
        if hit(CTRL, Key::Comma) || hit(CTRL, Key::P) {
            self.open_options(Tab::General);
        }
        if hit(CTRL, Key::W) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if hit(CTRL, Key::Q) {
            self.exit(ctx);
        }
        if hit(CTRL, Key::N) {
            ui::new_window();
        }
        if hit(CTRL, Key::T) {
            self.toggle_top(ctx);
        }
        if hit(ALT, Key::P) {
            self.s.preview = !self.s.preview;
        }
        if hit(PLAIN, Key::F5) {
            self.asked = None;
        }
        if hit(PLAIN, Key::F11) {
            self.toggle_full(ctx);
        }
        if hit(PLAIN, Key::F1) {
            self.open_options(Tab::Help);
        }
        if hit(CTRL, Key::Plus) || hit(CTRL, Key::Equals) {
            self.s.zoom = (self.s.zoom + 0.1).min(3.0);
        }
        if hit(CTRL, Key::Minus) {
            self.s.zoom = (self.s.zoom - 0.1).max(0.5);
        }
        if hit(CTRL, Key::Num0) {
            self.s.zoom = 1.0;
        }
        // Moving through the list works from the search box too.
        let n = self.count();
        if n > 0 {
            let mut moves: Vec<(Key, isize)> = vec![
                (Key::ArrowDown, 1),
                (Key::ArrowUp, -1),
                (Key::PageDown, 20),
                (Key::PageUp, -20),
            ];
            if list {
                moves.push((Key::Home, isize::MIN / 2));
                moves.push((Key::End, isize::MAX / 2));
            }
            for (k, d) in moves {
                let m = if hit(SHIFT, k) {
                    SHIFT
                } else if hit(PLAIN, k) {
                    PLAIN
                } else {
                    continue;
                };
                let from = if !self.sel.is_empty() {
                    self.cursor as isize
                } else if d > 0 {
                    -1
                } else {
                    0
                };
                let to = from.saturating_add(d).clamp(0, n as isize - 1) as usize;
                self.select_row(to, m);
                self.reveal = true;
                self.list_focus = true;
            }
        }
    }

    fn exit(&mut self, ctx: &egui::Context) {
        tray::EXIT.store(true, SeqCst);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The search box, what was found, and the status bar.
    fn search_page(&mut self, ui: &mut egui::Ui, beside: bool) {
        let frame = |left, right, top, bottom| {
            egui::Frame::new().inner_margin(egui::Margin {
                left,
                right,
                top,
                bottom,
            })
        };
        egui::Panel::top("search")
            .frame(frame(12, 12, 12, 8))
            .show_separator_line(false)
            .show(ui, |ui| self.search_row(ui, beside));
        if self.s.status_bar {
            egui::Panel::bottom("status")
                .frame(frame(20, 20, 4, 8))
                .show_separator_line(false)
                .show(ui, |ui| self.status(ui));
        }
        if self.s.preview {
            let item = self.single();
            let mut p = self
                .preview
                .take()
                .unwrap_or_else(|| Preview::new(ui.ctx().clone()));
            let r = egui::Panel::right("preview")
                .frame(frame(16, 16, 10, 8))
                .show_separator_line(false)
                .default_size(300.0)
                .size_range(160.0..=900.0)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    p.show(ui, item);
                })
                .response
                .rect;
            let line = theme::pal(ui).line;
            ui.painter().vline(r.left(), r.y_range(), (1.0, line));
            self.preview = Some(p);
        }
        egui::CentralPanel::default()
            .frame(frame(6, 2, 0, if self.s.status_bar { 0 } else { 8 }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.hint(ui);
                self.table(ui);
            });
    }

    fn is_glass(&self) -> bool {
        self.glass.is_some_and(|g| g.1) || self.shot.is_some()
    }

    /// The window's own colour, its edge and its title bar.
    fn window(&mut self, ui: &mut egui::Ui) {
        let p = theme::pal(ui);
        let all = ui.ctx().content_rect();
        let base = if self.is_glass() {
            let a = ui::opacity(tint(p.dark), self.s.clear);
            theme::alpha(p.base, (a * 255.0) as u8)
        } else {
            p.base
        };
        if self.shot.is_some() {
            theme::wallpaper(ui, all);
        }
        ui.painter().rect_filled(all, 0.0, base);
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let round = titlebar::round() && !maximized && !self.full_screen && self.shot.is_none();
        theme::glow(ui, all, if round { theme::ROUND } else { 0 });
        if self.full_screen {
            return;
        }
        let mut close = false;
        egui::Panel::top("title")
            .frame(egui::Frame::NONE)
            .exact_size(theme::TITLE)
            .show_separator_line(false)
            .show(ui, |ui| {
                close = theme::title_bar(ui, ui.max_rect(), self.logo.id());
            });
        theme::resize_edges(ui, all);
        if close {
            ui.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// The panel a page is on, beside a list or alone.
    fn paper(&self, ui: &egui::Ui, beside: bool) -> egui::Frame {
        theme::panel(ui).outer_margin(egui::Margin {
            left: if beside { 4 } else { 12 },
            right: 12,
            top: if self.full_screen { 12 } else { 0 },
            bottom: 12,
        })
    }

    /// Kinds of files, bookmarks and the other pages. False when there is no room for them.
    fn side(&mut self, ui: &mut egui::Ui) -> bool {
        let room = ui.available_width();
        if !self.s.side_list || room < theme::SIDE_LEAST {
            return false;
        }
        let narrow = theme::side_narrow(self.s.side_narrow, room);
        let copies = matches!(self.dialog, Some(Dialog::Duplicates));
        let space = matches!(self.dialog, Some(Dialog::Space));
        let searching = !copies && !space;
        theme::side_panel("side", narrow).show(ui, |ui| {
            if self.duplicates.confirm {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.y = 2.0;
            theme::side_button(ui, &mut self.s.side_narrow, room);
            egui::Panel::bottom("other pages")
                .frame(egui::Frame::NONE)
                .show_separator_line(false)
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    if theme::nav(ui, ui::symbol::COPIES, "Duplicates", None, copies).clicked() {
                        self.dialog = Some(Dialog::Duplicates);
                    }
                    if theme::nav(ui, ui::symbol::SPACE, "Space", None, space).clicked() {
                        self.dialog = Some(Dialog::Space);
                    }
                    if theme::nav(ui, ui::symbol::SETTINGS, "Settings", None, false).clicked() {
                        self.open_options(Tab::General);
                    }
                });
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| self.kinds(ui, searching));
        });
        true
    }

    fn kinds(&mut self, ui: &mut egui::Ui, searching: bool) {
        use ui::symbol as s;
        const ICONS: [&str; FILTERS.len()] = [
            s::ALL,
            s::AUDIO,
            s::PACKAGE,
            s::DOCUMENT,
            s::PROGRAM,
            s::FOLDER,
            s::PICTURE,
            s::VIDEO,
        ];
        theme::nav_heading(ui, "Categories");
        for (k, f) in FILTERS.iter().enumerate() {
            let on = searching && self.s.filter == k;
            let n = on.then(|| shell::thousands(self.count() as u64));
            if theme::nav(ui, ICONS[k], f.0, n, on).clicked() {
                self.s.filter = k;
                self.dialog = None;
                self.focus_search = true;
            }
        }
        ui.add_space(8.0);
        theme::nav_heading(ui, "Bookmarks");
        let mut pick = None;
        for (k, b) in self.s.bookmarks.iter().enumerate() {
            ui.push_id(k, |ui| {
                // Its first letter tells it from the others where there is no room for its name.
                let first: String = b
                    .name
                    .chars()
                    .take(1)
                    .flat_map(char::to_uppercase)
                    .collect();
                let icon = if theme::no_words(ui) {
                    &first
                } else {
                    s::BOOKMARK
                };
                let on = searching && b.text == self.text && b.filter == self.s.filter;
                if theme::nav(ui, icon, &b.name, None, on).clicked() {
                    pick = Some(b.clone());
                }
            });
        }
        if let Some(b) = pick {
            self.recall(b);
            self.dialog = None;
        }
        if theme::nav(ui, s::ADD, "Add this search", None, false)
            .on_hover_text("Ctrl+D")
            .clicked()
        {
            self.dialog = Some(Dialog::Bookmark {
                name: self.text.clone(),
            });
        }
    }

    /// The end of every frame.
    fn finish(&mut self, ctx: &egui::Context) {
        if !self.full_screen
            && let Some(r) = ctx.input(|i| i.viewport().inner_rect)
        {
            let z = self.s.zoom;
            if r.width() > 100.0 && r.height() > 100.0 {
                self.s.window = Some([(r.width() * z).round(), (r.height() * z).round()]);
            }
        }
        if self.s != self.saved && self.saved_at.elapsed() > Duration::from_secs(2) {
            self.save();
        }
        self.shoot(ctx);
    }

    /// Someone changed the settings file.
    fn reload(&mut self) {
        match Settings::reload() {
            Ok(mut s) => {
                let before = self.s.clone();
                // Each window keeps its own size.
                s.window = before.window;
                self.take(s);
                self.quick_told = false;
                self.moved(&before);
                self.saved = self.s.clone();
            }
            Err(e) => {
                self.notice = Some((
                    format!("The settings file can't be read: {e}"),
                    Instant::now(),
                ))
            }
        }
    }

    fn toggle_top(&mut self, ctx: &egui::Context) {
        self.on_top = !self.on_top;
        let level = if self.on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
    }

    fn toggle_full(&mut self, ctx: &egui::Context) {
        self.full_screen = !self.full_screen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.full_screen));
    }

    fn open_options(&mut self, tab: Tab) {
        self.dialog = Some(Dialog::Options(options::Page::new(tab, &self.s)));
    }

    fn elevate(&mut self, ctx: &egui::Context) {
        self.save();
        if shell::restart_elevated(&self.text) {
            self.exit(ctx);
        } else {
            self.say("Administrator rights weren't given; nothing changed");
        }
    }

    fn save(&mut self) {
        if !self.transient {
            self.s.save();
        }
        self.saved = self.s.clone();
        self.saved_at = Instant::now();
    }

    fn shoot(&mut self, ctx: &egui::Context) {
        let Some(file) = self.shot.clone() else {
            return;
        };
        self.frames += 1;
        ctx.request_repaint();
        if self.shot_done.load(SeqCst) {
            self.exit(ctx);
            return;
        }
        let ready = !self.e.status.lock().indexing
            && self
                .res
                .as_ref()
                .is_some_and(|r| !r.ids.is_empty() || !self.text.is_empty());
        let late = self.start.elapsed() > Duration::from_secs(20);
        if !self.shot_sent && self.frames >= 120 && (ready || late) {
            self.shot_sent = true;
            let done = self.shot_done.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    if let Some(d) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
                        let _ = std::fs::create_dir_all(d);
                    }
                    if let Ok(f) = std::fs::File::create(&file) {
                        let mut e = png::Encoder::new(
                            std::io::BufWriter::new(f),
                            img.resolution()[0] as u32,
                            img.resolution()[1] as u32,
                        );
                        e.set_color(png::ColorType::Rgba);
                        e.set_depth(png::BitDepth::Eight);
                        let px: Vec<u8> = img
                            .pixels()
                            .iter()
                            .flat_map(|p| [p.r(), p.g(), p.b(), 255])
                            .collect();
                        if let Ok(mut w) = e.write_header() {
                            let _ = w.write_image_data(&px);
                        }
                    }
                    done.store(true, SeqCst);
                }),
            ));
        }
        if self.start.elapsed() > Duration::from_secs(40) {
            std::process::exit(1);
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if raw.viewport_id == egui::ViewportId::ROOT && std::mem::take(&mut self.dragged) {
            raw.events.push(egui::Event::PointerButton {
                pos: egui::pos2(-1.0, -1.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            });
            raw.events.push(egui::Event::PointerGone);
        }
        if self.shot.is_some() {
            // Whoever is at the PC meanwhile isn't part of the picture.
            raw.events.clear();
        }
        let Some(t) = &mut self.typist else {
            return;
        };
        // The main window is only ready once it was asked for.
        let shown = raw.viewport_id != egui::ViewportId::ROOT || tray::WANTED.load(SeqCst);
        if let Some(c) = t.next(raw.focused && shown, Instant::now()) {
            raw.events.push(egui::Event::Text(c.to_string()));
        }
        if t.done() {
            self.typist = None;
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        if self.popup.is_some() {
            return [0.0; 4]; // seen only behind the quick search
        }
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested())
            && self.s.tray
            && !self.transient
            && !tray::EXIT.load(SeqCst)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.save();
            tray::hide();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let want_glass = if self.s.clear > 0 {
            self.s.glass
        } else {
            Glass::Off
        };
        if self.popup.is_some() && self.glass.is_none_or(|g| g.0 != want_glass) {
            self.glass = Some((want_glass, titlebar::glass(want_glass.backdrop())));
        }
        titlebar::tidy();
        if theme::choose(&self.s.accent) {
            theme::styles(&ctx);
        }
        self.window(ui);
        options::tell_glance(&self.s);
        if let Some(p) = self.posing.clone() {
            // A picture lists nothing from the PC it is taken on.
            popup::APPS.store(false, SeqCst);
            ctx.set_theme(preference(self.s.theme));
            p.show(ui);
            self.receive();
            self.ask();
            self.finish(&ctx);
            return;
        }
        if EDITED.swap(false, SeqCst) {
            self.reload();
        }
        if let Some(p) = &self.popup {
            p.keep(&ctx);
        }
        if !tray::is_hidden() {
            self.e.shown();
        }
        if std::mem::take(&mut self.background) {
            let (h, c) = (self.hwnd, ctx.clone());
            // The first frame has to be drawn before the window may be hidden.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1500));
                if !tray::WANTED.load(SeqCst) {
                    tray::hide();
                }
                tray::cloak(h, false);
                c.request_repaint();
            });
        }
        if let Some(t) = popup::PENDING.lock().take() {
            self.text = t;
            self.s.filter = 0;
        }
        if tray::QUICK_TAKEN.load(SeqCst) && !std::mem::replace(&mut self.quick_told, true) {
            self.notice = Some((
                "Another program already uses the keys for Glance; choose others in Settings"
                    .into(),
                Instant::now(),
            ));
        }
        if let Some(f) = update::FOUND.lock().take()
            && f.from == self.s.update_from
        {
            if f.news != update::News::Unknown {
                self.s.update_checked = update::now();
            }
            self.looking = match f.news {
                update::News::Latest => Looking::Latest,
                update::News::Unknown if f.asked => Looking::Failed,
                _ => Looking::No,
            };
            self.news = match f.news {
                update::News::Newer(v) => Some(v),
                _ => None,
            };
        }
        ctx.set_theme(preference(self.s.theme));
        titlebar::set(ui.visuals().dark_mode, self.s.theme != Theme::System);
        if (ctx.zoom_factor() - self.s.zoom).abs() > 0.001 {
            ctx.set_zoom_factor(self.s.zoom);
        }
        if tray::SHOWN.swap(false, SeqCst) {
            self.focus_search = true;
            self.select_text = true;
        }
        if self.east_asian == Some(true) {
            // Only once, when such a name first comes into view.
            self.east_asian = Some(false);
            ui::fonts(&ctx, true);
        }
        self.icons.receive(&ctx);
        self.receive();
        self.keys(&ctx);
        if self.options(ui) || self.duplicates(ui) || self.space(ui) {
            self.finish(&ctx);
            return;
        }
        let beside = self.side(ui);
        egui::CentralPanel::default()
            .frame(self.paper(ui, beside))
            .show(ui, |ui| self.search_page(ui, beside));
        self.dialogs(&ctx);
        self.ask();
        if std::mem::take(&mut self.drag_files) {
            let paths: Vec<String> = self.chosen(5000).into_iter().map(|p| p.0).collect();
            com::drag_out(self.hwnd, &paths);
            self.dragged = true;
            ctx.request_repaint();
        }
        self.finish(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save();
        tray::stop();
        self.e.quit();
    }
}
