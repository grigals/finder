//! Links the icon, version details and manifest into the program.
//! The resource file is written here directly, so no resource compiler is needed.
#![allow(
    clippy::unwrap_used,
    reason = "a build script stops the build by panicking"
)]
use std::path::{Path, PathBuf};

#[path = "src/glass.rs"]
mod glass;

fn main() {
    for f in [
        "build.rs",
        "src/glass.rs",
        "swiftfind.manifest",
        "vendor/toolchain/extra",
        "src/bin/sfind.rs",
    ] {
        println!("cargo:rerun-if-changed={f}");
    }
    // The updater's home repository, set by the shared CI from appkit.toml.
    println!("cargo:rerun-if-env-changed=APP_REPO");
    let here = PathBuf::from(var("CARGO_MANIFEST_DIR"));
    // The compiler kept in vendor/ doesn't ship the graphics import library; it sits next to it.
    let dir = here.join("vendor/toolchain/extra");
    if var("CARGO_CFG_TARGET_ENV") == "gnu" && dir.exists() {
        println!("cargo:rustc-link-search=native={}", dir.display());
    }
    sfind(&here, &dir);
    if var("CARGO_CFG_TARGET_OS") == "windows" {
        let res = Path::new(&var("OUT_DIR")).join("swiftfind.res");
        std::fs::write(&res, resources(&here)).unwrap();
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}

/// The console search, carried inside swiftfind.exe so the program can install it. It uses only the standard
/// library, so rustc builds it directly, for the same target and with the same linker as the program.
fn sfind(here: &Path, gnu_libs: &Path) {
    let out = Path::new(&var("OUT_DIR")).join("sfind.exe");
    let mut c = std::process::Command::new(var("RUSTC"));
    c.arg(here.join("src/bin/sfind.rs"))
        .args(["--edition", "2024", "--crate-name", "sfind", "--target"])
        .arg(var("TARGET"))
        .args([
            "-C",
            "opt-level=3",
            "-C",
            "panic=abort",
            "-C",
            "strip=symbols",
        ])
        .args(["-C", "target-feature=+crt-static", "-o"])
        .arg(&out);
    // The same flags as the program, so a linker chosen in .cargo/config.toml is used here too.
    c.args(
        var("CARGO_ENCODED_RUSTFLAGS")
            .split('\x1f')
            .filter(|f| !f.is_empty()),
    );
    let linker = var("RUSTC_LINKER");
    if !linker.is_empty() {
        c.arg(format!("-Clinker={linker}"));
    }
    if gnu_libs.exists() {
        c.arg("-L").arg(gnu_libs);
    }
    let built = c.status().is_ok_and(|s| s.success());
    if !built {
        // Checking the code from Linux can't link a Windows program; the tests notice the empty file.
        if cfg!(windows) {
            panic!("build.rs: could not compile src/bin/sfind.rs");
        }
        std::fs::write(&out, b"").unwrap();
    }
}

fn var(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn resources(here: &Path) -> Vec<u8> {
    // Every .res file starts with an empty entry.
    let mut out = vec![];
    entry(&mut out, 0, 0, 0, &[]);
    let sizes = [16usize, 20, 24, 32, 40, 48, 64, 256];
    let mut group = vec![0, 0, 1, 0];
    group.extend((sizes.len() as u16).to_le_bytes());
    for (k, &n) in sizes.iter().enumerate() {
        let image = dib(n);
        let side = if n == 256 { 0 } else { n as u8 };
        group.extend([side, side, 0, 0, 1, 0, 32, 0]);
        group.extend((image.len() as u32).to_le_bytes());
        group.extend((k as u16 + 1).to_le_bytes());
        entry(&mut out, 3, k as u16 + 1, 0x409, &image);
    }
    entry(&mut out, 14, 1, 0x409, &group);
    entry(&mut out, 16, 1, 0x409, &version());
    entry(
        &mut out,
        24,
        1,
        0x409,
        &std::fs::read(here.join("swiftfind.manifest")).unwrap(),
    );
    out
}

fn entry(out: &mut Vec<u8>, kind: u16, id: u16, lang: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for v in [0xFFFF, kind, 0xFFFF, id] {
        out.extend(v.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    out.extend(0x1030u16.to_le_bytes());
    out.extend(lang.to_le_bytes());
    out.extend([0; 8]);
    out.extend(data);
    pad(out);
}

fn pad(b: &mut Vec<u8>) {
    b.resize(b.len().next_multiple_of(4), 0);
}

/// An icon image: header, pixels from the bottom up, then an unused mask.
fn dib(n: usize) -> Vec<u8> {
    let rgba = glass::draw(n);
    let mut b = vec![];
    for v in [
        40,
        n as u32,
        2 * n as u32,
        1 | 32 << 16,
        0,
        (n * n * 4) as u32,
        0,
        0,
        0,
        0,
    ] {
        b.extend(v.to_le_bytes());
    }
    for row in rgba.chunks_exact(n * 4).rev() {
        for p in row.as_chunks::<4>().0 {
            b.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    b.resize(b.len() + n.div_ceil(32) * 4 * n, 0);
    b
}

/// One block of the version resource.
fn block(key: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; 6];
    b.extend(utf16(key));
    pad(&mut b);
    b.extend(value);
    for c in children {
        pad(&mut b);
        b.extend(c);
    }
    let units = if text { value.len() / 2 } else { value.len() };
    let len = b.len() as u16;
    b[..2].copy_from_slice(&len.to_le_bytes());
    b[2..4].copy_from_slice(&(units as u16).to_le_bytes());
    b[4] = text as u8;
    b
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn version() -> Vec<u8> {
    let n = |k: &str| var(k).parse::<u32>().unwrap_or(0);
    let hi = n("CARGO_PKG_VERSION_MAJOR") << 16 | n("CARGO_PKG_VERSION_MINOR");
    let lo = n("CARGO_PKG_VERSION_PATCH") << 16;
    let fixed: Vec<u8> = [
        0xFEEF_04BD,
        0x10000,
        hi,
        lo,
        hi,
        lo,
        0x3F,
        0,
        0x40004,
        1,
        0,
        0,
        0,
    ]
    .iter()
    .flat_map(|v: &u32| v.to_le_bytes())
    .collect();
    let v = var("CARGO_PKG_VERSION");
    let text = [
        ("CompanyName", "Swiftfind contributors"),
        ("FileDescription", "Swiftfind"),
        ("FileVersion", &v),
        ("InternalName", "swiftfind"),
        (
            "LegalCopyright",
            "Copyright (c) 2026 Swiftfind contributors. MIT License.",
        ),
        ("OriginalFilename", "swiftfind.exe"),
        ("ProductName", "Swiftfind"),
        ("ProductVersion", &v),
    ]
    .map(|(k, v)| block(k, true, &utf16(v), &[]));
    let strings = block(
        "StringFileInfo",
        true,
        &[],
        &[block("040904B0", true, &[], &text)],
    );
    let vars = block(
        "VarFileInfo",
        true,
        &[],
        &[block("Translation", false, &[0x09, 0x04, 0xB0, 0x04], &[])],
    );
    block("VS_VERSION_INFO", false, &fixed, &[strings, vars])
}
