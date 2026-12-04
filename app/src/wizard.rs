//! The window that installs, updates or removes Swiftfind. The installer and the program share it.
use crate::theme::{self, Look, Pal, alpha, bold, pal};
use crate::ui::{self, symbol};
use crate::{glass, titlebar};
use eframe::egui::{
    self, Align, Color32, Layout, Rect, RichText, Sense, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

const SIZE: [f32; 2] = [520.0, 480.0];
/// Space at the sides.
const SIDE: f32 = 36.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Task {
    Install,
    Update,
    Remove,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Choices {
    pub start_with_windows: bool,
    pub desktop: bool,
    pub open: bool,
    /// When removing: the settings go too.
    pub settings: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Stage {
    Ask,
    Working,
    Done,
    Failed(String),
}

type Work = Arc<dyn Fn(Choices) -> Result<(), String> + Send + Sync>;

/// A picture of one stage, taken without doing anything.
pub struct Pose {
    pub stage: Stage,
    pub dark: bool,
    pub file: PathBuf,
}

pub enum End {
    /// The person changed their mind, or it didn't work.
    Nothing,
    Done(#[allow(dead_code)] Choices), // only the installer looks at them
    /// There was no way to show a window.
    NoWindow,
}

/// Shows the window until it is closed; `work` runs on a thread of its own.
pub fn show(
    task: Task,
    version: &str,
    work: impl Fn(Choices) -> Result<(), String> + Send + Sync + 'static,
    pose: Option<Pose>,
) -> End {
    let stage = Arc::new(Mutex::new(
        pose.as_ref().map_or(Stage::Ask, |p| p.stage.clone()),
    ));
    let choices = Arc::new(Mutex::new(Choices {
        start_with_windows: true,
        desktop: true,
        open: true,
        settings: false,
    }));
    const N: usize = 64;
    let icon = egui::IconData {
        rgba: glass::draw(N),
        width: N as u32,
        height: N as u32,
    };
    let title = match task {
        Task::Remove => "Remove Swiftfind",
        _ => "Swiftfind Setup",
    };
    let mut vp = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_maximize_button(false)
        .with_decorations(false)
        .with_transparent(pose.is_none())
        .with_icon(icon);
    if pose.is_some() {
        vp = vp
            .with_active(false)
            .with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    let native = eframe::NativeOptions {
        viewport: vp,
        centered: pose.is_none(),
        ..Default::default()
    };
    let (s, c, version) = (stage.clone(), choices.clone(), version.to_string());
    let shown = eframe::run_native(
        title,
        native,
        Box::new(move |cc| {
            Ok(Box::new(Wizard::new(
                cc,
                task,
                version,
                s,
                c,
                Arc::new(work),
                pose,
            )))
        }),
    );
    let stage = stage.lock().clone();
    match stage {
        Stage::Done => End::Done(*choices.lock()),
        Stage::Ask if shown.is_err() => End::NoWindow,
        _ => End::Nothing,
    }
}

struct Wizard {
    task: Task,
    version: String,
    stage: Arc<Mutex<Stage>>,
    choices: Arc<Mutex<Choices>>,
    work: Work,
    logo: egui::TextureHandle,
    see_through: bool,
    pose: Option<Pose>,
    frames: u32,
    taken: Arc<AtomicBool>,
}

impl Wizard {
    fn new(
        cc: &eframe::CreationContext<'_>,
        task: Task,
        version: String,
        stage: Arc<Mutex<Stage>>,
        choices: Arc<Mutex<Choices>>,
        work: Work,
        pose: Option<Pose>,
    ) -> Wizard {
        let ctx = cc.egui_ctx.clone();
        ui::fonts(&ctx, false);
        theme::styles(&ctx);
        ctx.set_theme(match &pose {
            Some(p) if p.dark => egui::ThemePreference::Dark,
            Some(_) => egui::ThemePreference::Light,
            None => egui::ThemePreference::System,
        });
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(RawWindowHandle::Win32(w)) = cc.window_handle().map(|h| h.as_raw()) {
            titlebar::attach(w.hwnd.get());
        }
        const N: usize = 128;
        let i = egui::ColorImage::from_rgba_unmultiplied([N, N], &glass::draw(N));
        Wizard {
            task,
            version,
            stage,
            choices,
            work,
            logo: ctx.load_texture("logo", i, egui::TextureOptions::LINEAR),
            see_through: pose.is_none()
                && titlebar::glass(windows_sys::Win32::Graphics::Dwm::DWMSBT_TRANSIENTWINDOW),
            pose,
            frames: 0,
            taken: Default::default(),
        }
    }

    fn head(&self, ui: &mut Ui) {
        let p = pal(ui);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(60.0, 60.0), Sense::hover());
            theme::image(ui, self.logo.id(), r);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(6.0);
                let text = match self.task {
                    Task::Install => "Install Swiftfind",
                    Task::Update => "Update Swiftfind",
                    Task::Remove => "Remove Swiftfind",
                };
                ui.label(RichText::new(text).font(bold(24.0)));
                let v = format!("Version {}", self.version);
                ui.label(RichText::new(v).color(p.dim));
            });
        });
    }

    fn ask(&self, ui: &mut Ui) {
        let c = &mut *self.choices.lock();
        if self.task == Task::Remove {
            let more = "Off: they are kept for next time";
            switch(ui, &mut c.settings, "Delete my settings too", more);
            note(ui, "The index is deleted. Your files aren't touched.");
            return;
        }
        if self.task == Task::Install {
            let more = "So that Glance is ready as soon as you sign in";
            switch(ui, &mut c.start_with_windows, "Start with Windows", more);
            switch(ui, &mut c.desktop, "Shortcut on the desktop", "");
        }
        switch(ui, &mut c.open, "Open Swiftfind when done", "");
        note(
            ui,
            "Installs for you only; no administrator rights are needed.",
        );
        if self.task == Task::Update {
            note(
                ui,
                "Your settings stay. Swiftfind is closed for the update if it is running.",
            );
        }
    }

    /// The buttons at the bottom. True when the window is to be closed.
    fn foot(&self, ui: &mut Ui, stage: &Stage) -> bool {
        let mut close = false;
        let mut start = false;
        match stage {
            Stage::Ask => {
                let (icon, name) = match self.task {
                    Task::Install => (symbol::DOWNLOAD, "Install"),
                    Task::Update => (symbol::SYNC, "Update"),
                    Task::Remove => (symbol::BIN, "Remove"),
                };
                start = theme::button(ui, icon, name, Look::Primary, true);
                close = theme::button(ui, "", "Cancel", Look::Quiet, true);
            }
            Stage::Working => {}
            Stage::Done => close = theme::button(ui, "", "Finish", Look::Primary, true),
            Stage::Failed(_) => {
                start = theme::button(ui, symbol::SYNC, "Try again", Look::Primary, true);
                close = theme::button(ui, "", "Close", Look::Quiet, true);
            }
        }
        if start && self.pose.is_none() {
            *self.stage.lock() = Stage::Working;
            let (stage, work, choices) =
                (self.stage.clone(), self.work.clone(), *self.choices.lock());
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let r = work(choices);
                *stage.lock() = match r {
                    Ok(()) => Stage::Done,
                    Err(e) => Stage::Failed(e),
                };
                ctx.request_repaint();
            });
        }
        close
    }

    fn shoot(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.pose else { return };
        ctx.request_repaint();
        self.frames += 1;
        if self.taken.load(SeqCst) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if self.frames == 30 {
            let (file, taken) = (p.file.clone(), self.taken.clone());
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
                move |img| {
                    let [w, h] = img.resolution();
                    if let Ok(f) = std::fs::File::create(&file) {
                        let mut e = png::Encoder::new(f, w as u32, h as u32);
                        e.set_color(png::ColorType::Rgba);
                        let px: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                        if let Ok(mut w) = e.write_header() {
                            let _ = w.write_image_data(&px);
                        }
                    }
                    taken.store(true, SeqCst);
                },
            )));
        }
    }
}

