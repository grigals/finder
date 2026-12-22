//! Glance, the quick search: a small glass window over everything else, with the best results: apps first, then files.
use crate::apps::{self, App};
use crate::engine::Engine;
use crate::icons::Icons;
use crate::index::{Index, fold};
use crate::query::{Opts, parse, same_contents};
use crate::search::{Cache, Order, SortKey, run};
use crate::theme::{body, pal};
use crate::titlebar::{CompositionData, SetWindowCompositionAttribute};
use crate::{shell, tray, ui as look};
use eframe::egui::{
    self, Align2, Color32, Context, FontFamily, FontId, Key, Modifiers, Rect, Sense,
    ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};
use parking_lot::{Condvar, Mutex};
use rayon::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::SeqCst};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const TITLE: &str = "Finder Glance";
const WIDTH: f32 = 640.0;
const HEAD: f32 = 60.0;
const ROW: f32 = 44.0;
/// How see-through the window is, as in the settings.
pub static CLEAR: AtomicU8 = AtomicU8::new(50);
/// How many to show.
pub static RESULTS: AtomicUsize = AtomicUsize::new(50);
/// How many of them to show before scrolling.
pub static ROWS: AtomicUsize = AtomicUsize::new(10);
/// Whether apps are listed too.
pub static APPS: AtomicBool = AtomicBool::new(true);

/// Set by tests in place of the real key.
#[cfg(test)]
static ALT_GR: AtomicBool = AtomicBool::new(false);

/// Whether the right Alt key, Alt Gr, is held. Windows hides it from the window's modifiers on layouts where it types
/// letters, such as Latvian, Polish or German.
fn alt_gr_down() -> bool {
    #[cfg(test)]
    if ALT_GR.load(SeqCst) {
        return true;
    }
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_RMENU};
    // SAFETY: GetKeyState only reads this thread's keyboard state.
    unsafe { GetKeyState(VK_RMENU as i32) < 0 }
}

/// What the quick search starts with, to check how it looks.
pub static FIRST: Mutex<Option<String>> = Mutex::new(None);

/// What the main window should search for, once it is shown.
pub static PENDING: Mutex<Option<String>> = Mutex::new(None);

pub fn id() -> ViewportId {
    ViewportId::from_hash_of("quick")
}

#[derive(Clone, Debug)]
struct Hit {
    /// Windows' name for it, if it is an app; `path` is then its program, if it is known.
    app: Option<String>,
    path: String,
    name: String,
    folder: String,
    ext: String,
    dir: bool,
}

#[derive(Default)]
struct Answer {
    text: String,
    hits: Vec<Hit>,
    total: usize,
    marks: Vec<Vec<u8>>,
}

struct Job {
    text: Mutex<(String, u64)>,
    cv: Condvar,
    cancel: Mutex<Arc<AtomicBool>>,
    answer: Mutex<Arc<Answer>>,
}

/// What can be done with a result.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    Open,
    Locate,
    Copy,
    CopyPath,
    Properties,
}

const MENU: [(Do, &str, &str, &str); 5] = [
    (Do::Open, look::symbol::OPEN_FILE, "Open", "Enter"),
    (
        Do::Locate,
        look::symbol::FOLDER_OPEN,
        "Open file location",
        "Ctrl+Enter",
    ),
    (Do::Copy, look::symbol::COPIES, "Copy", ""),
    (Do::CopyPath, look::symbol::LINK, "Copy full name", ""),
    (Do::Properties, look::symbol::PROPERTIES, "Properties", ""),
];

impl Do {
    fn fits(self, h: &Hit) -> bool {
        match self {
            Do::Open => true,
            Do::Copy => h.app.is_none(),
            _ => !h.path.is_empty(),
        }
    }

    fn act(self, h: &Hit) {
        let path = &h.path;
        match self {
            _ if !self.fits(h) => {}
            Do::Open => match &h.app {
                Some(id) => apps::start(id),
                None => shell::open(path),
            },
            Do::Locate => shell::open_in_folder(path),
            Do::Copy => shell::copy_files(std::slice::from_ref(path), false),
            Do::CopyPath => shell::copy_text(path),
            Do::Properties => shell::properties(path),
        }
    }
}

struct State {
    text: String,
    asked: String,
    cursor: usize,
    icons: Icons,
    focused: bool,
    height: f32,
    /// The first row on show, and the scroll bar's thumb while it is held.
    top: f64,
    drag: Option<(f32, f64)>,
    glass: Option<bool>,
    /// The colour the glass has.
    tint: Option<([u8; 3], u8)>,
}

