//! Windows: Kiln must not live in a visible console window, because closing that window kills it.
//!
//! The binary stays a console program: it also runs inside Kiln's own terminals
//! (`--review-exec`, the smoke children), and a GUI-subsystem process started in a pseudoconsole
//! gets no console at all. Instead the app restarts itself on a console without a window when it
//! is the only owner of its console (Explorer, a pinned taskbar item). Every console program it
//! starts inherits that hidden console, so none of them opens a window. The installer's shortcuts
//! go through `kiln-launcher`, which skips even the first window.

/// Marks a process that already runs on a hidden console, so it never restarts again.
/// `kiln-launcher` passes it too.
pub const DETACHED_FLAG: &str = "--detached";

/// Only a plain start restarts: any flag means a tool or test is reading this process.
fn should_relaunch(args: &[String], console_processes: u32) -> bool {
    args.len() == 1 && console_processes == 1
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn console_processes() -> u32 {
    let mut ids = [0u32; 2];
    // SAFETY: the buffer is valid for the length passed; a longer list only returns its count.
    unsafe { windows_sys::Win32::System::Console::GetConsoleProcessList(ids.as_mut_ptr(), 2) }
}

/// Exits this process after starting its hidden twin. Returns when no restart is wanted, or when
/// it failed (then Kiln runs on with its console window).
///
/// At `allow_foreground(twin.id());`: So that it may in turn hand the foreground to a Kiln that
/// already runs.
#[cfg(windows)]
pub fn leave_own_console(args: &[String]) {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !should_relaunch(args, console_processes()) {
        return;
    }
    let started = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .arg(DETACHED_FLAG)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    });
    if let Ok(twin) = started {
        allow_foreground(twin.id());
        std::process::exit(0);
    }
}

/// Lets process `pid` bring its window to the front. Does nothing unless this process may.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn allow_foreground(pid: u32) {
    // SAFETY: takes a plain process id and touches no memory of ours.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
    }
}

/// Puts this process under the identity of the installer's Start menu shortcut, so that its
/// taskbar button, pins and notifications are Kiln's.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn adopt_app_id(id: &str) {
    let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
    // SAFETY: a NUL-terminated UTF-16 string that outlives the call, which copies it.
    unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(wide.as_ptr());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At `assert!(!should_relaunch(&plain, 2));`: Started from a shell or `cargo run`, or without
    /// a console.
    #[test]
    fn only_a_plain_start_that_owns_its_console_restarts() {
        let plain = vec!["kiln-desktop".to_owned()];
        assert!(should_relaunch(&plain, 1));
        assert!(!should_relaunch(&plain, 2));
        assert!(!should_relaunch(&plain, 0));
        for flag in [DETACHED_FLAG, "--smoke"] {
            let args = vec!["kiln-desktop".to_owned(), flag.to_owned()];
            assert!(!should_relaunch(&args, 1));
        }
    }
}
