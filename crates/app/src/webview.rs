//! HTML Working Docs in a `wry` webview (ADR-0003, ADR-0004).
//!
//! A helper process, this same binary re-executed with `--webview-window <file>`, owns a `tao`
//! window and event loop on its own main thread. `wry` and `tao` are touched only in that mode:
//! the GPUI process never creates a webview, and nothing starts until a user opens an HTML doc.

use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Command-line flag handled in `main` before GPUI starts.
pub const FLAG: &str = "--webview-window";
/// Helper flag: exit 0 once the page finished loading (smoke test).
pub const EXIT_ON_LOAD: &str = "--exit-on-load";

/// The file path given after [`FLAG`], and whether [`EXIT_ON_LOAD`] was passed.
pub fn helper_args(args: &[String]) -> Option<(String, bool)> {
    let i = args.iter().position(|a| a == FLAG)?;
    let path = args.get(i + 1).filter(|a| !a.starts_with("--"))?.clone();
    Some((path, args.iter().any(|a| a == EXIT_ON_LOAD)))
}

/// `file://` URL for a local path (percent-encodes what a URL needs).
pub fn file_url(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
    // Strip the Windows verbatim prefix from canonicalized paths.
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let mut out = String::from("file://");
    if !s.starts_with('/') {
        out.push('/');
    }
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Opens `path` in a webview window by launching the helper process.
pub fn spawn_window(path: &Path, exit_on_load: bool) -> Result<Child, String> {
    let path = path
        .canonicalize()
        .map_err(|e| format!("no such file: {}: {e}", path.display()))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg(FLAG).arg(&path);
    if exit_on_load {
        cmd.arg(EXIT_ON_LOAD);
    }
    cmd.spawn().map_err(|e| e.to_string())
}

/// Opens an HTML doc for a user: spawns the helper and reaps it when its window closes.
pub fn open(path: &Path) -> Result<(), String> {
    let mut child = spawn_window(path, false)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Waits for a helper to exit successfully within `timeout`, killing it otherwise.
pub fn wait_ok(child: &mut Child, timeout: Duration) -> Result<(), String> {
    let end = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if status.success() {
                Ok(())
            } else {
                Err(format!("webview helper failed: {status}"))
            };
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("webview helper timed out".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Runs the webview window until closed. Never returns (the event loop exits the process).
/// Must be called on the process's main thread.
pub fn run_window(path: &Path, exit_on_load: bool) -> ! {
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::window::WindowBuilder;
    use wry::{PageLoadEvent, WebViewBuilder};

    let event_loop = EventLoopBuilder::<()>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let title = path.file_name().map_or_else(
        || "Working Doc".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let window = WindowBuilder::new()
        .with_title(format!("Kiln: {title}"))
        .build(&event_loop)
        .expect("window");
    let builder = WebViewBuilder::new()
        .with_url(file_url(path))
        .with_on_page_load_handler(move |ev, _| {
            if exit_on_load && matches!(ev, PageLoadEvent::Finished) {
                let _ = proxy.send_event(());
            }
        });
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let webview = builder.build(&window).expect("webview");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().expect("gtk vbox");
        builder.build_gtk(vbox).expect("webview")
    };
    let deadline = Instant::now() + Duration::from_secs(40);
    event_loop.run(move |event, _, flow| {
        let _keep = &webview;
        *flow = if exit_on_load {
            ControlFlow::WaitUntil(deadline)
        } else {
            ControlFlow::Wait
        };
        match event {
            Event::UserEvent(()) => {
                println!("ok: webview page loaded");
                std::process::exit(0);
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) if exit_on_load => {
                eprintln!("webview page load timed out");
                std::process::exit(2);
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            _ => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn file_urls() {
        assert_eq!(
            file_url(&PathBuf::from("/tmp/a b.html")),
            "file:///tmp/a%20b.html"
        );
        assert_eq!(
            file_url(&PathBuf::from(r"C:\Users\me\x#.html")),
            "file:///C:/Users/me/x%23.html"
        );
        assert_eq!(
            file_url(&PathBuf::from(r"\\?\C:\a\b.html")),
            "file:///C:/a/b.html"
        );
    }

    #[test]
    fn helper_args_are_parsed() {
        let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(helper_args(&a(&["kiln", "--smoke"])), None);
        assert_eq!(helper_args(&a(&["kiln", "--webview-window"])), None);
        assert_eq!(
            helper_args(&a(&["kiln", "--webview-window", "/x/a.html"])),
            Some(("/x/a.html".into(), false))
        );
        assert_eq!(
            helper_args(&a(&[
                "kiln",
                "--webview-window",
                "/x/a.html",
                "--exit-on-load"
            ])),
            Some(("/x/a.html".into(), true))
        );
    }
}
