//! Pieces of the window that don't depend on its state: fonts, colours, scroll bars, help text, exports.
use crate::index::{Index, fold_char};
use crate::shell;
use eframe::egui::{self, Color32, FontFamily, FontId, Pos2, Rect, Sense, pos2, vec2};
use std::sync::Arc;

pub fn new_window() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--new").spawn();
    }
}

pub fn table_text(ui: &mut egui::Ui, id: &str, rows: &[(&str, &str)]) {
    egui::Grid::new(id)
        .num_columns(2)
        .striped(true)
        .spacing([24.0, 4.0])
        .show(ui, |ui| {
            for (a, b) in rows {
                ui.monospace(*a);
                ui.label(*b);
                ui.end_row();
            }
        });
}

/// How much of a surface's own colour is left on glass: `usual` at 50, all of it at 0, little at 100.
pub fn opacity(usual: f32, clear: u8) -> f32 {
    let t = clear.min(100) as f32 / 50.0;
    if t <= 1.0 {
        1.0 - (1.0 - usual) * t
    } else {
        usual * (1.0 - 0.7 * (t - 1.0))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn bar(
    ui: &mut egui::Ui,
    id: &str,
    r: Rect,
    vertical: bool,
    pos: &mut f64,
    view: f64,
    total: f64,
    drag: &mut Option<(f32, f64)>,
) {
    let dark = ui.visuals().dark_mode;
    if total <= view || total <= 0.0 {
        return;
    }
    let len = if vertical { r.height() } else { r.width() };
    let start = if vertical { r.top() } else { r.left() };
    let thumb = ((view / total) as f32 * len).clamp(28.0f32.min(len), len);
    let room = (len - thumb).max(1.0);
    let max = (total - view.floor()).max(1.0);
    let at = start + (*pos / max).clamp(0.0, 1.0) as f32 * room;
    let resp = ui.interact(r, ui.scope_id().with(("bar", id)), Sense::click_and_drag());
    let along = |p: Pos2| if vertical { p.y } else { p.x };
    if resp.is_pointer_button_down_on()
        && drag.is_none()
        && let Some(p) = resp.interact_pointer_pos().map(along)
    {
        if p < at || p > at + thumb {
            // A click beside the thumb moves one page.
            *pos += if p < at { -view } else { view };
            *drag = Some((f32::NAN, 0.0));
        } else {
            *drag = Some((p, *pos));
        }
    }
    if resp.dragged()
        && let (Some((from, was)), Some(p)) = (*drag, resp.interact_pointer_pos().map(along))
        && !from.is_nan()
    {
        *pos = was + ((p - from) / room) as f64 * max;
    }
    if !ui.input(|i| i.pointer.any_down()) {
        *drag = None;
    }
    *pos = pos.clamp(0.0, max);
    let at = start + (*pos / max) as f32 * room;
    let tr = if vertical {
        Rect::from_min_size(pos2(r.center().x - 3.0, at), vec2(6.0, thumb))
    } else {
        Rect::from_min_size(pos2(at, r.center().y - 3.0), vec2(thumb, 6.0))
    };
    let c = match (dark, resp.hovered() || resp.dragged()) {
        (true, false) => 85,
        (true, true) => 120,
        (false, false) => 193,
        (false, true) => 150,
    };
    ui.painter().rect_filled(tr, 4.0, Color32::from_gray(c));
}

/// Byte ranges of `name` to show in bold.
pub fn highlight(name: &str, marks: &[Vec<u8>]) -> Vec<(usize, usize)> {
    if marks.is_empty() {
        return vec![];
    }
    let mut f = Vec::with_capacity(name.len());
    let mut from = Vec::with_capacity(name.len()); // folded byte -> original char range
    for (i, c) in name.char_indices() {
        fold_char(c, true, true, &mut f);
        from.resize(f.len(), (i, i + c.len_utf8()));
    }
    let mut hit: Vec<(usize, usize)> = vec![];
    for m in marks.iter().filter(|m| !m.is_empty()) {
        let mut at = 0;
        while let Some(k) = memchr::memmem::find(&f[at..], m) {
            hit.push((from[at + k].0, from[at + k + m.len() - 1].1));
            at += k + m.len();
        }
    }
    hit.sort();
    let mut out: Vec<(usize, usize)> = vec![];
    for (a, b) in hit {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

pub fn export_text(ix: &Index, ids: &[u32], kind: &str) -> String {
    let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let ft = |t: u32| (t as u64 + 11_644_473_600) * 10_000_000;
    let mut out = String::new();
    match kind {
        "txt" => ids.iter().for_each(|&i| {
            out.push_str(&ix.full_path(i));
            out.push_str("\r\n");
        }),
        "efu" => {
            out.push_str("Filename,Size,Date Modified,Date Created,Attributes\r\n");
            for &i in ids {
                let k = i as usize;
                let size = if ix.is_dir(i) {
                    String::new()
                } else {
                    ix.size[k].to_string()
                };
                out.push_str(&format!(
                    "{},{size},{},{},{}\r\n",
                    q(&ix.full_path(i)),
                    ft(ix.mtime[k]),
                    ft(ix.ctime[k]),
                    ix.attr[k] & 0xFFFF
                ));
            }
        }
        _ => {
            out.push_str("\u{FEFF}Name,Path,Size,Date Modified\r\n");
            for &i in ids {
                let k = i as usize;
                let size = if ix.is_dir(i) {
                    String::new()
                } else {
                    ix.size[k].to_string()
                };
                out.push_str(&format!(
                    "{},{},{size},{}\r\n",
                    q(ix.name(i)),
                    q(&ix.folder(i)),
                    q(&shell::date(ix.mtime[k]))
                ));
            }
        }
    }
    out
}

/// Windows' own interface font; `east_asian` adds the much larger fonts for those scripts.
const ICONS: &str = "icons";

/// Symbols from Windows' icon font.
pub mod symbol {
    pub const MENU: &str = "\u{e700}";
    pub const SEARCH: &str = "\u{e721}";
    pub const CLEAR: &str = "\u{e711}";
    pub const SETTINGS: &str = "\u{e713}";
    pub const PREVIEW: &str = "\u{e8a1}";
    pub const BACK: &str = "\u{e72b}";
    pub const COLOR: &str = "\u{e790}";
    pub const DRIVE: &str = "\u{eda2}";
    pub const HIDE: &str = "\u{ed1a}";
    pub const FILE: &str = "\u{e8a5}";
    pub const UP: &str = "\u{e70e}";
    pub const DOWN: &str = "\u{e70d}";
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICONS.into()))
}

pub fn accent(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(96, 205, 255)
    } else {
        Color32::from_rgb(0, 95, 184)
    }
}

/// Black on light and white on dark, as faint as asked for.
pub fn shade(ui: &egui::Ui, a: u8) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_white_alpha(a)
    } else {
        Color32::from_black_alpha(a)
    }
}

