//! Pieces of the window that don't depend on its state: fonts, colours, scroll bars, help text, exports.
pub use crate::fonts::{fonts, icon_font, symbol};
use crate::index::{Index, fold_char};
use crate::shell;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, pos2, vec2};

/// Makes a right-click menu as compact as Windows' own.
pub fn compact_menu(ui: &mut egui::Ui) {
    let s = ui.spacing_mut();
    s.item_spacing.y = 0.0;
    s.interact_size.y = 26.0;
    s.button_padding = vec2(8.0, 3.0);
    ui.set_min_width(220.0);
}

/// A menu entry with its symbol in a column of its own, or an empty column where `icon` is empty. True when clicked;
/// the menu then closes.
pub fn menu_item(ui: &mut egui::Ui, icon: &str, text: &str, key: &str) -> bool {
    let tint = if icon.is_empty() {
        Color32::TRANSPARENT
    } else {
        crate::theme::pal().dim
    };
    let glyph = egui::RichText::new(if icon.is_empty() { symbol::OPEN } else { icon })
        .font(icon_font(14.0))
        .color(tint);
    let clicked = ui
        .add(egui::Button::new((glyph, text)).shortcut_text(key))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A row of symbol buttons at the top of a right-click menu, as in Windows' own. The index of the one clicked.
pub fn menu_strip(ui: &mut egui::Ui, items: &[(&str, &str)]) -> Option<usize> {
    let mut hit = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (k, (icon, tip)) in items.iter().enumerate() {
            if icon_button(ui, icon, tip, false).clicked() {
                hit = Some(k);
            }
        }
    });
    if hit.is_some() {
        ui.close();
    }
    hit
}

/// Writes a picture of a window. An `opaque` one loses what shines through.
pub fn save_png(file: &std::path::Path, img: &egui::ColorImage, opaque: bool) {
    let Ok(f) = std::fs::File::create(file) else {
        return;
    };
    let [w, h] = img.resolution();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let px: Vec<u8> = img
        .pixels()
        .iter()
        .flat_map(|p| [p.r(), p.g(), p.b(), if opaque { 255 } else { p.a() }])
        .collect();
    if let Ok(mut w) = e.write_header() {
        let _ = w.write_image_data(&px);
    }
}

pub fn new_window() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--new").spawn();
    }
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

#[expect(
    clippy::too_many_arguments,
    reason = "a scroll bar is a place, a range and what is held"
)]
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
    let a = match (dark, resp.hovered() || resp.dragged()) {
        (true, false) => 50,
        (true, true) => 85,
        (false, false) => 55,
        (false, true) => 95,
    };
    ui.painter().rect_filled(tr, 4.0, shade(ui, a));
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

pub fn accent() -> Color32 {
    crate::theme::pal().accent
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
    let (r, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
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
    ui.painter().rect_filled(r, 8.0, shade(ui, a));
    let c = if on {
        accent()
    } else if resp.hovered() {
        ui.visuals().text_color()
    } else {
        crate::theme::pal().dim
    };
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        icon_font(15.0),
        c,
    );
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

pub const KEYS: [(&str, &str); 25] = [
    ("F10", "Menu"),
    ("Enter", "Open"),
    ("Ctrl+Enter", "Open the folder it is in"),
    (
        "Up / Down / Page Up / Page Down",
        "Move through the results",
    ),
    ("Esc", "Clear the search"),
    ("Ctrl+F / F3 / Alt+D", "Go to the search box"),
    ("Ctrl+C / Ctrl+X", "Copy or cut files"),
    ("Ctrl+Shift+C", "Copy full names"),
    ("F2 / Del / Shift+Del", "Rename, delete, delete permanently"),
    ("Alt+Enter", "Properties"),
    ("Ctrl+A / Ctrl+Shift+A", "Select all, invert the selection"),
    (
        "Ctrl+I / B / U / M / R",
        "Case, whole word, path, diacritics, regex",
    ),
    ("Ctrl+1 / … / Ctrl+7", "Sort by a column"),
    ("Ctrl+D", "Add a bookmark"),
    ("Ctrl+S", "Export results"),
    ("Ctrl+Comma / Ctrl+P", "Settings"),
    ("Ctrl+Shift+D", "Find duplicate files"),
    ("Ctrl+Shift+S", "Disk space: what takes up room"),
    ("Ctrl+N", "New window"),
    ("F1", "Shortcuts and search syntax"),
    ("F5", "Refresh"),
    ("Alt+P", "Preview"),
    ("Ctrl+Plus / Ctrl+Minus / Ctrl+0", "Text size"),
    ("Ctrl+T / F11", "Always on top, full screen"),
    ("Ctrl+W / Ctrl+Q", "Close, exit"),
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