/// Glance has colours of its own: what is behind the glass shows through.
struct Colours {
    dark: bool,
    strong: Color32,
    soft: Color32,
    edge: Color32,
}

impl Colours {
    fn new(dark: bool) -> Colours {
        let edge = if dark {
            Color32::from_white_alpha(40)
        } else {
            Color32::from_black_alpha(30)
        };
        let (strong, soft) = if dark {
            (Color32::WHITE, Color32::from_gray(190))
        } else {
            (Color32::from_gray(15), Color32::from_gray(55))
        };
        Colours {
            dark,
            strong,
            soft,
            edge,
        }
    }
}

/// Where a result is drawn.
struct Row {
    k: usize,
    rr: Rect,
    /// The part of the window the results are in.
    list: Rect,
    /// The mouse moved, so the row under it is picked out.
    live: bool,
}

impl State {
    /// Draws one result; what was asked of it, if anything.
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        h: &Hit,
        marks: &[Vec<u8>],
        at: Row,
        c: &Colours,
    ) -> Option<Do> {
        let Row { k, rr, list, live } = at;
        let mut act = None;
        let resp = ui.interact(
            rr.intersect(list),
            ui.scope_id().with(("hit", k)),
            Sense::click(),
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &h.name));
        if (resp.contains_pointer() && live) || resp.secondary_clicked() {
            self.cursor = k;
        }
        if resp.clicked() {
            let folder = ui.input(|i| i.modifiers.command);
            act = Some(if folder { Do::Locate } else { Do::Open });
        }
        resp.context_menu(|ui| {
            look::compact_menu(ui);
            for (what, icon, text, keys) in MENU.into_iter().filter(|m| m.0.fits(h)) {
                if look::menu_item(ui, icon, text, keys) {
                    act = Some(what);
                }
            }
        });
        // The button that shows where it is, on the row that is picked out.
        let place =
            Rect::from_center_size(pos2(rr.right() - 24.0, rr.center().y), vec2(32.0, 32.0));
        let picked = self.cursor == k;
        let locate = picked && Do::Locate.fits(h);
        let mut lit = false;
        if locate {
            let b = ui
                .interact(
                    place.intersect(list),
                    ui.scope_id().with(("place", k)),
                    Sense::click(),
                )
                .on_hover_text("Open file location (Ctrl+Enter)");
            b.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Open file location")
            });
            lit = b.hovered();
            if b.clicked() {
                act = Some(Do::Locate);
            }
        }
        let p = ui.painter().with_clip_rect(rr.intersect(list));
        if picked {
            p.rect_filled(
                rr,
                6.0,
                if c.dark {
                    Color32::from_white_alpha(28)
                } else {
                    Color32::from_black_alpha(18)
                },
            );
        }
        if let Some(t) = match &h.app {
            Some(id) => self
                .icons
                .get(&format!("{}{id}", apps::FOLDER), "exe", false),
            None => self.icons.get(&h.path, &h.ext, h.dir),
        } {
            let side = 24.0;
            let at =
                Rect::from_center_size(pos2(rr.left() + 24.0, rr.center().y), vec2(side, side));
            p.image(
                t.id(),
                at,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let mut end = rr.right() - 12.0;
        if locate {
            end = place.left() - 8.0;
            if lit {
                p.rect_filled(place, 8.0, c.edge);
            }
            let line = egui::Stroke::new(1.5, if lit { c.strong } else { c.soft });
            let mid = place.center();
            let outline = [
                (-8.0, 6.0),
                (-8.0, -6.0),
                (-2.5, -6.0),
                (-0.5, -3.5),
                (8.0, -3.5),
                (8.0, 6.0),
            ];
            let points = outline.map(|(x, y)| mid + vec2(x, y)).to_vec();
            p.add(egui::Shape::closed_line(points, line));
        }
        let x = rr.left() + 48.0;
        let mut job = egui::text::LayoutJob::default();
        let mut at = 0;
        let mut add = |t: &str, bold: bool| {
            let f = if bold {
                FontId::new(pal().size, FontFamily::Name("heavy".into()))
            } else {
                body(&pal(), 0.0)
            };
            job.append(t, 0.0, egui::TextFormat::simple(f, c.strong));
        };
        for (a, b) in look::highlight(&h.name, marks) {
            add(&h.name[at..a], false);
            add(&h.name[a..b], true);
            at = b;
        }
        add(&h.name[at..], false);
        job.wrap = egui::text::TextWrapping::truncate_at_width(end - x);
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        p.galley(pos2(x, rr.top() + 4.0), g, c.strong);
        let mut job = egui::text::LayoutJob::single_section(
            h.folder.clone(),
            egui::TextFormat::simple(body(&pal(), -2.0), c.soft),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(end - x);
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        p.galley(pos2(x, rr.top() + 24.0), g, c.soft);
        act
    }
}

/// The line below the results; true when all of them were asked for.
fn foot(ui: &mut egui::Ui, full: Rect, y: f32, total: usize, c: &Colours) -> bool {
    let note = match total {
        0 => "Nothing found".to_string(),
        t => format!("{} found", shell::thousands(t as u64)),
    };
    let f = body(&pal(), -2.0);
    ui.painter().text(
        pos2(full.left() + 20.0, y),
        Align2::LEFT_CENTER,
        note,
        f.clone(),
        c.soft,
    );
    let keys = "Enter open    Ctrl+Enter show in folder    Alt+Enter all results";
    let where_ = ui.painter().text(
        pos2(full.right() - 20.0, y),
        Align2::RIGHT_CENTER,
        keys,
        f,
        c.soft,
    );
    ui.interact(where_, ui.scope_id().with("more"), Sense::click())
        .clicked()
}

pub struct Popup {
    job: Arc<Job>,
    state: Mutex<State>,
}

impl Popup {
    pub fn new(e: Arc<Engine>, ctx: &Context) -> Arc<Popup> {
        let job = Arc::new(Job {
            text: Default::default(),
            cv: Condvar::new(),
            cancel: Default::default(),
            answer: Default::default(),
        });
        apps::refresh();
        let (j, c) = (job.clone(), ctx.clone());
        std::thread::spawn(move || j.work(&e, &c));
        let icons = Icons::new(ctx.clone(), id(), true);
        Arc::new(Popup {
            job,
            state: Mutex::new(State {
                text: String::new(),
                asked: String::new(),
                cursor: 0,
                icons,
                focused: false,
                height: HEAD,
                top: 0.0,
                drag: None,
                glass: None,
                tint: None,
            }),
        })
    }

    /// Keeps the window in existence, hidden; the hotkey shows it. Call in every frame of the main window.
    pub fn keep(self: &Arc<Self>, ctx: &Context) {
        let b = ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([WIDTH, HEAD])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_visible(false);
        let me = self.clone();
        ctx.show_viewport_deferred(id(), b, move |ui, _| me.show(ui));
    }

    pub fn show(&self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut g = self.state.lock();
        let s = &mut *g;
        s.icons.receive(&ctx);
        if tray::QUICK_SHOWN.swap(false, SeqCst) {
            // Opened: like new, whatever was searched for before.
            s.text = FIRST.lock().take().unwrap_or_default();
            s.cursor = 0;
            s.top = 0.0;
            s.focused = false;
            egui::Popup::close_all(&ctx);
            apps::refresh();
        }
        let dark = ui.visuals().dark_mode;
        let hwnd = tray::quick_window();
        // The window library puts its own style back now and then.
        if hwnd != 0
            && (s.glass.is_none()
                || unsafe { GetWindowLongPtrW(hwnd as _, GWL_STYLE) } & WS_SYSMENU as isize != 0)
        {
            s.glass = Some(glass(hwnd));
            s.tint = None;
        }
        if hwnd != 0 {
            tint(hwnd, dark);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            tray::hide_quick();
        }
        // Clicking anywhere else puts it away.
        match ctx.input(|i| i.viewport().focused) {
            Some(true) => s.focused = true,
            Some(false) if s.focused => {
                s.focused = false;
                tray::hide_quick();
            }
            _ => {}
        }

        let answer = self.job.answer.lock().clone();
        let current = answer.text == s.text.trim();
        // All that is drawn now goes by the text as it is here, so that it agrees with the window's height.
        let typed = !s.text.trim().is_empty();
        let shown = typed && !answer.text.is_empty();
        let n = answer.hits.len() * typed as usize;
        s.cursor = s.cursor.min(n.saturating_sub(1));
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        // An open menu takes the keys.
        let menu = egui::Popup::is_any_open(&ctx);
        if !menu && hit(Modifiers::NONE, Key::Escape) {
            if s.text.is_empty() {
                tray::hide_quick()
            } else {
                s.text.clear()
            }
        }
        // Never lower than the screen, where the window starts a quarter down.
        let room = match tray::QUICK_ROOM.load(SeqCst) {
            0 => f32::INFINITY,
            px => px as f32 / ctx.pixels_per_point() * 0.74,
        };
        let fit = ((room - HEAD - 36.0) / ROW).max(1.0) as usize;
        let rows = n.min(ROWS.load(SeqCst)).min(fit);
        let was = s.cursor;
        if n > 0 && !menu {
            if hit(Modifiers::NONE, Key::ArrowDown) {
                s.cursor = (s.cursor + 1) % n;
            }
            if hit(Modifiers::NONE, Key::ArrowUp) {
                s.cursor = (s.cursor + n - 1) % n;
            }
            if hit(Modifiers::NONE, Key::PageDown) {
                s.cursor = (s.cursor + rows.max(1)).min(n - 1);
            }
            if hit(Modifiers::NONE, Key::PageUp) {
                s.cursor = s.cursor.saturating_sub(rows.max(1));
            }
            if s.cursor != was {
                let c = s.cursor as f64;
                s.top = s.top.clamp((c + 1.0 - rows as f64).max(0.0), c);
            }
        }
        // Alt Gr counts as Ctrl and Alt together, or, on keyboard layouts that type letters with it, as no modifier at
        // all, so the key itself is asked.
        let all = !menu
            && (hit(Modifiers::ALT, Key::Enter)
                || hit(Modifiers::COMMAND | Modifiers::ALT, Key::Enter)
                || (alt_gr_down() && hit(Modifiers::NONE, Key::Enter)));
        let folder = !menu && hit(Modifiers::COMMAND, Key::Enter);
        // Not before the list belongs to what was typed.
        let open = !menu && hit(Modifiers::NONE, Key::Enter) && current;

        let want = HEAD
            + if shown {
                6.0 + rows as f32 * ROW + 30.0
            } else {
                0.0
            };
        if want != s.height {
            s.height = want;
            if hwnd == 0 {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(WIDTH, want)));
            } else {
                resize(hwnd, want * ctx.pixels_per_point());
            }
        }
        // What egui knows of the window is its size before this frame.
        let full = Rect::from_min_size(ui.max_rect().min, vec2(WIDTH, want));
        ui.set_clip_rect(full);
        // Dark needs more of its own colour, or bright things behind it turn it a muddy grey.
        let alpha = match (s.glass, dark) {
            (Some(true), true) => 0.84,
            (Some(true), false) => 0.65,
            _ => 0.98,
        };
        let alpha = match s.glass {
            Some(true) => look::opacity(alpha, CLEAR.load(SeqCst)),
            _ => alpha,
        };
        let alpha = (alpha * 255.0) as u8;
        let rgb = if dark { [28, 28, 32] } else { [250, 250, 252] };
        let c = Colours::new(dark);
        // The glass has the colour itself: when the window grows, Windows shows the new part before it is drawn.
        if s.glass == Some(true) && s.tint != Some((rgb, alpha)) {
            s.tint = acrylic(hwnd, rgb, alpha).then_some((rgb, alpha));
            if s.tint.is_none() {
                s.glass = Some(false);
            }
        }
        if s.glass != Some(true) {
            let [r, g, b] = rgb;
            let back = Color32::from_rgba_unmultiplied(r, g, b, alpha);
            ui.painter().rect_filled(full, 8.0, back);
        }
        ui.painter().rect_stroke(
            full.shrink(0.5),
            8.0,
            (1.0, c.edge),
            egui::StrokeKind::Inside,
        );

        let head = Rect::from_min_size(full.min, vec2(full.width(), HEAD));
        let lens = pos2(head.left() + 28.0, head.center().y - 2.0);
        ui.painter().circle_stroke(lens, 7.5, (2.0, c.soft));
        ui.painter().line_segment(
            [lens + vec2(5.5, 5.5), lens + vec2(11.0, 11.0)],
            (2.5, c.soft),
        );
        let field = Rect::from_min_max(head.min + vec2(52.0, 14.0), head.max - vec2(16.0, 14.0));
        let font = body(&pal(), 8.0);
        let hint = egui::RichText::new("Search files and folders")
            .font(font.clone())
            .color(c.soft);
        let edit = egui::TextEdit::singleline(&mut s.text)
            .font(font)
            .text_color(c.strong)
            .frame(egui::Frame::NONE)
            .hint_text(hint)
            .margin(egui::Margin::ZERO);
        let r = ui.put(
            field,
            edit.desired_width(field.width())
                .align(egui::Align2::LEFT_CENTER),
        );
        if !menu {
            r.request_focus();
        }

        let mut act: Option<(usize, Do)> = None;
        if n > 0 {
            ui.painter()
                .hline(full.x_range().shrink(12.0), head.bottom(), (1.0, c.edge));
        }
        let moved = ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let list = Rect::from_min_size(
            pos2(full.left(), head.bottom() + 6.0),
            vec2(full.width(), rows as f32 * ROW),
        );
        let over = n > rows;
        if over {
            if !menu {
                s.top -= (ctx.input(|i| i.smooth_scroll_delta().y) / ROW) as f64;
            }
            let r = Rect::from_min_max(
                pos2(full.right() - 12.0, list.top()),
                pos2(full.right() - 2.0, list.bottom()),
            );
            let (view, total) = (rows as f64, n as f64);
            look::bar(ui, "glance", r, true, &mut s.top, view, total, &mut s.drag);
        }
        s.top = s.top.clamp(0.0, (n - rows) as f64);
        let first = s.top as usize;
        for k in first..n.min(first + rows + 1) {
            let h = &answer.hits[k];
            let rr = Rect::from_min_size(
                pos2(
                    full.left() + 8.0,
                    list.top() + (k as f64 - s.top) as f32 * ROW,
                ),
                vec2(full.width() - if over { 24.0 } else { 16.0 }, ROW),
            );
            let there = Row {
                k,
                rr,
                list,
                live: moved && !menu,
            };
            if let Some(what) = s.row(ui, h, &answer.marks, there, &c) {
                act = Some((k, what));
            }
        }
        let mut more = false;
        if shown {
            more = foot(ui, full, list.bottom() + 14.0, answer.total, &c);
        }
        if open && n > 0 {
            act = Some((s.cursor, Do::Open));
        }
        if folder && n > 0 && current {
            act = Some((s.cursor, Do::Locate));
        }
        if let Some((k, what)) = act {
            what.act(&answer.hits[k]);
            tray::hide_quick();
        } else if all || more {
            *PENDING.lock() = Some(s.text.trim().to_string());
            tray::hide_quick();
            tray::show();
        }

        let t = s.text.trim().to_string();
        if t != s.asked {
            s.asked = t.clone();
            s.cursor = 0;
            s.top = 0.0;
            self.job.ask(t);
            ctx.request_repaint();
        }
    }
}