/// A flat button with a symbol.
pub fn icon_button(ui: &mut egui::Ui, icon: &str, tip: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    paint_button(ui, r, &resp, icon, tip, on);
    resp.on_hover_text(tip)
}

pub fn paint_button(
    ui: &egui::Ui,
    r: Rect,
    resp: &egui::Response,
    icon: &str,
    tip: &str,
    on: bool,
) {
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, tip));
    let a = match (
        resp.is_pointer_button_down_on(),
        resp.hovered() || resp.has_focus(),
    ) {
        (true, _) => 26,
        (_, true) => 16,
        _ if on => 12,
        _ => 0,
    };
    ui.painter().rect_filled(r, 6.0, shade(ui, a));
    let c = if on {
        accent(ui)
    } else {
        ui.visuals().text_color()
    };
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        icon_font(15.0),
        c,
    );
}

pub fn fonts(ctx: &egui::Context, east_asian: bool) {
    let mut f = egui::FontDefinitions::default();
    let dir = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()) + "\\Fonts\\";
    let mut fallback = f
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut extra = vec![("ui-symbols", "seguisym.ttf")];
    if east_asian {
        extra.extend([
            ("ui-cjk", "msyh.ttc"),
            ("ui-ja", "YuGothR.ttc"),
            ("ui-ko", "malgun.ttf"),
        ]);
    }
    for (n, file) in extra {
        if let Ok(b) = std::fs::read(format!("{dir}{file}")) {
            f.font_data
                .insert(n.into(), Arc::new(egui::FontData::from_owned(b)));
            fallback.push(n.into());
        }
    }
    for (n, file, fam) in [
        ("ui-bold", "segoeuib.ttf", FontFamily::Name("bold".into())),
        ("ui-plain", "segoeui.ttf", FontFamily::Proportional),
    ] {
        let mut list = fallback.clone();
        if let Ok(b) = std::fs::read(format!("{dir}{file}")) {
            f.font_data
                .insert(n.into(), Arc::new(egui::FontData::from_owned(b)));
            list.insert(0, n.into());
        }
        f.families.insert(fam, list);
    }
    // Windows' own symbols: the first is in Windows 11, the second in 10 too.
    let mut list = fallback;
    for (n, file) in [
        ("ui-icons", "SegoeIcons.ttf"),
        ("ui-icons-old", "segmdl2.ttf"),
    ] {
        if let Ok(b) = std::fs::read(format!("{dir}{file}")) {
            f.font_data
                .insert(n.into(), Arc::new(egui::FontData::from_owned(b)));
            list.insert(0, n.into());
            break;
        }
    }
    f.families.insert(FontFamily::Name(ICONS.into()), list);
    ctx.set_fonts(f);
}

