//! HTML Working Docs in a `wry` webview (ADR-0003, ADR-0004).
//!
//! A helper process, this same binary re-executed with `--webview-window <file>`, owns a `tao`
//! window and event loop on its own main thread. `wry` and `tao` are touched only in that mode:
//! the GPUI process never creates a webview, and nothing starts until a user opens an HTML doc
//! or a Mermaid diagram.
//!
//! A diagram's text is not trusted. Its page ([`diagram_page`]) allows only its own two scripts
//! and loads nothing, and the helper, told so by [`DIAGRAM`], lets the window go nowhere else.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Command-line flag handled in `main` before GPUI starts.
pub const FLAG: &str = "--webview-window";
/// Helper flag: exit 0 once the page finished loading (smoke test).
pub const EXIT_ON_LOAD: &str = "--exit-on-load";
/// Helper flag: the file is a diagram page. It may not navigate, and is deleted on close.
pub const DIAGRAM: &str = "--diagram";

/// One pinned version, see `vendor/mermaid/README.md`.
const MERMAID: &str = include_str!("../../../vendor/mermaid/mermaid.min.js");
/// The titles a diagram page takes once Mermaid has answered.
const DRAWN: &str = "kiln-diagram-drawn";
const FAILED: &str = "kiln-diagram-failed";

/// What the helper process was asked to show.
#[derive(Debug, PartialEq, Eq)]
pub struct HelperArgs {
    pub path: String,
    pub exit_on_load: bool,
    pub diagram: bool,
}

/// The file path given after [`FLAG`], and the flags passed with it.
pub fn helper_args(args: &[String]) -> Option<HelperArgs> {
    let i = args.iter().position(|a| a == FLAG)?;
    let path = args.get(i + 1).filter(|a| !a.starts_with("--"))?.clone();
    let has = |flag| args.iter().any(|a| a == flag);
    Some(HelperArgs {
        path,
        exit_on_load: has(EXIT_ON_LOAD),
        diagram: has(DIAGRAM),
    })
}

/// The page that draws `source`. The text goes in as a JSON string without `<`, so nothing in
/// it ends the element it is in; the policy allows no script but those carrying `nonce`, and no
/// request at all.
pub fn diagram_page(source: &str, dark: bool, nonce: &str) -> String {
    let data = serde_json::Value::from(source)
        .to_string()
        .replace('<', "\\u003c");
    let (theme, ground, text) = if dark {
        ("dark", "#1e1e1e", "#e0e0e0")
    } else {
        ("default", "#ffffff", "#202020")
    };
    format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'">
<meta http-equiv="x-dns-prefetch-control" content="off">
<title>Diagram</title>
<style>body{{margin:16px;background:{ground};color:{text};font-family:sans-serif}}#out{{white-space:pre-wrap}}</style>
</head><body><div id="out"></div>
<script type="application/json" id="source">{data}</script>
<script nonce="{nonce}">{MERMAID}</script>
<script nonce="{nonce}">
(async () => {{
  const out = document.getElementById("out");
  try {{
    mermaid.initialize({{ startOnLoad: false, securityLevel: "strict", theme: "{theme}", suppressErrorRendering: true }});
    const source = JSON.parse(document.getElementById("source").textContent);
    out.innerHTML = (await mermaid.render("kiln-diagram", source)).svg;
    document.title = "{DRAWN}";
  }} catch (error) {{
    out.textContent = String((error && error.message) || error);
    document.title = "{FAILED}";
  }}
}})();
</script>
</body></html>
"#
    )
}

/// Writes the page for `source` to a new temporary file, which the helper deletes.
fn write_diagram(source: &str, dark: bool) -> std::io::Result<PathBuf> {
    let nonce = format!("{:016x}", RandomState::new().build_hasher().finish());
    let mut file = tempfile::Builder::new()
        .prefix("kiln-diagram-")
        .suffix(".html")
        .tempfile()?;
    file.write_all(diagram_page(source, dark, &nonce).as_bytes())?;
    file.into_temp_path().keep().map_err(|e| e.error)
}

/// Launches the helper on a new diagram page.
pub fn spawn_diagram(source: &str, dark: bool, exit_on_load: bool) -> Result<Child, String> {
    start_diagram(source, dark, exit_on_load).map(|(child, _)| child)
}

