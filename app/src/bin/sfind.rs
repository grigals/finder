//! The command line search: starts `swiftfind.exe` beside this program and passes on what it prints.
//! A windowed program has no console of its own, so it can't do this itself.
use std::process::{Command, Stdio, exit};

fn main() {
    let exe = std::env::current_exe()
        .map(|p| p.with_file_name("swiftfind.exe"))
        .unwrap_or_default();
    let child = Command::new(&exe)
        .arg("--cli")
        .args(std::env::args_os().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        eprintln!("swiftfind.exe must be in the same folder as this program");
        exit(2);
    };
    // Both were asked for as pipes above, so both are there.
    let (Some(mut errors), Some(mut out)) = (child.stderr.take(), child.stdout.take()) else {
        exit(2);
    };
    let t = std::thread::spawn(move || std::io::copy(&mut errors, &mut std::io::stderr()));
    if std::io::copy(&mut out, &mut std::io::stdout()).is_err() {
        let _ = child.kill();
    }
    let _ = t.join();
    exit(child.wait().ok().and_then(|s| s.code()).unwrap_or(2));
}
