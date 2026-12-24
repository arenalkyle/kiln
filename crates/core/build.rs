//! Windows x64: puts the vendored `conpty.dll` and `OpenConsole.exe` (see `vendor/conpty`) where
//! `portable-pty` finds them: next to the built executables, and on the library path that cargo
//! and nextest give to tests and `cargo run`. Without them the system ConPTY is used, which on
//! Windows 10 hides full-screen programs' modes from the emulator, so the wheel does nothing.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

const FILES: [&str; 2] = ["conpty.dll", "OpenConsole.exe"];

/// At `let profile = out`: `OUT_DIR` is somewhere under `<target>/<profile>/build/`.
fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../vendor/conpty");
    let target = |key: &str| env::var(key).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ARCH") != "x86_64" {
        return Ok(());
    }
    let (Some(manifest), Some(out)) = (env::var_os("CARGO_MANIFEST_DIR"), env::var_os("OUT_DIR"))
    else {
        return Err(io::Error::other("not run by cargo"));
    };
    let vendor = PathBuf::from(manifest).join("../../vendor/conpty/x64");
    let out = PathBuf::from(out);

    let linked = out.join("conpty");
    copy_to(&vendor, &linked)?;
    println!("cargo:rustc-link-search=native={}", linked.display());

    let profile = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent);
    match profile {
        Some(dir) => copy_to(&vendor, dir),
        None => Err(io::Error::other("cannot find the profile folder")),
    }
}

fn copy_to(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for name in FILES {
        let (src, dst) = (from.join(name), to.join(name));
        if let Err(e) = fs::copy(&src, &dst) {
            // A running Kiln keeps them open; an identical copy is already there.
            if fs::read(&dst).ok() != Some(fs::read(&src)?) {
                return Err(e);
            }
        }
    }
    Ok(())
}