/// The helper and the page it was given.
fn start_diagram(source: &str, dark: bool, exit_on_load: bool) -> Result<(Child, PathBuf), String> {
    let path = write_diagram(source, dark).map_err(|e| format!("cannot write the diagram: {e}"))?;
    match spawn(&path, exit_on_load, true) {
        Ok(child) => Ok((child, path)),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

/// Opens a diagram for a user in its own window.
pub fn open_diagram(source: &str, dark: bool) -> Result<(), String> {
    let (child, page) = start_diagram(source, dark, false)?;
    reap(child, Some(page));
    Ok(())
}

/// A diagram window stays on its page: only `page` itself, whatever the fragment.
fn stays_on(url: &str, page: &str) -> bool {
    let url = url.split(['#', '?']).next().unwrap_or_default();
    url.starts_with("file:") && url.rsplit('/').next() == Some(page)
}

/// `file://` URL for a local path (percent-encodes what a URL needs).
///
/// At `if let Some(rest) = s.strip_prefix("`: Strip the Windows verbatim prefix from canonicalized
/// paths.
pub fn file_url(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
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
    spawn(path, exit_on_load, false)
}

fn spawn(path: &Path, exit_on_load: bool, diagram: bool) -> Result<Child, String> {
    let path = path
        .canonicalize()
        .map_err(|e| format!("no such file: {}: {e}", path.display()))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg(FLAG).arg(&path);
    if exit_on_load {
        cmd.arg(EXIT_ON_LOAD);
    }
    if diagram {
        cmd.arg(DIAGRAM);
    }
    cmd.spawn().map_err(|e| e.to_string())
}

/// Opens an HTML doc for a user: spawns the helper and reaps it when its window closes.
pub fn open(path: &Path) -> Result<(), String> {
    reap(spawn_window(path, false)?, None);
    Ok(())
}

/// `temporary` is removed once the helper is gone, in case it died before doing so itself.
fn reap(mut child: Child, temporary: Option<PathBuf>) {
    std::thread::spawn(move || {
        let _ = child.wait();
        if let Some(page) = temporary {
            let _ = std::fs::remove_file(page);
        }
    });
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
/// Must be called on the process's main thread. With `exit_on_load`, a diagram page counts as
/// loaded once Mermaid drew it, and fails when Mermaid refused it.
pub fn run_window(args: &HelperArgs) -> ! {
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::window::WindowBuilder;
    use wry::{NewWindowResponse, PageLoadEvent, WebViewBuilder};

    let path = Path::new(&args.path);
    let (exit_on_load, diagram) = (args.exit_on_load, args.diagram);
    let event_loop = EventLoopBuilder::<bool>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let name = path.file_name().map_or_else(
        || "Working Doc".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let title = if diagram { "Diagram" } else { &name };
    let window = WindowBuilder::new()
        .with_title(format!("Kiln: {title}"))
        .build(&event_loop)
        .expect("window");
    let title_proxy = proxy.clone();
    let mut builder = WebViewBuilder::new()
        .with_url(file_url(path))
        .with_on_page_load_handler(move |ev, _| {
            if exit_on_load && !diagram && matches!(ev, PageLoadEvent::Finished) {
                let _ = proxy.send_event(true);
            }
        });
    if diagram {
        let page = name.clone();
        builder = builder
            .with_navigation_handler(move |url| stays_on(&url, &page))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_document_title_changed_handler(move |title| {
                if exit_on_load && (title == DRAWN || title == FAILED) {
                    let _ = title_proxy.send_event(title == DRAWN);
                }
            });
    }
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
    let temporary = diagram.then(|| path.to_path_buf());
    let discard = move || {
        if let Some(page) = &temporary {
            let _ = std::fs::remove_file(page);
        }
    };
    event_loop.run(move |event, _, flow| {
        let _keep = &webview;
        *flow = if exit_on_load {
            ControlFlow::WaitUntil(deadline)
        } else {
            ControlFlow::Wait
        };
        match event {
            Event::UserEvent(true) => {
                discard();
                println!("ok: webview page loaded");
                std::process::exit(0);
            }
            Event::UserEvent(false) => {
                discard();
                eprintln!("the diagram was not drawn");
                std::process::exit(3);
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) if exit_on_load => {
                discard();
                eprintln!("webview page load timed out");
                std::process::exit(2);
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                discard();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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
        let want = |exit_on_load, diagram| {
            Some(HelperArgs {
                path: "/x/a.html".into(),
                exit_on_load,
                diagram,
            })
        };
        let base = ["kiln", "--webview-window", "/x/a.html"];
        assert_eq!(helper_args(&a(&base)), want(false, false));
        let all = [&base[..], &["--exit-on-load", "--diagram"]].concat();
        assert_eq!(helper_args(&a(&all)), want(true, true));
    }

    #[test]
    fn diagram_text_cannot_leave_its_element() {
        let source = "graph TD\n  A[\"</script><script>alert(1)</SCRIPT><!--\"]";
        let page = diagram_page(source, false, "n");
        let open = r#"<script type="application/json" id="source">"#;
        let data = page.split(open).nth(1).unwrap();
        let data = data.split("</script>").next().unwrap();
        assert!(!data.contains('<'));
        assert_eq!(serde_json::from_str::<String>(data).unwrap(), source);
        assert_eq!(page.matches("alert(1)").count(), 1);
    }

    /// At `let lower = MERMAID.to_ascii_lowercase();`: Nothing is referred to by address, and the
    /// library cannot end its own element.
    #[test]
    fn diagram_page_has_the_policy() {
        let page = diagram_page("graph TD", true, "abc");
        assert!(page.contains(
            "content=\"default-src 'none'; script-src 'nonce-abc'; style-src 'unsafe-inline'; \
             img-src data:; font-src data:; base-uri 'none'; form-action 'none'\""
        ));
        assert!(page.contains(r#"securityLevel: "strict""#) && page.contains(r#"theme: "dark""#));
        let lower = MERMAID.to_ascii_lowercase();
        assert!(!lower.contains("</script") && !lower.contains("<!--"));
        assert_eq!(page.matches("<script nonce=\"abc\">").count(), 2);
    }

    #[test]
    fn a_diagram_window_goes_nowhere_else() {
        let page = "kiln-diagram-a1.html";
        assert!(stays_on("file:///tmp/kiln-diagram-a1.html", page));
        assert!(stays_on("file:///tmp/kiln-diagram-a1.html#x", page));
        assert!(!stays_on("file:///etc/passwd", page));
        assert!(!stays_on("https://example.com/kiln-diagram-a1.html", page));
        assert!(!stays_on("about:blank", page));
    }

    #[test]
    fn a_diagram_page_is_written_to_a_new_file() {
        let a = write_diagram("graph TD", false).unwrap();
        let b = write_diagram("graph TD", false).unwrap();
        assert_ne!(a, b);
        assert!(std::fs::read_to_string(&a).unwrap().contains("graph TD"));
        for path in [a, b] {
            std::fs::remove_file(path).unwrap();
        }
    }
}