impl Job {
    fn ask(&self, text: String) {
        self.cancel.lock().store(true, SeqCst);
        let mut g = self.text.lock();
        g.0 = text;
        g.1 += 1;
        self.cv.notify_one();
    }

    fn work(&self, e: &Engine, ctx: &Context) {
        let mut done = 0;
        let mut cache = Cache::default();
        loop {
            let (text, cancel) = {
                let mut g = self.text.lock();
                while g.1 == done {
                    self.cv.wait(&mut g);
                }
                done = g.1;
                let mut c = self.cancel.lock();
                *c = Default::default();
                (g.0.clone(), c.clone())
            };
            let a = if text.is_empty() {
                Some(Answer::default())
            } else {
                best(&e.index.read(), &apps::list(), text, &mut cache, &cancel)
            };
            if let Some(a) = a {
                *self.answer.lock() = Arc::new(a);
                ctx.request_repaint_of(id());
            }
        }
    }
}

fn best(
    ix: &Index,
    apps: &[App],
    text: String,
    cache: &mut Cache,
    cancel: &AtomicBool,
) -> Option<Answer> {
    let mut q = parse(&text, Opts::default());
    let slow = text.to_lowercase().contains("content:") || same_contents(&q.root);
    if slow || q.error.is_some() {
        return Some(Answer {
            text,
            ..Default::default()
        });
    }
    let ids = run(
        ix,
        &mut q,
        Order {
            key: SortKey::Name,
            desc: false,
            folders_first: false,
        },
        cache,
        cancel,
    )?;
    let typed = fold(&text);
    let apps = if APPS.load(SeqCst) {
        apps::matching(apps, &text)
    } else {
        vec![]
    };
    let shown = RESULTS.load(SeqCst);
    // Some are dropped again below, as the same as an app.
    let keep = shown + 2 * apps.len();
    let marks = &q.marks;
    // The smallest is the best; equals stay in one order from search to search.
    let rank = |i: u32| score(ix, i, &typed, marks);
    let order = |a: &(i64, u32), b: &(i64, u32)| {
        a.0.cmp(&b.0).then_with(|| ix.by_name_then_folder(a.1, b.1))
    };
    let mut top: Vec<(i64, u32)> = ids
        .par_iter()
        .fold(Vec::new, |mut v: Vec<(i64, u32)>, &i| {
            v.push((rank(i), i));
            if v.len() > 1000 + 2 * keep {
                v.sort_unstable_by(order);
                v.truncate(keep);
            }
            v
        })
        .reduce(Vec::new, |mut a, b| {
            a.extend(b);
            a.sort_unstable_by(order);
            a.truncate(keep);
            a
        });
    top.sort_unstable_by(order);
    top.truncate(keep);
    let mut hits: Vec<Hit> = apps
        .iter()
        .map(|a| Hit {
            app: Some(a.id.clone()),
            path: a.target.clone(),
            name: a.name.clone(),
            folder: "App".into(),
            ext: String::new(),
            dir: false,
        })
        .collect();
    let files = top.iter().map(|&(_, i)| Hit {
        app: None,
        path: ix.full_path(i),
        name: if ix.name(i).is_empty() {
            ix.full_path(i)
        } else {
            ix.name(i).to_string()
        },
        folder: ix.folder(i),
        ext: String::from_utf8_lossy(ix.ext(i)).into_owned(),
        dir: ix.is_dir(i),
    });
    let same = |h: &Hit| {
        apps.iter().any(|a| {
            h.path.eq_ignore_ascii_case(&a.target)
                || h.name
                    .strip_suffix(".lnk")
                    .is_some_and(|n| n.eq_ignore_ascii_case(&a.name))
        })
    };
    let mut dropped = 0;
    let files: Vec<Hit> = files
        .filter(|h| {
            let s = same(h);
            dropped += s as usize;
            !s
        })
        .collect();
    hits.extend(files);
    hits.truncate(shown);
    Some(Answer {
        text,
        hits,
        total: ids.len() + apps.len() - dropped,
        marks: q.marks,
    })
}

