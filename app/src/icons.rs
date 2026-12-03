//! File icons, fetched in the background so scrolling never waits for Windows.
use crate::{apps, com, shell};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions, ViewportId};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

struct Job {
    key: String,
    path: String,
    dir: bool,
    real: bool,
}

/// A name, and the icon that was found for it.
type Ready = (String, Option<shell::Icon>);

pub struct Icons {
    map: HashMap<String, Option<TextureHandle>>,
    ready: Arc<Mutex<Vec<Ready>>>,
    tx: Sender<Job>,
    types: HashMap<String, String>,
}

/// Kinds of file that carry their own icon.
fn own_icon(ext: &str) -> bool {
    matches!(
        ext,
        "exe" | "lnk" | "ico" | "url" | "scr" | "cpl" | "msc" | "cur" | "ani"
    )
}

impl Icons {
    /// `view` is the window to draw again when an icon is ready.
    pub fn new(ctx: Context, view: ViewportId, large: bool) -> Icons {
        let (tx, rx) = channel::<Job>();
        let ready: Arc<Mutex<Vec<_>>> = Default::default();
        let out = ready.clone();
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
            for j in rx {
                let i = if j.path.starts_with(apps::FOLDER) {
                    com::app_icon(&j.path, 48)
                } else {
                    shell::icon(&j.path, j.dir, j.real, large)
                };
                out.lock().push((j.key, i));
                ctx.request_repaint_of(view);
            }
        });
        Icons {
            map: HashMap::new(),
            ready,
            tx,
            types: HashMap::new(),
        }
    }
    pub fn receive(&mut self, ctx: &Context) {
        for (k, i) in std::mem::take(&mut *self.ready.lock()) {
            let t = i.map(|i| {
                ctx.load_texture(
                    &k,
                    ColorImage::from_rgba_unmultiplied([i.w, i.h], &i.rgba),
                    TextureOptions::LINEAR,
                )
            });
            self.map.insert(k, t);
        }
    }
    pub fn get(&mut self, path: &str, ext: &str, dir: bool) -> Option<TextureHandle> {
        let drive = dir && path.len() <= 3;
        // With administrator rights, unknown files are not opened just to show their picture.
        let app = path.starts_with(apps::FOLDER);
        let real = drive || app || !dir && own_icon(ext) && !shell::elevated();
        let key = if real {
            path.to_string()
        } else if dir {
            "|folder".into()
        } else {
            format!("|{ext}")
        };
        if let Some(t) = self.map.get(&key) {
            return t.clone().or_else(|| {
                if real && !drive {
                    self.map.get(&format!("|{ext}")).cloned().flatten()
                } else {
                    None
                }
            });
        }
        if self.map.len() > 3000 {
            self.map.retain(|k, _| k.starts_with('|'));
        }
        self.map.insert(key.clone(), None);
        let path = if real {
            path.to_string()
        } else if dir {
            "folder".into()
        } else if ext.is_empty() {
            "file".into()
        } else {
            format!("x.{ext}")
        };
        let _ = self.tx.send(Job {
            key,
            path,
            dir,
            real,
        });
        None
    }
    pub fn type_name(&mut self, ext: &str, dir: bool) -> String {
        let key = if dir {
            "|".to_string()
        } else {
            ext.to_string()
        };
        self.types
            .entry(key)
            .or_insert_with(|| shell::type_name(ext, dir))
            .clone()
    }
}
