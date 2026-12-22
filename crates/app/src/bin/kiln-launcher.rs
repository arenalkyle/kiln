//! Windows only: what the installer's shortcuts start. A GUI program, so no console window ever
//! appears; it starts `kiln-desktop` beside it on a hidden console (see `kiln-desktop`'s
//! `console` module). Elsewhere it does nothing and is not packaged.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let app = std::env::current_exe()?.with_file_name("kiln-desktop.exe");
    std::process::Command::new(app)
        // `console::DETACHED_FLAG`.
        .arg("--detached")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