fn switch(ui: &mut Ui, on: &mut bool, title: &str, more: &str) {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke((1.0, p.line))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(if more.is_empty() { 46.0 } else { 58.0 });
                let room = ui.available_width() - 60.0;
                ui.vertical(|ui| {
                    ui.set_width(room);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add_space(if more.is_empty() { 13.0 } else { 10.0 });
                    ui.label(RichText::new(title).size(14.0));
                    if !more.is_empty() {
                        ui.label(RichText::new(more).size(12.0).color(p.faint));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    theme::toggle(ui, on, title)
                });
            });
        });
    ui.add_space(2.0);
}

fn note(ui: &mut Ui, text: &str) {
    let c = pal(ui).faint;
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(c)).wrap());
}

/// How it went.
fn message(ui: &mut Ui, icon: &str, c: Color32, what: &str, more: &str) {
    let p: Pal = pal(ui);
    ui.add_space(34.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 35.0, alpha(c, 40));
        theme::icon_at(ui, r.center(), icon, 30.0, c);
        ui.add_space(10.0);
        ui.label(RichText::new(what).font(bold(17.0)));
        if !more.is_empty() {
            ui.add(egui::Label::new(RichText::new(more).color(p.dim)).wrap());
        }
    });
}

impl eframe::App for Wizard {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.pose.is_some() {
            raw.events.clear();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Not in the middle of it.
        if ctx.input(|i| i.viewport().close_requested()) && *self.stage.lock() == Stage::Working {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        titlebar::tidy();
        let p = pal(ui);
        titlebar::set(p.dark, false);
        let all = ctx.content_rect();
        if self.pose.is_some() {
            theme::wallpaper(ui, all);
        }
        let base = if self.see_through || self.pose.is_some() {
            alpha(p.base, if p.dark { 190 } else { 160 })
        } else {
            p.base
        };
        ui.painter().rect_filled(all, 0.0, base);
        let round = titlebar::round() && self.pose.is_none();
        theme::glow(ui, all, if round { theme::ROUND } else { 0 });
        let stage = self.stage.lock().clone();
        let mut close = false;

        let bar = Rect::from_min_size(all.min, vec2(all.width(), theme::TITLE));
        let drag = ui.interact(bar, ui.scope_id().with("title"), Sense::click_and_drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if stage != Stage::Working {
            let at = pos2(bar.right() - 50.0, bar.top() + 4.0);
            let r = Rect::from_min_size(at, vec2(46.0, 34.0)).shrink(2.0);
            close |= theme::caption(ui, r, symbol::CLOSE, "Close", true);
        }

        let inner = Rect::from_min_max(
            all.min + vec2(SIDE, theme::TITLE + 4.0),
            all.max - vec2(SIDE, 76.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            self.head(ui);
            ui.add_space(18.0);
            let remove = self.task == Task::Remove;
            match &stage {
                Stage::Ask => self.ask(ui),
                Stage::Working => {
                    ui.add_space(50.0);
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Spinner::new().size(34.0).color(p.accent));
                        ui.add_space(10.0);
                        let t = match self.task {
                            Task::Install => "Installing",
                            Task::Update => "Updating",
                            Task::Remove => "Removing",
                        };
                        ui.label(RichText::new(t).color(p.dim));
                    });
                }
                Stage::Done if remove => {
                    message(ui, symbol::CHECK, p.ok, "Swiftfind was removed", "")
                }
                Stage::Done => message(
                    ui,
                    symbol::CHECK,
                    p.ok,
                    "Swiftfind is ready",
                    "Find it in the Start menu",
                ),
                Stage::Failed(e) => message(ui, symbol::WARN, p.warn, "That didn't work", e),
            }
        });
        let foot = Rect::from_min_max(
            pos2(all.left() + SIDE, all.bottom() - 64.0),
            all.max - vec2(SIDE, 24.0),
        );
        let layout = Layout::right_to_left(Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(foot).layout(layout), |ui| {
            close |= self.foot(ui, &stage);
        });
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if close || esc && stage != Stage::Working {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.shoot(&ctx);
    }
}