/// How far an entry is from what someone most likely means; lower is better.
fn score(ix: &Index, i: u32, typed: &[u8], marks: &[Vec<u8>]) -> i64 {
    let word: &[u8] = marks.first().map_or(&[][..], |m| m.as_slice());
    let name = ix.fold(i);
    let stem = match name.len() - ix.ext(i).len() {
        n if !ix.is_dir(i) && n > 1 && n < name.len() => &name[..n - 1],
        _ => name,
    };
    let at_word = |w: &[u8]| {
        memchr::memmem::find_iter(name, w)
            .any(|k| k == 0 || (!name[k - 1].is_ascii_alphanumeric() && name[k - 1] < 0x80))
    };
    let multi = marks.len() > 1;
    let mut s = if name == typed || stem == typed {
        0
    } else if multi && !typed.is_empty() && memchr::memmem::find(name, typed).is_some() {
        // The words together, as typed, beat the same words scattered about.
        if name.starts_with(typed) { 400 } else { 600 }
    } else if !word.is_empty() && name.starts_with(word) {
        1000
    } else if !marks.is_empty() && marks.iter().all(|m| at_word(m)) {
        2000
    } else if !marks.is_empty() && marks.iter().any(|m| at_word(m)) {
        2500
    } else {
        3000
    };
    // What people open comes before what programs keep for themselves.
    s += match ix.ext(i) {
        b"lnk" | b"exe" => 0,
        _ if ix.is_dir(i) => 50,
        b"pdf" | b"docx" | b"xlsx" | b"pptx" | b"txt" | b"jpg" | b"png" | b"mp4" | b"mp3" => 60,
        b"dll" | b"sys" | b"mui" | b"manifest" | b"cat" | b"pf" | b"etl" | b"log" | b"tmp"
        | b"mum" => 400,
        _ => 150,
    };
    if ix.attr[i as usize] & 6 != 0 {
        s += 1500; // hidden or system
    }
    let (mut c, mut depth) = (ix.parent[i as usize], 0);
    while c != crate::index::NONE && depth < 100 {
        let f = ix.fold(c);
        if matches!(
            f,
            b"windows" | b"$recycle.bin" | b"node_modules" | b"winsxs"
        ) {
            s += 1200;
        } else if f.starts_with(b".") {
            s += 900; // folders that programs hide this way
        } else if f.starts_with(b"program files") && !matches!(ix.ext(i), b"exe" | b"lnk") {
            s += 400;
        } else if matches!(f, b"programdata" | b"appdata") && ix.ext(i) != b"lnk" {
            s += 500;
        }
        depth += 1;
        c = ix.parent[c as usize];
    }
    let days = chrono::Utc::now()
        .timestamp()
        .saturating_sub(ix.mtime[i as usize] as i64)
        / 86_400;
    s + depth * 12 + (name.len() as i64).min(200) + if days < 30 { 0 } else { 60 }
}

