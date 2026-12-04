#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod apps;
mod bench;
mod cli;
mod com;
mod crash;
mod drives;
mod duplicates;
mod engine;
mod fonts;
mod glass;
mod icons;
mod index;
mod install;
mod journal;
mod keys;
mod mcp;
mod mft;
mod popup;
mod preview;
mod query;
mod recycle;
mod same;
mod search;
mod settings;
mod setup;
mod shell;
mod space;
mod theme;
mod titlebar;
mod tray;
mod typist;
mod ui;
mod update;
mod walk;
mod wizard;

use eframe::egui;
use std::path::PathBuf;

#[derive(Default, Clone)]
pub struct Args {
    pub screenshot: Option<PathBuf>,
    pub search: Option<String>,
    pub replace: bool,
    pub new_window: bool,
    pub bench: bool,
    pub mcp: bool,
    /// Started with Windows: stay out of sight.
    pub background: bool,
    /// Another name for the AI connection, for tests.
    pub pipe: Option<String>,
    /// What the quick search starts with, to check how it looks.
    pub quick: Option<String>,
    /// Opens a dialog at the start, to check how it looks.
    pub dialog: Option<String>,
    /// What is typed by itself once a window is in front, for recordings.
    pub typed: Option<String>,
    pub dark: bool,
    /// Invented settings and a few Windows folders, like a picture but without taking one: for the CPU and memory
    /// probe in CI.
    pub demo: bool,
    pub roots: Vec<String>,
}

fn args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--screenshot" => a.screenshot = it.next().map(PathBuf::from),
            "-s" | "-search" | "--search" => a.search = it.next(),
            "--root" => a.roots.extend(it.next()),
            "--replace" => a.replace = true,
            "--new" => a.new_window = true,
            "--quick" => a.quick = it.next(),
            "--dialog" => a.dialog = it.next(),
            "--type" => a.typed = it.next(),
            "--dark" => a.dark = true,
            "--theme" => a.dark = it.next().is_some_and(|t| t.eq_ignore_ascii_case("dark")),
            "--demo" => a.demo = true,
            "--mcp" => a.mcp = true,
            "--background" => a.background = true,
            "--pipe" => a.pipe = it.next(),
            "--bench" => a.bench = true,
            _ => {}
        }
    }
    a
}

/// What a picture of the installer shows.
fn pose(name: &str) -> Option<(wizard::Task, wizard::Stage)> {
    use wizard::{Stage, Task};
    Some(match name {
        "setup" => (Task::Install, Stage::Ask),
        "setup-update" => (Task::Update, Stage::Ask),
        "setup-remove" => (Task::Remove, Stage::Ask),
        "setup-working" => (Task::Install, Stage::Working),
        "setup-done" => (Task::Install, Stage::Done),
        "setup-failed" => (Task::Install, Stage::Failed("This is an example".into())),
        _ => return None,
    })
}

fn app_icon() -> egui::IconData {
    const N: usize = 64;
    egui::IconData {
        rgba: glass::draw(N),
        width: N as u32,
        height: N as u32,
    }
}

fn main() -> eframe::Result {
    // Libraries are never looked for in the current folder.
    unsafe { windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW([0u16].as_ptr()) };
    crash::install();
    if std::env::args().nth(1).as_deref() == Some("--cli") {
        std::process::exit(cli::main(std::env::args().skip(2)));
    }
    let all: Vec<String> = std::env::args().skip(1).collect();
    let name = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_default();
    if let Some(w) = setup::wish(&name, &all) {
        std::process::exit(setup::run(w));
    }
    match std::env::args().nth(1).as_deref() {
        Some("--register") => {
            let has = |x: &str| std::env::args().any(|a| a == x);
            let ok = install::register(has("--desktop"), has("--autostart"));
            std::process::exit(!ok as i32)
        }
        Some("--quit") => {
            tray::quit_other();
            return Ok(());
        }
        Some("--uninstall") => {
            install::uninstall(all.iter().any(|a| a == "--silent" || a == "/S"));
            return Ok(());
        }
        _ => {}
    }
    let args = args();
    if args.bench {
        bench::all(&args);
        return Ok(());
    }
    if args.mcp {
        mcp::main(&args);
        return Ok(());
    }
    let picture = args.screenshot.is_some();
    // A picture or the demo uses made-up settings, saves nothing and stays apart from a running copy.
    let shot = picture || args.demo;
    if args.demo {
        theme::STEADY_CARET.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if let Some((task, stage)) = args.dialog.as_deref().and_then(pose)
        && let Some(file) = args.screenshot.clone()
    {
        let pose = wizard::Pose {
            stage,
            dark: args.dark,
            file,
        };
        wizard::show(task, env!("CARGO_PKG_VERSION"), |_| Ok(()), Some(pose));
        return Ok(());
    }
    let mut settings = if shot {
        settings::Settings::default()
    } else {
        settings::Settings::load()
    };
    if !shot {
        if settings.always_admin
            && !args.background
            && !shell::elevated()
            && shell::restart_elevated(args.search.as_deref().unwrap_or(""))
        {
            return Ok(());
        }
        // A copy with a connection name of its own is for tests and stands beside the others.
        if !args.new_window && args.pipe.is_none() && !tray::claim(args.replace, args.background) {
            return Ok(());
        }
    }
    let mut options = engine::Options {
        db: settings::db_file(),
        save: true,
        watch: true,
    };
    if shot {
        // A picture only needs something to list; it stays away from the person's own files.
        let win = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
        settings.all_drives = false;
        settings.folders = ["System32", "Fonts", "Media"]
            .iter()
            .map(|d| format!("{win}\\{d}"))
            .collect();
        options = engine::Options {
            db: None,
            save: false,
            watch: false,
        };
    }
    if !args.roots.is_empty() {
        settings.all_drives = false;
        settings.drives.clear();
        settings.folders = args.roots.clone();
        options.db = None;
    }
    if args.dark && shot {
        settings.theme = settings::Theme::Dark;
    }
    let transient = shot || !args.roots.is_empty();
    let engine = engine::Engine::start(settings.clone(), options);
    if args.pipe.is_some() || (!transient && !args.new_window) {
        mcp::serve(engine.clone(), args.pipe.clone());
    }
    let size = if shot {
        [1120.0, 720.0]
    } else {
        settings.window.unwrap_or([1120.0, 720.0])
    };
    let mut vp = egui::ViewportBuilder::default()
        .with_title("Swiftfind")
        .with_inner_size(size)
        .with_min_inner_size([420.0, 240.0])
        .with_decorations(false)
        .with_icon(app_icon());
    if !transient && !args.new_window {
        // The quick search needs a see-through window, which takes this for the first one too.
        vp = vp.with_transparent(true);
    }
    if picture {
        vp = vp
            .with_active(false)
            .with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    let native = eframe::NativeOptions {
        viewport: vp,
        centered: !picture,
        ..Default::default()
    };
    eframe::run_native(
        "Swiftfind",
        native,
        Box::new(move |cc| {
            Ok(Box::new(app::App::new(
                cc, engine, settings, args, transient,
            )))
        }),
    )
}
