//! Shows what is in the selected file, beside the results.
use crate::journal::AWAY;
use crate::{com, query, shell};
use eframe::egui::{self, ColorImage, Context, TextureHandle, TextureOptions, vec2};
use parking_lot::Mutex;
use std::io::Read;
use std::os::windows::fs::MetadataExt;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

/// What is selected: path, size, date, whether it is a folder.
#[derive(Clone, PartialEq)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub modified: u32,
    pub dir: bool,
}

enum Content {
    Image(shell::Icon),
    Text(String),
    Nothing,
}

enum Shown {
    Loading,
    Image(TextureHandle),
    Text(String),
    Nothing,
}

pub struct Preview {
    item: Option<Item>,
    shown: Shown,
    tx: Sender<Item>,
    ready: Arc<Mutex<Option<(Item, Content)>>>,
}

const MOST_TEXT: u64 = 64 * 1024;
const SIDE: i32 = 512;

impl Preview {
    pub fn new(ctx: Context) -> Preview {
        let (tx, rx) = channel::<Item>();
        let ready: Arc<Mutex<Option<(Item, Content)>>> = Default::default();
        let out = ready.clone();
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
            while let Ok(mut item) = rx.recv() {
                // Only the newest selection matters.
                while let Ok(next) = rx.try_recv() {
                    item = next;
                }
                let c = load(&item);
                *out.lock() = Some((item, c));
                ctx.request_repaint();
            }
        });
        Preview {
            item: None,
            shown: Shown::Nothing,
            tx,
            ready,
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, item: Option<Item>) {
        if self.item != item {
            self.shown = if item.is_some() {
                Shown::Loading
            } else {
                Shown::Nothing
            };
            if let Some(i) = &item {
                let _ = self.tx.send(i.clone());
            }
            self.item = item;
        }
        if let Some((i, c)) = self.ready.lock().take()
            && self.item.as_ref() == Some(&i)
        {
            self.shown = match c {
                Content::Image(p) => Shown::Image(ui.ctx().load_texture(
                    "preview",
                    ColorImage::from_rgba_premultiplied([p.w, p.h], &p.rgba),
                    TextureOptions::LINEAR,
                )),
                Content::Text(t) => Shown::Text(t),
                Content::Nothing => Shown::Nothing,
            };
        }
        let Some(i) = &self.item else {
            ui.centered_and_justified(|ui| ui.weak("Select one file to see it here"));
            return;
        };
        let name = i
            .path
            .rsplit('\\')
            .find(|p| !p.is_empty())
            .unwrap_or(&i.path);
        ui.add(egui::Label::new(egui::RichText::new(name).strong()).wrap());
        let size = if i.dir {
            "Folder".to_string()
        } else {
            shell::big_size(i.size)
        };
        ui.weak(format!("{size}    {}", shell::date(i.modified)));
        ui.separator();
        match &self.shown {
            Shown::Loading => {
                ui.spinner();
            }
            Shown::Image(t) => {
                let (room, s) = (
                    ui.available_size(),
                    t.resolution_vec2() / ui.pixels_per_point(),
                );
                let k = (room.x / s.x).min(room.y / s.y).min(1.0).max(0.01);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Image::new(t).fit_to_exact_size(vec2(s.x * k, s.y * k)))
                });
            }
            Shown::Text(t) => {
                egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(t).monospace().size(12.0))
                            .extend()
                            .selectable(true),
                    );
                });
            }
            Shown::Nothing => {
                ui.weak("No preview");
            }
        }
    }
}

fn load(i: &Item) -> Content {
    if !i.dir
        && let Some(t) = text(&i.path)
    {
        return Content::Text(t);
    }
    // With administrator rights, unknown files are not handed to other programs' picture makers.
    if shell::elevated() {
        return Content::Nothing;
    }
    com::thumbnail(&i.path, SIDE).map_or(Content::Nothing, Content::Image)
}

/// The start of a text file; `None` for anything else.
fn text(path: &str) -> Option<String> {
    let ext = path
        .rsplit('\\')
        .next()?
        .rsplit_once('.')
        .map_or(String::new(), |e| e.1.to_lowercase());
    if ext == "pdf"
        || ext != "svg"
            && [query::PIC, query::VIDEO, query::AUDIO, query::ZIP]
                .iter()
                .any(|l| l.split(';').any(|e| e == ext))
    {
        return None;
    }
    let full = crate::walk::long_path(path);
    let m = std::fs::metadata(&full).ok()?;
    // Not devices or pipes, and nothing that would have to be downloaded.
    if !m.is_file() || m.file_attributes() & AWAY != 0 {
        return None;
    }
    let mut b = vec![];
    std::fs::File::open(&full)
        .ok()?
        .take(MOST_TEXT)
        .read_to_end(&mut b)
        .ok()?;
    decode(&b, m.len() > MOST_TEXT)
}

fn decode(b: &[u8], cut: bool) -> Option<String> {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(
            &b.as_chunks::<2>()
                .0
                .iter()
                .map(|c| f(*c))
                .collect::<Vec<_>>(),
        )
    };
    let mut t = match b {
        [] => return None,
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ if b.contains(&0) => return None,
        _ => match std::str::from_utf8(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)) {
            Ok(s) => s.to_string(),
            // The end may have cut a character in two.
            Err(e) if cut && e.error_len().is_none() => String::from_utf8_lossy(b).into_owned(),
            Err(_) => {
                // Older text in the Western code page: mostly plain characters.
                let odd = b.iter().filter(|c| **c >= 0x80 || **c < 9).count();
                if odd * 10 > b.len() {
                    return None;
                }
                b.iter().map(|c| *c as char).collect()
            }
        },
    };
    t = t.replace("\r\n", "\n").replace('\t', "    ");
    // Very long lines and lists would only slow the window down.
    let mut out: String = t
        .lines()
        .take(1000)
        .map(|l| l.chars().take(500).collect::<String>() + "\n")
        .collect();
    if cut {
        out.push_str("...");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_text() {
        assert_eq!(decode("a\r\né\t".as_bytes(), false).unwrap(), "a\né    \n");
        assert_eq!(decode(b"\xFF\xFEa\0b\0", false).unwrap(), "ab\n");
        assert_eq!(decode(b"\xFE\xFF\0a", false).unwrap(), "a\n");
        assert_eq!(
            decode(b"caf\xE9 in an old file", false).unwrap(),
            "café in an old file\n"
        );
        assert!(decode(b"MZ\0\x01", false).is_none());
        assert!(decode(&[0x90; 50], false).is_none());
        assert!(decode(&"é".as_bytes()[..1], true).is_some());
        assert!(decode(b"", false).is_none());
    }
}