/// Makes the window this many pixels high, right before a frame of that height is shown. Any later, and Windows would
/// squeeze the old frame into the new size meanwhile.
fn resize(hwnd: isize, height: f32) {
    let h = hwnd as _;
    let (mut outer, mut inner) = (RECT::default(), RECT::default());
    unsafe {
        if GetWindowRect(h, &mut outer) == 0 || GetClientRect(h, &mut inner) == 0 {
            return;
        }
        let frame = (outer.bottom - outer.top) - (inner.bottom - inner.top);
        // From here there is a whole refresh of the screen to draw in.
        DwmFlush();
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            0,
            0,
            outer.right - outer.left,
            height.round() as i32 + frame,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Asks Windows to blur what is behind the window; false where it can't.
fn glass(hwnd: isize) -> bool {
    let set = |a: DWMWINDOWATTRIBUTE, v: i32| unsafe {
        DwmSetWindowAttribute(hwnd as _, a as _, (&raw const v).cast(), 4) >= 0
    };
    set(DWMWA_WINDOW_CORNER_PREFERENCE, 2);
    // Otherwise the title bar's buttons would show through the glass.
    let style = unsafe { GetWindowLongPtrW(hwnd as _, GWL_STYLE) };
    let bare = style
        & !((WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME) as isize);
    unsafe { SetWindowLongPtrW(hwnd as _, GWL_STYLE, bare | WS_POPUP as isize) };
    let m = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    unsafe { DwmExtendFrameIntoClientArea(hwnd as _, &m) >= 0 }
}

/// Puts a blur of this colour behind the window.
fn acrylic(hwnd: isize, rgb: [u8; 3], alpha: u8) -> bool {
    // The documented backdrop turns solid on a window without a title bar, so this is the older acrylic blur:
    // state 4, no flags, the colour. It isn't blurred at all without any colour.
    let mut accent = [4u32, 0, gradient(rgb, alpha), 0];
    let mut data = CompositionData {
        attribute: 19,
        data: accent.as_mut_ptr().cast(),
        size: size_of_val(&accent),
    };
    unsafe { SetWindowCompositionAttribute(hwnd as _, &mut data) != 0 }
}

/// Alpha, blue, green and red, highest byte first.
fn gradient([r, g, b]: [u8; 3], alpha: u8) -> u32 {
    u32::from_le_bytes([r, g, b, alpha.max(1)])
}

fn tint(hwnd: isize, dark: bool) {
    static LAST: Mutex<Option<bool>> = Mutex::new(None);
    let mut l = LAST.lock();
    if *l != Some(dark) {
        *l = Some(dark);
        let v = dark as i32;
        unsafe {
            DwmSetWindowAttribute(
                hwnd as _,
                DWMWA_USE_IMMERSIVE_DARK_MODE as _,
                (&raw const v).cast(),
                4,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{ATTR_DIR, Chunk, Meta, NONE};

    fn names_path(a: &Answer, name: &str) -> String {
        a.hits.iter().find(|h| h.name == name).unwrap().path.clone()
    }

    fn popup(ctx: &Context, answer: Answer) -> Popup {
        Popup {
            job: Arc::new(Job {
                text: Default::default(),
                cv: Condvar::new(),
                cancel: Default::default(),
                answer: Mutex::new(Arc::new(answer)),
            }),
            state: Mutex::new(State {
                text: "report".into(),
                asked: "report".into(),
                cursor: 0,
                icons: Icons::new(ctx.clone(), id(), true),
                focused: false,
                height: HEAD,
                top: 0.0,
                drag: None,
                glass: None,
                tint: None,
            }),
        }
    }

    #[test]
    fn the_glass_is_never_without_colour() {
        assert_eq!(gradient([0x11, 0x22, 0x33], 0x44), 0x4433_2211);
        assert_eq!(gradient([0, 0, 0], 0), 0x0100_0000);
    }

    #[test]
    fn scrolls_through_many_results() {
        let ctx = Context::default();
        look::fonts(&ctx, false);
        let hit = |k| Hit {
            app: None,
            path: format!(r"C:\docs\report {k}.txt"),
            name: format!("report {k}.txt"),
            folder: r"C:\docs".into(),
            ext: "txt".into(),
            dir: false,
        };
        let answer = Answer {
            text: "report".into(),
            hits: (0..5000).map(hit).collect(),
            total: 5000,
            marks: vec![],
        };
        let popup = popup(&ctx, answer);
        let press = |key| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(WIDTH, 600.0))),
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| popup.show(ui))
                .textures_delta
                .clear();
            let s = popup.state.lock();
            (s.cursor, s.top)
        };
        assert_eq!(press(Key::ArrowDown), (1, 0.0));
        assert_eq!(press(Key::PageDown), (11, 2.0));
        assert_eq!(press(Key::ArrowUp), (10, 2.0));
        assert_eq!(press(Key::PageUp), (0, 0.0));
        assert_eq!(press(Key::ArrowUp), (4999, 4990.0));
        assert_eq!(popup.state.lock().height, HEAD + 6.0 + 10.0 * ROW + 30.0);
    }

    /// Escape closes the menu of a result, not what was typed.
    #[test]
    fn right_click_opens_a_menu() {
        let ctx = Context::default();
        look::fonts(&ctx, false);
        let hit = Hit {
            app: None,
            path: r"C:\docs\report.txt".into(),
            name: "report.txt".into(),
            folder: r"C:\docs".into(),
            ext: "txt".into(),
            dir: false,
        };
        let answer = Answer {
            text: "report".into(),
            hits: vec![hit],
            total: 1,
            marks: vec![],
        };
        let popup = popup(&ctx, answer);
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(WIDTH, 300.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| popup.show(ui));
            out.textures_delta.clear();
        };
        let pos = pos2(200.0, HEAD + 20.0);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(pos)]);
        frame(vec![button(true)]);
        frame(vec![button(false)]);
        frame(vec![]);
        assert!(egui::Popup::is_any_open(&ctx));
        frame(vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        frame(vec![]);
        assert!(!egui::Popup::is_any_open(&ctx));
        assert_eq!(popup.state.lock().text, "report");

        // Alt Gr and Enter shows all results, like Alt and Enter.
        let alt_gr = Modifiers {
            alt: true,
            ctrl: true,
            command: true,
            ..Default::default()
        };
        for modifiers in [Modifiers::ALT, alt_gr] {
            *PENDING.lock() = None;
            frame(vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
            assert_eq!(PENDING.lock().take().as_deref(), Some("report"));
        }
        // On layouts that type letters with Alt Gr, Enter comes with no modifiers and only the key's state tells.
        ALT_GR.store(true, SeqCst);
        *PENDING.lock() = None;
        frame(vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        ALT_GR.store(false, SeqCst);
        assert_eq!(PENDING.lock().take().as_deref(), Some("report"));
    }

    #[test]
    fn equal_names_keep_one_order() {
        let folders = |order: [&str; 3]| {
            let mut c = Chunk::default();
            let dir = Meta {
                attr: ATTR_DIR,
                ..Default::default()
            };
            c.push("C:", NONE, 0, dir);
            for (k, name) in order.into_iter().enumerate() {
                c.push(name, 0, k as u32 + 1, dir);
                c.push("note.txt", k as u32 + 1, NONE, Meta::default());
            }
            let a = best(
                &Index::build(vec![c]),
                &[],
                "note".into(),
                &mut Cache::default(),
                &AtomicBool::new(false),
            )
            .unwrap();
            a.hits.into_iter().map(|h| h.folder).collect::<Vec<_>>()
        };
        let sorted = ["C:\\aa", "C:\\bb", "C:\\cc"];
        assert_eq!(folders(["aa", "bb", "cc"]), sorted);
        assert_eq!(folders(["cc", "aa", "bb"]), sorted);
    }

    #[test]
    fn the_likeliest_come_first() {
        let mut c = Chunk::default();
        let dir = Meta {
            attr: ATTR_DIR,
            ..Default::default()
        };
        c.push("C:", NONE, 0, dir);
        c.push("Windows", 0, 1, dir);
        c.push("Users", 0, 2, dir);
        for (n, p) in [
            ("report.dll", 1),
            ("my report.docx", 2),
            ("Report.docx", 2),
            ("reporting tools.txt", 2),
            ("airreport.txt", 2),
        ] {
            c.push(n, p, NONE, Meta::default());
        }
        for k in 0..30 {
            c.push(&format!("unreportable {k}.bin"), 2, NONE, Meta::default());
        }
        let ix = Index::build(vec![c]);
        let a = best(
            &ix,
            &[],
            "report".into(),
            &mut Cache::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let names: Vec<_> = a.hits.iter().map(|h| &h.name[..]).collect();
        assert_eq!((names.len(), a.total), (35, 35));
        assert_eq!(
            names[..5],
            [
                "Report.docx",
                "reporting tools.txt",
                "report.dll",
                "my report.docx",
                "airreport.txt"
            ]
        );
        // An app comes first, and the file it stands for isn't shown again.
        let app = App {
            name: "Report Maker".into(),
            id: "Maker!App".into(),
            target: names_path(&a, "report.dll"),
        };
        let b = best(
            &ix,
            &[app],
            "report".into(),
            &mut Cache::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(b.hits[0].app.as_deref(), Some("Maker!App"));
        assert_eq!((b.hits.len(), b.total), (35, 35));
        assert!(b.hits.iter().all(|h| h.name != "report.dll"));
        assert!(
            best(
                &ix,
                &[],
                "content:x".into(),
                &mut Cache::default(),
                &AtomicBool::new(false)
            )
            .unwrap()
            .hits
            .is_empty()
        );
    }
}
