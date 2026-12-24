//! Windows only: what the installer's shortcuts start. A GUI program, so no console window ever
//! appears; it starts `kiln-desktop` beside it on a hidden console (see `kiln-desktop`'s
//! `console` module). Elsewhere it does nothing and is not packaged.

#![cfg_attr(windows, windows_subsystem = "windows")]

/// At `.arg("--detached")`: `console::DETACHED_FLAG`.
#[cfg(windows)]
#[allow(unsafe_code)]
fn main() -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let app = std::env::current_exe()?.with_file_name("kiln-desktop.exe");
    let child = std::process::Command::new(app)
        .arg("--detached")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    // The shortcut gave this process the right to the foreground; pass it on, so that a second
    // start can hand it to the Kiln that already runs.
    // SAFETY: takes a plain process id and touches no memory of ours.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id());
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
