//! The options' pages that are more than a few switches: searching, the index, AI tools, help and about.
use super::options::{Page, card, heading, line, places, row, toggle};
use super::{App, FILTERS, title};
use crate::engine::Msg;
use crate::search::SortKey;
use crate::settings::Settings;
use crate::ui::{KEYS, SYNTAX, shade};
use crate::{glass, mcp, shell, update};
use eframe::egui::{self, Align, FontFamily, FontId, Layout, TextureOptions, vec2};
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");

fn ms(d: Option<Duration>) -> String {
    d.map_or("-".into(), |d| {
        if d.as_secs() > 0 {
            format!("{:.1} s", d.as_secs_f64())
        } else {
            format!("{} ms", d.as_millis())
        }
    })
}

/// What can be told about the index; nothing in it says whose PC this is.
type Facts = Vec<(&'static str, String)>;

fn fact(ui: &mut egui::Ui, name: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.label(name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.weak(value));
    });
}

fn facts(ui: &mut egui::Ui, v: &[(&str, String)]) {
    ui.add_space(6.0);
    for (name, value) in v {
        fact(ui, name, value);
    }
    ui.add_space(6.0);
}

pub(super) fn searching(ui: &mut egui::Ui, s: &mut Settings) {
    heading(ui, "Matching");
    card(ui, |ui| {
        let o = &mut s.opts;
        toggle(ui, &mut o.case, "Match case", "Ctrl+I");
        line(ui);
        toggle(ui, &mut o.word, "Match whole words", "Ctrl+B");
        line(ui);
        toggle(ui, &mut o.path, "Match the whole path", "Ctrl+U");
        line(ui);
        toggle(ui, &mut o.diacritics, "Tell é from e", "Ctrl+M");
        line(ui);
        toggle(ui, &mut o.regex, "Regular expressions", "Ctrl+R");
    });
    heading(ui, "Results");
    card(ui, |ui| {
        row(ui, "Kind of files", "", |ui| {
            egui::ComboBox::from_id_salt("kind")
                .width(150.0)
                .selected_text(FILTERS.get(s.filter).map_or("", |f| f.0))
                .show_ui(ui, |ui| {
                    for (k, f) in FILTERS.iter().enumerate() {
                        ui.selectable_value(&mut s.filter, k, f.0);
                    }
                });
        });
        line(ui);
        row(ui, "Sort by", "Or click a column's heading", |ui| {
            // From the right.
            ui.selectable_value(&mut s.desc, true, "Descending");
            ui.selectable_value(&mut s.desc, false, "Ascending");
            egui::ComboBox::from_id_salt("sort")
                .width(120.0)
                .selected_text(title(s.sort))
                .show_ui(ui, |ui| {
                    for k in [
                        SortKey::Name,
                        SortKey::Path,
                        SortKey::Size,
                        SortKey::Ext,
                        SortKey::Type,
                        SortKey::Modified,
                        SortKey::Created,
                        SortKey::Attributes,
                    ] {
                        ui.selectable_value(&mut s.sort, k, title(k));
                    }
                });
        });
        line(ui);
        toggle(ui, &mut s.folders_first, "Folders first", "");
        line(ui);
        toggle(ui, &mut s.single_click, "Open with a single click", "");
    });
    heading(ui, "Recent searches");
    card(ui, |ui| {
        toggle(
            ui,
            &mut s.keep_history,
            "Remember searches",
            "Those you opened something from",
        );
        line(ui);
        let n = s.history.len();
        row(ui, "Remembered", "", |ui| {
            if ui.add_enabled(n > 0, egui::Button::new("Clear")).clicked() {
                s.history.clear();
            }
            ui.weak(n.to_string());
        });
    });
}

pub(super) fn columns(ui: &mut egui::Ui, s: &mut Settings) {
    heading(ui, "Columns");
    card(ui, |ui| {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(14.0, 8.0);
            for c in s.columns.iter_mut().skip(1) {
                ui.checkbox(&mut c.shown, title(c.key));
            }
        });
        ui.add_space(8.0);
    });
}

fn code(ui: &mut egui::Ui, text: &str, rows: usize) {
    let mut t = text;
    ui.add(
        egui::TextEdit::multiline(&mut t)
            .code_editor()
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
    );
}

