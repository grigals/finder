//! The settings pages that are more than a few switches: searching, the index, AI tools, shortcuts and about.
use super::options::{Page, places};
use super::{App, FILTERS, Looking, Tab, title};
use crate::engine::Msg;
use crate::kit::{self, Look};
use crate::search::SortKey;
use crate::settings::Settings;
use crate::theme::{self, pal};
use crate::ui::{KEYS, SYNTAX, symbol};
use crate::{mcp, shell, update};
use eframe::egui::{self, Align, Layout, vec2};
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

pub(super) fn searching(ui: &mut egui::Ui, s: &mut Settings) {
    kit::group(ui, "Matching", |ui| {
        let o = &mut s.opts;
        kit::switch(ui, &mut o.case, "Match case", "Ctrl+I");
        kit::switch(ui, &mut o.word, "Match whole words", "Ctrl+B");
        kit::switch(ui, &mut o.path, "Match the whole path", "Ctrl+U");
        kit::switch(ui, &mut o.diacritics, "Tell é from e", "Ctrl+M");
        kit::switch(ui, &mut o.regex, "Regular expressions", "Ctrl+R");
    });
    kit::group(ui, "Results", |ui| {
        kit::row(ui, "Kind of files", "", |ui| {
            egui::ComboBox::from_id_salt("kind")
                .width(150.0)
                .selected_text(FILTERS.get(s.filter).map_or("", |f| f.0))
                .show_ui(ui, |ui| {
                    for (k, f) in FILTERS.iter().enumerate() {
                        ui.selectable_value(&mut s.filter, k, f.0);
                    }
                });
        });
        kit::row(ui, "Sort by", "Or click a column's heading", |ui| {
            kit::segmented(ui, &mut s.desc, &[(false, "Up"), (true, "Down")]);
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
        kit::switch(ui, &mut s.folders_first, "Folders first", "");
        kit::switch(ui, &mut s.single_click, "Open with a single click", "");
    });
    kit::group(ui, "List", |ui| {
        kit::switch(ui, &mut s.compact, "Compact rows", "More of them at once");
        kit::switch(ui, &mut s.stripes, "Striped rows", "");
        kit::switch(ui, &mut s.preview, "Preview pane", "");
        kit::switch(
            ui,
            &mut s.side_list,
            "List at the side",
            "Kinds of files and bookmarks",
        );
        kit::switch(
            ui,
            &mut s.filter_bar,
            "Filters below the search box",
            "While there is no list at the side",
        );
        kit::switch(ui, &mut s.status_bar, "Status bar", "");
        columns(ui, s);
    });
    kit::group(ui, "Recent searches", |ui| {
        kit::switch(
            ui,
            &mut s.keep_history,
            "Remember searches",
            "Those you opened something from",
        );
        let n = s.history.len();
        kit::row(ui, "Remembered", "", |ui| {
            if kit::button(ui, "", "Clear", Look::Secondary, n > 0) {
                s.history.clear();
            }
            kit::dim(ui, n.to_string());
        });
    });
}

/// Which columns the list shows: a row to find it by, and a pill for each.
fn columns(ui: &mut egui::Ui, s: &mut Settings) {
    kit::row(ui, "Columns", "Which ones to show", |_| {});
    if kit::collecting(ui) {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for c in s.columns.iter_mut().skip(1) {
            if theme::chip(ui, title(c.key), c.shown) {
                c.shown = !c.shown;
            }
        }
    });
    ui.add_space(4.0);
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
    kit::dim(
        ui,
        "An AI program that supports MCP can find files for you through Finder. It sees file and folder names, places, sizes and dates. It can't read what is inside files, or open, change or delete anything.",
    );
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
        kit::group(ui, name, |ui| {
            kit::row(ui, more, "", |ui| {
                let done = page.copied == Some(name);
                let (icon, word) = if done {
                    (symbol::CHECK, "Copied")
                } else {
                    (symbol::COPIES, "Copy")
                };
                if kit::button(ui, icon, word, Look::Secondary, true) {
                    shell::copy_text(&text);
                    page.copied = Some(name);
                }
            });
            if !kit::collecting(ui) {
                code(ui, &text, rows);
                ui.add_space(10.0);
            }
        });
    }
    kit::dim(
        ui,
        "Then restart the AI program and ask, for example, \"find the PDFs I changed this week\".",
    );
    kit::dim(
        ui,
        "It works best while Finder is open. If it is closed, the AI connection keeps an index of its own.",
    );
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
    let width = ui.available_width();
    kit::field(ui, &mut page.help, symbol::SEARCH, "Find in help", width);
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
        kit::heading(ui, name);
        kit::card(ui, |ui| {
            for (k, (keys, what)) in found.into_iter().enumerate() {
                if k > 0 {
                    kit::line(ui);
                }
                // The words at the left, the keys at the right; what is written as syntax is one cap.
                let pieces = if name == "Search syntax" {
                    vec![((*keys).to_string(), true)]
                } else {
                    kit::key_pieces(keys)
                };
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    let all = ui.available_width();
                    let caps = kit::keys_width(ui, &pieces).min(all * 0.6);
                    ui.allocate_ui_with_layout(
                        vec2((all - caps - 16.0).max(60.0), 44.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(*what)).wrap());
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        kit::keys(ui, &pieces);
                    });
                });
            }
        });
    }
    if !any {
        kit::dim(ui, "Nothing found");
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
        kit::group(ui, "Drives", |ui| {
            kit::switch(ui, &mut s.all_drives, "All drives in this PC", "");
            if s.all_drives {
                kit::switch(ui, &mut s.usb, "USB drives", "While they are plugged in");
            } else if !kit::collecting(ui) {
                kit::line(ui);
                ui.horizontal_wrapped(|ui| {
                    ui.set_min_height(42.0);
                    kit::dim(ui, "Only");
                    for d in shell::drives(s.usb) {
                        let on = s.drives.contains(&d);
                        if theme::chip(ui, d.as_str(), on) {
                            s.drives.retain(|x| *x != d);
                            if !on {
                                s.drives.push(d);
                            }
                        }
                    }
                });
            }
        });
        kit::heading(ui, "Other folders and network places");
        ui.push_id("in", |ui| {
            places(ui, &mut s.folders, &mut page.place, "None yet")
        });
        kit::group(ui, "Leave out", |ui| {
            kit::switch(ui, &mut s.skip_hidden, "Hidden files and folders", "");
            kit::switch(ui, &mut s.skip_system, "System files and folders", "");
        });
        ui.push_id("out", |ui| {
            places(ui, &mut s.excluded, &mut page.exclude, "No other folders")
        });
        kit::dim(ui, "Changes here count when you leave Settings.");
        kit::group(ui, "Index", |ui| {
            for (name, value) in self.index_facts() {
                kit::row(ui, name, "", |ui| {
                    kit::dim(ui, value);
                });
            }
            let busy = self.e.status.lock().indexing;
            let more = if busy {
                "Indexing..."
            } else {
                "Reads everything anew"
            };
            kit::row(ui, "Rebuild the index", more, |ui| {
                if kit::button(ui, symbol::SYNC, "Rebuild now", Look::Secondary, !busy) {
                    self.e.send(Msg::Rescan);
                }
            });
            let admin = shell::elevated();
            let more = if admin {
                "Finder runs as administrator"
            } else {
                "Reads NTFS drives faster, until Finder is closed"
            };
            kit::row(ui, "Administrator", more, |ui| {
                if kit::button(
                    ui,
                    symbol::ADMIN,
                    "Restart as administrator",
                    Look::Secondary,
                    !admin,
                ) {
                    page.elevate = true;
                }
            });
            kit::switch(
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

    /// Where the update is, for the card in Settings and the banner above the list.
    pub(super) fn update_state(&self, checked: u64, from: &str) -> kit::Update {
        let stage = update::stage();
        let version = |r: &update::Release| r.version.clone();
        match (&self.news, self.looking, stage) {
            (Some(r), _, update::Stage::Getting(share)) => kit::Update::Downloading {
                version: version(r),
                share,
            },
            (Some(r), _, update::Stage::Installing) => kit::Update::Installing {
                version: version(r),
            },
            (Some(r), _, update::Stage::Ready(_)) => kit::Update::Ready {
                version: version(r),
            },
            (Some(_), _, update::Stage::Failed(e)) => kit::Update::Failed(e),
            (_, Looking::Now, _) => kit::Update::Checking,
            (Some(r), _, _) => kit::Update::Available {
                version: version(r),
                can_download: r.installable(from),
            },
            (None, Looking::Latest, _) => kit::Update::Latest,
            (None, Looking::Failed, _) => {
                kit::Update::Failed("No releases could be read at that address".into())
            }
            (None, Looking::No, _) => kit::Update::Idle {
                last: (checked != 0).then(|| shell::date(checked.min(u64::from(u32::MAX)) as u32)),
            },
        }
    }

    /// Does what the card or the banner was asked to.
    pub(super) fn update_act(
        &mut self,
        ctx: &egui::Context,
        act: kit::UpdateAct,
        from: &str,
        early: bool,
    ) {
        let wake = || {
            let c = ctx.clone();
            move || c.request_repaint()
        };
        let news = self.news.clone();
        match (act, news) {
            (kit::UpdateAct::Download | kit::UpdateAct::TryAgain, Some(r)) => {
                update::fetch_setup(r, wake());
            }
            (kit::UpdateAct::Check | kit::UpdateAct::TryAgain, _) => {
                self.looking = Looking::Now;
                update::check(from, early, true, wake());
            }
            (kit::UpdateAct::Install, _) => update::install(wake()),
            (kit::UpdateAct::Open, Some(r)) => update::open_page(from, &r.version),
            _ => {}
        }
    }

    pub(super) fn updates(&mut self, ui: &mut egui::Ui, s: &mut Settings, page: &mut Page) {
        let p = pal();
        let state = self.update_state(s.update_checked, &s.update_from);
        // 56 high: the medal and its two lines, with 8 above and below.
        egui::Frame::new()
            .fill(p.card)
            .stroke(egui::Stroke::new(1.0, p.line))
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(16, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(act) = kit::update_card(ui, "Finder", VERSION, &state, false) {
                    self.update_act(&ui.ctx().clone(), act, &s.update_from, s.update_early);
                }
            });
        let before = (s.update_early, s.update_from.clone());
        // One card for each, as in the other apps.
        {
            kit::switch(
                ui,
                &mut s.updates,
                "Check automatically",
                "Once a day; nothing is downloaded until you choose",
            );
            kit::switch(
                ui,
                &mut s.update_early,
                "Include test versions",
                "Newer, but less tried",
            );
            let more = "Where releases are published, as owner/name";
            kit::row(ui, "GitHub address", more, |ui| {
                let mut text = page.from.clone().unwrap_or_else(|| s.update_from.clone());
                let r = kit::field(ui, &mut text, symbol::LINK, "owner/name", 200.0);
                let good = update::address(&text);
                let (icon, tint) = if good.is_some() {
                    (symbol::CHECK, p.ok)
                } else {
                    (symbol::WARN, p.warn)
                };
                let (at, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
                theme::icon_at(ui, at.center(), icon, 14.0, tint);
                if r.changed() {
                    if let Some(g) = good {
                        s.update_from = g;
                    }
                    page.from = Some(text);
                } else if r.lost_focus() {
                    page.from = None;
                }
            });
            if s.update_from != update::project() {
                kit::row(ui, "Finder's own address", update::project(), |ui| {
                    if kit::button(ui, "", "Use it", Look::Secondary, true) {
                        s.update_from = update::project().into();
                        page.from = None;
                    }
                });
            }
        }
        if before != (s.update_early, s.update_from.clone()) {
            self.news = None;
            self.looking = Looking::No;
        }
        kit::dim(
            ui,
            if s.update_from == update::project() {
                "Every download is checked against its published checksum before it is installed. Nothing installs unless you choose."
            } else {
                "Releases from another address are only shown, never installed."
            },
        );
    }

    pub(super) fn about(&mut self, ui: &mut egui::Ui, page: &mut Page) {
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(48.0, 48.0), egui::Sense::hover());
                theme::logo(ui, r);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new("Finder")
                            .font(theme::bold(&pal(), 8.0))
                            .color(pal().text),
                    );
                    kit::dim(
                        ui,
                        format!("Version {VERSION} · a fast file search for Windows"),
                    );
                });
            });
        });
        let web = |ui: &mut egui::Ui, path: &str| {
            if kit::button(ui, symbol::OPEN, "Open", Look::Secondary, true) {
                shell::open_web(&format!("{PROJECT}{path}"));
            }
        };
        kit::group(ui, "Project", |ui| {
            let at = PROJECT.trim_start_matches("https://");
            kit::row(ui, "Source and releases", at, |ui| web(ui, ""));
            let n = self.e.index.read().alive as u64;
            let said = format!("{} files and folders", shell::thousands(n));
            kit::row(ui, "Index", &said, |ui| {
                if kit::button(ui, symbol::DRIVE, "Show", Look::Secondary, true) {
                    page.next = Some(Tab::Index);
                }
            });
        });
        kit::group(ui, "Licences", |ui| {
            kit::row(ui, "Licence", "MIT", |ui| web(ui, "/blob/main/LICENSE"));
            kit::row(
                ui,
                "Third-party licences",
                "Of the libraries Finder is built from",
                |ui| web(ui, "/blob/main/THIRD-PARTY-LICENSES.txt"),
            );
        });
        kit::group(ui, "Support", |ui| {
            kit::row(ui, "Report a problem", "On GitHub", |ui| web(ui, "/issues"));
            let more = "Nothing names your files, drives or folders";
            kit::row(ui, "Details for a report", more, |ui| {
                let done = page.copied == Some("details");
                let (icon, word) = if done {
                    (symbol::CHECK, "Copied")
                } else {
                    (symbol::COPIES, "Copy")
                };
                if kit::button(ui, icon, word, Look::Secondary, true) {
                    let mut v = self.index_facts();
                    v.push(("Program memory", shell::big_size(shell::memory())));
                    let admin = if shell::elevated() { "Yes" } else { "No" };
                    v.push(("Administrator", admin.into()));
                    shell::copy_text(&details(&v));
                    page.copied = Some("details");
                }
            });
            if let Some(d) = crate::crash::dir().filter(|d| d.exists()) {
                let more = "They stay on this PC; at most 10, for 30 days";
                kit::row(ui, "Crash reports", more, |ui| {
                    if kit::button(ui, symbol::FOLDER, "Open folder", Look::Secondary, true) {
                        shell::explore(&d.to_string_lossy());
                    }
                });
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
    let mut t = format!("Finder {VERSION}\r\n");
    for (name, value) in v {
        t += &format!("{name}: {value}\r\n");
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Caps for the keys, a weak plus between the keys of one combination, a weak slash between alternatives.
    #[test]
    fn shortcuts_become_caps() {
        let text = |spec| {
            kit::key_pieces(spec)
                .into_iter()
                .map(|(t, cap)| if cap { format!("[{t}]") } else { t })
                .collect::<String>()
        };
        assert_eq!(text("Ctrl+Shift+V"), "[Ctrl]+[Shift]+[V]");
        assert_eq!(text("F5 / F8"), "[F5]/[F8]");
        assert_eq!(text("Ctrl+Plus / Ctrl+Comma"), "[Ctrl]+[+]/[Ctrl]+[,]");
        for (keys, _) in KEYS {
            assert!(kit::key_pieces(keys).iter().any(|p| p.1), "{keys}");
            assert!(!keys.contains(", "), "{keys}");
        }
    }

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
        assert!(t.starts_with("Finder ") && t.ends_with("\r\nFiles: 5\r\n"));
    }
}
