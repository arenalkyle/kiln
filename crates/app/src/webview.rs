//! HTML Working Docs in a `wry` webview (ADR-0003, ADR-0004).
//!
//! A helper process, this same binary re-executed with `--webview-window <file>`, owns a `tao`
//! window and event loop on its own main thread. `wry` and `tao` are touched only in that mode:
//! the GPUI process never creates a webview, and nothing starts until a user opens an HTML doc
//! or a Mermaid diagram.
//!
//! A diagram's text is not trusted. Its page ([`diagram_page`]) allows only its own two scripts
//! and loads nothing, and the helper, told so by [`DIAGRAM`], lets the window go nowhere else.
//!
//! An agent's mock-up ([`MOCK`]) is not trusted either. It is served from its own folder over a
//! scheme of its own, with a policy that allows nothing but that folder, so it reaches neither
//! the network, other files nor Kiln. Kiln gives the page no way to call it back. Where the
//! webview takes a proxy (Windows and Linux) it also gets one that leads nowhere, and a profile
//! of its own. On macOS, which takes none, its scripts do not run ([`mock_scripts`]).

use std::borrow::Cow;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use wry::http::{Response, header};

/// Command-line flag handled in `main` before GPUI starts.
pub const FLAG: &str = "--webview-window";
/// Helper flag: exit 0 once the page finished loading (smoke test).
pub const EXIT_ON_LOAD: &str = "--exit-on-load";
/// Helper flag: the file is a diagram page. It may not navigate, and is deleted on close.
pub const DIAGRAM: &str = "--diagram";
/// Helper flag: the file is an agent's mock-up.
pub const MOCK: &str = "--mock";
/// The title a mock-up takes to end a run with [`EXIT_ON_LOAD`] (smoke test).
pub const MOCK_DONE: &str = "kiln-mock-done";

const MOCK_SCHEME: &str = "kiln-mock";
const MOCK_POLICY: &str = "default-src 'none'; script-src 'self' 'unsafe-inline'; \
     style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
     media-src 'self' data: blob:; connect-src 'self'; frame-src 'none'; worker-src 'none'; \
     object-src 'none'; base-uri 'none'; form-action 'none'; webrtc 'block'";
/// Runs in every frame before the page: the ways out that a policy does not cover.
const MOCK_SEAL: &str = "for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', \
     'WebTransport']) { Object.defineProperty(window, name, { value: undefined }); }";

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
    pub mock: bool,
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
        mock: has(MOCK),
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
    match spawn(&path, exit_on_load, Some(DIAGRAM)) {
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
    let root = if s.starts_with('/') { "" } else { "/" };
    format!("file://{root}{}", encode(&s))
}

fn encode(s: &str) -> String {
    let mut out = String::new();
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

/// The text of a URL path without its percent escapes; `None` when that is no UTF-8.
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |b: Option<u8>| (b? as char).to_digit(16);
        let value = digit(bytes.next())? * 16 + digit(bytes.next())?;
        out.push(u8::try_from(value).ok()?);
    }
    String::from_utf8(out).ok()
}

/// The file a mock-up asks for by the path of a URL: one under `root` (canonical) that no link
/// or junction leads to, or none. Each part is checked before the file system sees it, as a
/// path could otherwise name a server or another drive.
fn mock_file(root: &Path, url_path: &str) -> Option<PathBuf> {
    let wanted = decode(url_path.trim_start_matches('/'))?;
    if wanted.contains(['\\', ':']) {
        return None;
    }
    let mut file = root.to_path_buf();
    for part in Path::new(&wanted).components() {
        let Component::Normal(part) = part else {
            return None;
        };
        file.push(part);
        if file.symlink_metadata().ok()?.is_symlink() {
            return None;
        }
    }
    file.is_file().then_some(file)
}

/// Whether a mock-up's scripts run on `os` ([`std::env::consts::OS`]). Not on macOS: its
/// webview takes no proxy, so a script could send what it reads out by asking to connect.
fn mock_scripts(os: &str) -> bool {
    os != "macos"
}

fn content_type(file: &Path) -> &'static str {
    let extension = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    match extension.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// What the mock-up's scheme answers: every response carries the policy.
fn mock_response(root: &Path, url_path: &str) -> Response<Cow<'static, [u8]>> {
    let found = mock_file(root, url_path)
        .and_then(|file| std::fs::read(&file).ok().map(|b| (content_type(&file), b)));
    let (status, kind, body) = match found {
        Some((kind, body)) => (200, kind, body),
        None => (404, "text/plain", Vec::new()),
    };
    let mut response = Response::new(Cow::Owned(body));
    *response.status_mut() = wry::http::StatusCode::from_u16(status).unwrap_or_default();
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, kind),
        (header::CONTENT_SECURITY_POLICY, MOCK_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_DNS_PREFETCH_CONTROL, "off"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, header::HeaderValue::from_static(value));
    }
    response
}

/// Whether a mock-up window may go to `url`: only its own scheme, which Windows spells as a
/// host under `http`.
fn stays_in_mock(url: &str) -> bool {
    url.starts_with(&format!("{MOCK_SCHEME}://page/"))
        || url.starts_with(&format!("http://{MOCK_SCHEME}.page/"))
}

/// Opens `path` in a webview window by launching the helper process.
pub fn spawn_window(path: &Path, exit_on_load: bool) -> Result<Child, String> {
    spawn(path, exit_on_load, None)
}

/// Launches the helper on an agent's mock-up.
pub fn spawn_mock(path: &Path, exit_on_load: bool) -> Result<Child, String> {
    spawn(path, exit_on_load, Some(MOCK))
}

/// Opens a mock-up for a user in its own window.
pub fn open_mock(path: &Path) -> Result<(), String> {
    reap(spawn_mock(path, false)?, None);
    Ok(())
}

