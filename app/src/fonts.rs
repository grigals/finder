//! The fonts and symbols, for every window, the installer's too.
use eframe::egui::{self, FontFamily, FontId};
use std::sync::Arc;

const ICONS: &str = "icons";

/// Symbols from Windows' icon font.
pub mod symbol {
    pub const LIST: &str = "\u{e700}";
    pub const VIEW: &str = "\u{e8e9}";
    pub const MORE: &str = "\u{e712}";
    pub const CLOSE: &str = "\u{e8bb}";
    pub const MINIMIZE: &str = "\u{e921}";
    pub const MAXIMIZE: &str = "\u{e922}";
    pub const RESTORE: &str = "\u{e923}";
    pub const ALL: &str = "\u{e71d}";
    pub const AUDIO: &str = "\u{e8d6}";
    pub const PACKAGE: &str = "\u{e7b8}";
    pub const DOCUMENT: &str = "\u{e8a5}";
    pub const PROGRAM: &str = "\u{e7ac}";
    pub const FOLDER: &str = "\u{e8b7}";
    pub const PICTURE: &str = "\u{e8b9}";
    pub const VIDEO: &str = "\u{e714}";
    pub const BOOKMARK: &str = "\u{e734}";
    pub const ADD: &str = "\u{e710}";
    pub const REMOVE: &str = "\u{e738}";
    pub const COPIES: &str = "\u{e8c8}";
    pub const BIN: &str = "\u{e74d}";
    pub const SEARCH: &str = "\u{e721}";
    pub const CLEAR: &str = "\u{e711}";
    pub const SETTINGS: &str = "\u{e713}";
    pub const PREVIEW: &str = "\u{e8a1}";
    pub const BACK: &str = "\u{e72b}";
    pub const DRIVE: &str = "\u{eda2}";
    pub const FILTER: &str = "\u{e71c}";
    pub const LINK: &str = "\u{e71b}";
    pub const BRUSH: &str = "\u{e771}";
    pub const KEYBOARD: &str = "\u{e765}";
    pub const INFO: &str = "\u{e946}";
    pub const UP: &str = "\u{e70e}";
    pub const DOWN: &str = "\u{e70d}";
    pub const SYNC: &str = "\u{e895}";
    pub const CHECK: &str = "\u{e73e}";
    pub const WARN: &str = "\u{e7ba}";
    pub const DOWNLOAD: &str = "\u{e896}";
    pub const OPEN: &str = "\u{e8a7}";
    pub const SPACE: &str = "\u{eb05}";
    pub const NEXT: &str = "\u{e76c}";
    pub const CUT: &str = "\u{e8c6}";
    pub const RENAME: &str = "\u{e8ac}";
    pub const OPEN_FILE: &str = "\u{e8e5}";
    pub const FOLDER_OPEN: &str = "\u{e838}";
    pub const ADMIN: &str = "\u{e7ef}";
    pub const PROPERTIES: &str = "\u{e90f}";
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICONS.into()))
}

/// Windows' own interface font; `east_asian` adds the much larger fonts for those scripts.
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
        ("ui-bold", "seguisb.ttf", FontFamily::Name("bold".into())),
        ("ui-heavy", "segoeuib.ttf", FontFamily::Name("heavy".into())),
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
