//! On-demand `wry` webview for an HTML file.
//!
//! Approach: a separate helper process (this same binary re-executed with
//! `--webview-window <file>`) owns a `tao` window and event loop on its own main
//! thread. Nothing webview-related exists in the GPUI process until
//! [`spawn_window`] runs, and the OS webview runtime (WebView2 / WebKit) is only
//! started inside that helper. See the README for why not a child webview.

use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _, Result};

/// Command-line flag handled in `main` before GPUI starts.
pub const FLAG: &str = "--webview-window";
/// Helper flag: exit 0 once the page finished loading (smoke test).
pub const EXIT_ON_LOAD: &str = "--exit-on-load";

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
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Opens `path` in a webview window by launching the helper process.
pub fn spawn_window(path: &Path, exit_on_load: bool) -> Result<Child> {
    let path = path
        .canonicalize()
        .with_context(|| format!("no such file: {}", path.display()))?;
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg(FLAG).arg(&path);
    if exit_on_load {
        cmd.arg(EXIT_ON_LOAD);
    }
    Ok(cmd.spawn()?)
}

/// Waits for a helper to exit successfully within `timeout`, killing it otherwise.
pub fn wait_ok(child: &mut Child, timeout: Duration) -> Result<()> {
    let end = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            bail!("webview helper failed: {status}");
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            bail!("webview helper timed out");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Runs the webview window until closed. Never returns on success (the event
/// loop exits the process). Must be called on the process's main thread.
pub fn run_window(path: &Path, exit_on_load: bool) -> ! {
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::window::WindowBuilder;
    use wry::{PageLoadEvent, WebViewBuilder};

    let event_loop = EventLoopBuilder::<()>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Kiln spike: HTML")
        .build(&event_loop)
        .expect("window");
    let url = file_url(path);
    let builder = WebViewBuilder::new()
        .with_url(url)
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
}