fn spawn(path: &Path, exit_on_load: bool, mode: Option<&str>) -> Result<Child, String> {
    let path = path
        .canonicalize()
        .map_err(|e| format!("no such file: {}: {e}", path.display()))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.arg(FLAG).arg(&path);
    if exit_on_load {
        cmd.arg(EXIT_ON_LOAD);
    }
    if let Some(mode) = mode {
        cmd.arg(mode);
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
    let (exit_on_load, diagram, mock) = (args.exit_on_load, args.diagram, args.mock);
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
    let mut context =
        mock.then(|| wry::WebContext::new(Some(std::env::temp_dir().join("kiln-mock-webview"))));
    let url = if mock {
        format!("{MOCK_SCHEME}://page/{}", encode(&name))
    } else {
        file_url(path)
    };
    let scripts = !mock || mock_scripts(std::env::consts::OS);
    let builder = match &mut context {
        Some(context) => WebViewBuilder::new_with_web_context(context),
        None => WebViewBuilder::new(),
    };
    let mut builder = builder
        .with_url(url)
        .with_on_page_load_handler(move |ev, _| {
            let ends = !diagram && (!mock || !scripts);
            if exit_on_load && ends && matches!(ev, PageLoadEvent::Finished) {
                let _ = proxy.send_event(true);
            }
        });
    if mock {
        let root = path
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .expect("the mock-up's folder");
        builder = builder
            .with_custom_protocol(MOCK_SCHEME.to_owned(), move |_, request| {
                mock_response(&root, request.uri().path())
            })
            .with_initialization_script_for_main_only(MOCK_SEAL, false)
            .with_navigation_handler(|url| stays_in_mock(&url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_document_title_changed_handler(move |title| {
                if exit_on_load && title == MOCK_DONE {
                    let _ = title_proxy.send_event(true);
                }
            });
        if !scripts {
            builder = builder.with_javascript_disabled();
        }
        #[cfg(target_os = "windows")]
        {
            use wry::WebViewBuilderExtWindows;
            builder = builder.with_additional_browser_args(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
                 --proxy-server=http://127.0.0.1:9 --proxy-bypass-list=<-loopback> \
                 --force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            );
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            builder = builder.with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint {
                host: "127.0.0.1".to_owned(),
                port: "9".to_owned(),
            }));
        }
    } else if diagram {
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
        let _keep = (&webview, &context);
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
                mock: false,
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
    fn a_mock_up_reads_only_its_own_folder_and_is_served_with_the_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("mock");
        std::fs::create_dir_all(folder.join("img")).unwrap();
        std::fs::write(folder.join("a b.html"), "<p>x</p>").unwrap();
        std::fs::write(folder.join("img").join("p.png"), "png").unwrap();
        std::fs::write(tmp.path().join("secret.txt"), "s").unwrap();
        let root = folder.canonicalize().unwrap();

        for ok in ["/a%20b.html", "/img/p.png"] {
            let response = mock_response(&root, ok);
            assert_eq!(response.status(), 200, "{ok}");
            let policy = &response.headers()[header::CONTENT_SECURITY_POLICY];
            assert_eq!(policy, MOCK_POLICY);
        }
        let outside = encode(&tmp.path().join("secret.txt").to_string_lossy());
        for bad in [
            "/../secret.txt",
            "/%2e%2e%2fsecret.txt",
            "/img",
            "/none",
            "/%zz",
        ] {
            assert_eq!(mock_response(&root, bad).status(), 404, "{bad}");
        }
        assert_eq!(mock_response(&root, &format!("/{outside}")).status(), 404);
    }

    #[test]
    fn a_mock_up_path_names_no_server_drive_or_stream() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("img")).unwrap();
        std::fs::write(tmp.path().join("img").join("p.png"), "png").unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let inside = encode(&root.join("img").join("p.png").to_string_lossy());

        assert!(mock_file(&root, "/img/p.png").is_some());
        for bad in [
            "/%5C%5Cserver%5Cshare%5Cp.png",
            "/%2F%2Fserver%2Fshare%2Fp.png",
            "/%5C%5C%3F%5CUNC%5Cserver%5Cshare",
            "/img%5Cp.png",
            "/C%3A%2Fp.png",
            "/img/p.png%3A%3A$DATA",
            &format!("/{inside}"),
        ] {
            assert!(mock_file(&root, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_mock_up_reads_nothing_through_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let (folder, outside) = (tmp.path().join("mock"), tmp.path().join("outside"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "s").unwrap();
        let link = folder.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        // A junction, which unlike a symbolic link needs no right to make.
        #[cfg(windows)]
        assert!(
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .args([&link, &outside])
                .output()
                .unwrap()
                .status
                .success()
        );
        let root = folder.canonicalize().unwrap();

        // Not read through here: some Windows setups follow no junction an ordinary user made.
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert!(mock_file(&root, "/link/secret.txt").is_none());
    }

    #[test]
    fn a_mock_up_runs_no_scripts_on_macos() {
        assert!(!mock_scripts("macos"));
        assert!(mock_scripts("windows") && mock_scripts("linux"));
    }

    #[test]
    fn a_mock_up_window_leaves_its_scheme_for_nothing() {
        assert!(stays_in_mock("kiln-mock://page/a.html"));
        assert!(stays_in_mock("http://kiln-mock.page/a.html#x"));
        for away in [
            "https://example.com/",
            "http://127.0.0.1:1/",
            "file:///etc/passwd",
            "http://kiln-mock.page.example.com/",
            "mailto:a@example.com",
        ] {
            assert!(!stays_in_mock(away), "{away}");
        }
        assert!(MOCK_POLICY.starts_with("default-src 'none'") && !MOCK_POLICY.contains("http"));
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