pub(super) fn ai(ui: &mut egui::Ui, page: &mut Page) {
    ui.add(egui::Label::new("An AI program that supports MCP can find files for you through Swiftfind. It sees file and folder names, places, sizes and dates. It can't read what is inside files, or open, change or delete anything.").wrap());
    for (name, more, text, rows) in [
        (
            "Most AI programs",
            "Add this to their MCP settings",
            mcp::config(),
            8,
        ),
        (
            "Claude Code",
            "Run this once in a terminal",
            mcp::claude_code(),
            2,
        ),
    ] {
        heading(ui, name);
        card(ui, |ui| {
            row(ui, more, "", |ui| {
                let done = page.copied == Some(name);
                if ui.button(if done { "Copied" } else { "Copy" }).clicked() {
                    shell::copy_text(&text);
                    page.copied = Some(name);
                }
            });
            code(ui, &text, rows);
            ui.add_space(10.0);
        });
    }
    ui.weak(
        "Then restart the AI program and ask, for example, \"find the PDFs I changed this week\".",
    );
    ui.weak("It works best while Swiftfind is open. If it is closed, the AI connection keeps an index of its own.");
}

/// The rows of a table that contain the text.
fn matching<'a>(
    rows: &'a [(&'a str, &'a str)],
    text: &str,
) -> impl Iterator<Item = &'a (&'a str, &'a str)> {
    let t = text.trim().to_lowercase();
    rows.iter()
        .filter(move |r| r.0.to_lowercase().contains(&t) || r.1.to_lowercase().contains(&t))
}

pub(super) fn help(ui: &mut egui::Ui, page: &mut Page) {
    ui.add(
        egui::TextEdit::singleline(&mut page.help)
            .hint_text("Find in help")
            .desired_width(280.0),
    );
    ui.add_space(6.0);
    let mut any = false;
    for (name, rows) in [
        ("Keyboard shortcuts", &KEYS[..]),
        ("Search syntax", &SYNTAX[..]),
    ] {
        let found: Vec<_> = matching(rows, &page.help).collect();
        if found.is_empty() {
            continue;
        }
        any = true;
        heading(ui, name);
        card(ui, |ui| {
            ui.add_space(6.0);
            let left = (ui.available_width() * 0.4).min(270.0);
            for (k, (a, b)) in found.into_iter().enumerate() {
                if k > 0 {
                    line(ui);
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(30.0);
                    let width = ui.available_width();
                    for (t, w) in [
                        (egui::RichText::new(*a).monospace(), left),
                        (egui::RichText::new(*b), width - left - 8.0),
                    ] {
                        ui.allocate_ui_with_layout(
                            vec2(w, 30.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_width(w);
                                ui.add(egui::Label::new(t).wrap());
                            },
                        );
                    }
                });
            }
            ui.add_space(6.0);
        });
    }
    if !any {
        ui.weak("Nothing found");
    }
}

impl App {
    fn index_facts(&self) -> Facts {
        let st = self.e.status.lock().clone();
        let (count, bytes) = {
            let ix = self.e.index.read();
            (ix.alive as u64, ix.memory() as u64)
        };
        vec![
            ("Files and folders", shell::thousands(count)),
            ("Last full index", ms(st.last_scan)),
            ("Saved index opened in", ms(st.loaded_in)),
            (
                "Index method",
                if st.fast {
                    "Drive file table".into()
                } else {
                    "Folder by folder".into()
                },
            ),
            ("Index in memory", shell::big_size(bytes)),
        ]
    }