pub fn styles(ctx: &egui::Context) {
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(6.0, 4.0);
        s.spacing.button_padding = vec2(10.0, 4.0);
        s.spacing.interact_size.y = 24.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        let v = &mut s.visuals;
        let round = egui::CornerRadius::same(5);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = round;
            w.expansion = 0.0;
        }
        v.menu_corner_radius = egui::CornerRadius::same(8);
        v.window_corner_radius = egui::CornerRadius::same(10);
        v.window_highlight_topmost = false;
        v.slider_trailing_fill = true;
        for (t, size) in [
            (egui::TextStyle::Body, 13.0),
            (egui::TextStyle::Button, 13.0),
            (egui::TextStyle::Small, 11.0),
            (egui::TextStyle::Heading, 18.0),
        ] {
            s.text_styles.insert(t, FontId::proportional(size));
        }
        s.animation_time = 0.05;
        s.interaction.selectable_labels = false;
    });
    ctx.style_mut_of(egui::Theme::Light, |s| {
        s.visuals.panel_fill = Color32::from_gray(243);
        s.visuals.override_text_color = Some(Color32::from_gray(20));
        s.visuals.weak_text_color = Some(Color32::from_gray(110));
        s.visuals.selection.bg_fill = Color32::from_rgb(179, 212, 240);
        s.visuals.text_edit_bg_color = Some(Color32::WHITE);
    });
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.visuals.panel_fill = Color32::from_gray(32);
        s.visuals.override_text_color = Some(Color32::from_gray(225));
        s.visuals.weak_text_color = Some(Color32::from_gray(145));
        s.visuals.selection.bg_fill = Color32::from_rgb(24, 84, 116);
        s.visuals.text_edit_bg_color = Some(Color32::from_gray(20));
    });
}

pub const SYNTAX: [(&str, &str); 37] = [
    ("abc 123", "Names containing both abc and 123"),
    ("abc|123", "Names containing abc or 123"),
    ("!abc", "Names without abc"),
    ("<a|b> c", "Grouping"),
    ("\"abc 123\"", "Exactly this text, spaces included"),
    ("*.txt   ab?d", "Wildcards: any text, any one character"),
    (
        "c:\\folder\\ abc",
        "Text with a backslash looks at the whole path",
    ),
    ("audio: doc: exe: pic: video: zip:", "Kinds of file"),
    ("file: folder:", "Only files, or only folders"),
    ("ext:jpg;png", "By extension"),
    (
        "size:>10mb",
        "By size; also size:1mb..5mb, size:empty, size:huge",
    ),
    (
        "dm:today",
        "Date modified; also yesterday, thisweek, lastmonth",
    ),
    ("dm:2024-05", "A year, month or day; ranges like 2023..2024"),
    (
        "dm:last2hours",
        "Recent changes, in minutes, hours, days or weeks",
    ),
    ("dc:thisyear", "Date created"),
    ("in:c:\\folder", "Anywhere inside a folder"),
    ("parent:c:\\folder", "Directly inside a folder"),
    ("child:abc.txt", "Folders that contain abc.txt"),
    ("childcount:>100", "Folders by number of items"),
    ("empty:", "Empty folders"),
    ("dupe:", "Names that occur more than once"),
    ("sizedupe:", "Files of the same size"),
    (
        "dupecontent:",
        "Files with the same contents (slow: reads the files)",
    ),
    ("len:>100", "By length of the name"),
    ("depth:2", "By number of folders above"),
    ("attrib:h", "By attribute: r h s d a c e ..."),
    ("root:", "Drives and indexed folders"),
    (
        "content:abc",
        "Files containing text (slow: reads the files)",
    ),
    ("count:100", "At most this many results"),
    ("case: nocase:", "Match upper and lower case, or not"),
    ("path: nopath:", "Look at the whole path, or not"),
    ("ww:", "Whole words"),
    ("wfn:", "The whole name"),
    ("startwith: endwith:", "How the name starts or ends"),
    ("diacritics:", "Tell é from e"),
    ("regex:^a.*z$", "Regular expression"),
    ("> >= < <= a..b a;b", "Work with size, dates and numbers"),
];

pub const KEYS: [(&str, &str); 20] = [
    ("F10", "Menu"),
    ("Enter", "Open"),
    ("Ctrl+Enter", "Open the folder it is in"),
    (
        "Up / Down / Page Up / Page Down",
        "Move through the results",
    ),
    ("Esc", "Clear the search"),
    ("Ctrl+F, F3, Alt+D", "Go to the search box"),
    ("Ctrl+C, Ctrl+X", "Copy or cut files"),
    ("Ctrl+Shift+C", "Copy full names"),
    ("F2, Del, Shift+Del", "Rename, delete, delete permanently"),
    ("Alt+Enter", "Properties"),
    ("Ctrl+A", "Select all"),
    (
        "Ctrl+I / B / U / M / R",
        "Case, whole word, path, diacritics, regex",
    ),
    ("Ctrl+1 ... Ctrl+7", "Sort by a column"),
    ("Ctrl+D", "Add a bookmark"),
    ("Ctrl+S", "Export results"),
    ("Ctrl+P", "Options"),
    ("Alt+P", "Preview"),
    ("Ctrl++, Ctrl+-, Ctrl+0", "Text size"),
    ("Ctrl+T, F11", "Always on top, full screen"),
    ("Ctrl+W, Ctrl+Q", "Close, exit"),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bold_parts() {
        assert_eq!(
            highlight("Café café.txt", &[b"cafe".to_vec()]),
            [(0, 5), (6, 11)]
        );
        assert_eq!(
            highlight("abcabc", &[b"bca".to_vec(), b"ab".to_vec()]),
            [(0, 5)]
        );
        assert!(highlight("x", &[]).is_empty());
    }
}