    pub(super) fn indexed(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        heading(ui, "Drives");
        card(ui, |ui| {
            toggle(ui, &mut s.all_drives, "All drives in this PC", "");
            line(ui);
            if s.all_drives {
                toggle(ui, &mut s.usb, "USB drives", "While they are plugged in");
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_height(42.0);
                    ui.label("Only");
                    for d in shell::drives(s.usb) {
                        let mut on = s.drives.contains(&d);
                        if ui.toggle_value(&mut on, d.as_str()).changed() {
                            s.drives.retain(|x| *x != d);
                            if on {
                                s.drives.push(d);
                            }
                        }
                    }
                });
            }
        });
        heading(ui, "Other folders and network places");
        ui.push_id("in", |ui| {
            places(ui, &mut s.folders, &mut page.place, "None yet")
        });
        heading(ui, "Leave out");
        card(ui, |ui| {
            toggle(ui, &mut s.skip_hidden, "Hidden files and folders", "");
            line(ui);
            toggle(ui, &mut s.skip_system, "System files and folders", "");
        });
        ui.push_id("out", |ui| {
            places(ui, &mut s.excluded, &mut page.exclude, "No other folders")
        });
        ui.weak("Changes here count when you leave the options.");
        heading(ui, "Index");
        card(ui, |ui| {
            facts(ui, &self.index_facts());
            line(ui);
            let busy = self.e.status.lock().indexing;
            let more = if busy {
                "Indexing..."
            } else {
                "Reads everything anew"
            };
            row(ui, "Rebuild the index", more, |ui| {
                if ui
                    .add_enabled(!busy, egui::Button::new("Rebuild now"))
                    .clicked()
                {
                    self.e.send(Msg::Rescan);
                }
            });
            line(ui);
            let admin = shell::elevated();
            let more = if admin {
                "Swiftfind runs as administrator"
            } else {
                "Reads NTFS drives faster, until Swiftfind is closed"
            };
            row(ui, "Administrator", more, |ui| {
                if ui
                    .add_enabled(!admin, egui::Button::new("Restart as administrator"))
                    .clicked()
                {
                    page.elevate = true;
                }
            });
            line(ui);
            toggle(
                ui,
                &mut s.always_admin,
                "Always start as administrator",
                "Windows asks each time",
            );
        });
        if self.e.status.lock().indexing {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
    }

    pub(super) fn about(&mut self, ui: &mut egui::Ui, page: &mut Page) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let ctx = ui.ctx().clone();
            let icon = page.icon.get_or_insert_with(|| {
                const N: usize = 144;
                let i = egui::ColorImage::from_rgba_unmultiplied([N, N], &glass::draw(N));
                ctx.load_texture("about", i, TextureOptions::LINEAR)
            });
            let icon = egui::Image::new(&*icon).fit_to_exact_size(vec2(72.0, 72.0));
            egui::Frame::new()
                .fill(shade(ui, 8))
                .corner_radius(16.0)
                .inner_margin(12.0)
                .show(ui, |ui| ui.add(icon));
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.add_space(10.0);
                let bold = FontId::new(28.0, FontFamily::Name("bold".into()));
                ui.label(egui::RichText::new("Swiftfind").font(bold));
                ui.label(egui::RichText::new(format!("Version {VERSION}")).size(14.0));
                ui.weak("Finds files and folders by name, instantly. Written in Rust.");
            });
        });
        ui.add_space(14.0);
        card(ui, |ui| {
            let said = match (&self.news, &self.looked) {
                (Some(v), _) => format!("Version {v} is available"),
                (None, Some(t)) => t.clone(),
                _ => "Asks github.com; nothing is downloaded".into(),
            };
            row(ui, "Updates", &said, |ui| {
                if self.news.is_some() {
                    if ui.button("Show").clicked() {
                        update::open_page();
                    }
                } else if ui.button("Check for updates").clicked() {
                    self.looked = Some("Looking...".into());
                    let c = ui.ctx().clone();
                    update::check(true, move || c.request_repaint());
                }
            });
        });
        card(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(18.0, 4.0);
                for (name, path) in [
                    ("GitHub", String::new()),
                    ("What's new", format!("/releases/tag/v{VERSION}")),
                    ("Report a problem", "/issues".into()),
                    ("License (MIT)", "/blob/main/LICENSE".into()),
                ] {
                    if ui.link(name).clicked() {
                        shell::open_web(&format!("{PROJECT}{path}"));
                    }
                }
            });
        });
        heading(ui, "Details");
        card(ui, |ui| {
            let mut v = self.index_facts();
            v.push(("Program memory", shell::big_size(shell::memory())));
            let admin = if shell::elevated() { "Yes" } else { "No" };
            v.push(("Administrator", admin.into()));
            facts(ui, &v);
            line(ui);
            row(
                ui,
                "For a report",
                "Nothing here names your files, drives or folders",
                |ui| {
                    let done = page.copied == Some("details");
                    if ui
                        .button(if done { "Copied" } else { "Copy details" })
                        .clicked()
                    {
                        shell::copy_text(&details(&v));
                        page.copied = Some("details");
                    }
                },
            );
            if let Some(d) = crate::crash::dir().filter(|d| d.exists()) {
                line(ui);
                row(
                    ui,
                    "Crash reports",
                    "They can contain file names; check them before sharing",
                    |ui| {
                        if ui.button("Open folder").clicked() {
                            shell::explore(&d.to_string_lossy());
                        }
                    },
                );
            }
        });
    }

    /// Something to say for a few seconds.
    pub(super) fn notice_line(&self, ui: &mut egui::Ui) {
        if let Some((t, at)) = &self.notice
            && at.elapsed() < Duration::from_secs(5)
        {
            ui.label(t);
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
    }

    pub(super) fn say(&mut self, t: &str) {
        self.notice = Some((t.into(), Instant::now()));
    }
}

fn details(v: &[(&str, String)]) -> String {
    let mut t = format!("Swiftfind {VERSION}\r\n");
    for (name, value) in v {
        t += &format!("{name}: {value}\r\n");
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_in_help() {
        assert_eq!(matching(&KEYS, "").count(), KEYS.len());
        assert!(matching(&KEYS, " DUPLICATE ").any(|r| r.0 == "Ctrl+Shift+D"));
        assert!(matching(&SYNTAX, "regex").any(|r| r.0.starts_with("regex:")));
        assert_eq!(matching(&SYNTAX, "no such thing").count(), 0);
    }
    #[test]
    fn details_are_plain_text() {
        let t = details(&[("Files", "5".into())]);
        assert!(t.starts_with("Swiftfind ") && t.ends_with("\r\nFiles: 5\r\n"));
    }
}
