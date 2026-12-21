//! Launches a Chromium-family browser with a debug port and streams its page
//! over the DevTools Protocol (screencast frames out, input events in).

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context as _, Result};
use gpui::RenderImage;
use serde_json::{json, Value};
use tungstenite::{stream::MaybeTlsStream, Message};

use crate::cdp::{self, FrameMeta, Incoming};

/// Finds a Chromium-family browser: `KILN_CHROME`, else well-known install
/// paths for Chrome, Edge and Chromium on this OS.
pub fn find_browser() -> Option<PathBuf> {
    pick_browser(std::env::var("KILN_CHROME").ok(), candidate_paths())
}

fn pick_browser(over: Option<String>, candidates: Vec<PathBuf>) -> Option<PathBuf> {
    if let Some(o) = over.filter(|o| !o.is_empty()) {
        let p = PathBuf::from(o);
        return p.is_file().then_some(p);
    }
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(target_os = "windows")]
fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(var) {
            let base = PathBuf::from(base);
            out.push(base.join(r"Google\Chrome\Application\chrome.exe"));
            out.push(base.join(r"Microsoft\Edge\Application\msedge.exe"));
            out.push(base.join(r"Chromium\Application\chrome.exe"));
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn candidate_paths() -> Vec<PathBuf> {
    [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ]
    .iter()
    .map(PathBuf::from)
    .collect()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn candidate_paths() -> Vec<PathBuf> {
    [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
    ]
    .iter()
    .filter_map(|n| which::which(n).ok())
    .collect()
}

/// Command-line arguments for the browser.
pub fn browser_args(user_data_dir: &Path, headless: bool, no_sandbox: bool) -> Vec<String> {
    let mut a = vec![
        "--remote-debugging-port=0".to_string(),
        format!("--user-data-dir={}", user_data_dir.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-background-networking".into(),
        "--window-size=1280,800".into(),
    ];
    if headless {
        a.push("--headless=new".into());
    }
    if no_sandbox {
        a.push("--no-sandbox".into());
    }
    a.push("about:blank".into());
    a
}

type SharedChild = Arc<Mutex<Child>>;

static LIVE: Mutex<Vec<SharedChild>> = Mutex::new(Vec::new());

fn kill_child(child: &SharedChild) {
    let Ok(mut c) = child.lock() else { return };
    #[cfg(target_os = "windows")]
    {
        // The browser spawns helper processes; take the whole tree down.
        let _ = Command::new("taskkill")
            .args(["/PID", &c.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = c.kill();
    let _ = c.wait();
}

/// Kills every browser this process launched (call on app exit).
pub fn kill_all() {
    let all = std::mem::take(&mut *LIVE.lock().unwrap_or_else(|e| e.into_inner()));
    for c in all {
        kill_child(&c);
    }
}

/// A launched browser process with its temp profile.
pub struct Browser {
    child: SharedChild,
    _dir: tempfile::TempDir,
    pub port: u16,
    pub ws_path: String,
    pub headless: bool,
}

impl Browser {
    /// Launches headless; if that yields no debug port, retries headed.
    pub fn launch_with_fallback(exe: &Path, headed: bool) -> Result<Browser> {
        if headed {
            return Self::launch(exe, false);
        }
        match Self::launch(exe, true) {
            Ok(b) => Ok(b),
            Err(e) => {
                log::warn!("headless launch failed ({e:#}); retrying headed");
                Self::launch(exe, false)
            }
        }
    }

    pub fn launch(exe: &Path, headless: bool) -> Result<Browser> {
        let dir = tempfile::Builder::new()
            .prefix("kiln-spike-chrome-")
            .tempdir()?;
        let no_sandbox = std::env::var_os("KILN_CHROME_NO_SANDBOX").is_some();
        let child = Command::new(exe)
            .args(browser_args(dir.path(), headless, no_sandbox))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("launching {}", exe.display()))?;
        let child = Arc::new(Mutex::new(child));
        LIVE.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(child.clone());
        let mut b = Browser {
            child,
            _dir: dir,
            port: 0,
            ws_path: String::new(),
            headless,
        };
        let file = b._dir.path().join("DevToolsActivePort");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some((port, path)) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| cdp::parse_devtools_active_port(&t))
            {
                b.port = port;
                b.ws_path = path;
                return Ok(b);
            }
            if let Ok(Some(status)) = b.child.lock().map(|mut c| c.try_wait().ok().flatten()) {
                bail!("browser exited early: {status}");
            }
            if Instant::now() > deadline {
                bail!("timed out waiting for DevToolsActivePort");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn pid(&self) -> u32 {
        self.child.lock().map(|c| c.id()).unwrap_or(0)
    }

    /// True once the process has exited.
    pub fn exited(&self) -> bool {
        self.child
            .lock()
            .map(|mut c| c.try_wait().ok().flatten().is_some())
            .unwrap_or(true)
    }

    pub fn kill(&self) {
        kill_child(&self.child);
        LIVE.lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|c| !Arc::ptr_eq(c, &self.child));
    }

    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}{}", self.port, self.ws_path)
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The newest decoded screencast frame.
#[derive(Clone)]
pub struct LatestFrame {
    pub image: Arc<RenderImage>,
    pub meta: FrameMeta,
    pub seq: u64,
}

struct Request {
    method: String,
    params: Value,
    /// Send on the page session (true) or the browser connection (false).
    on_page: bool,
    reply: Option<flume::Sender<Result<Value, String>>>,
}

struct Shared {
    frame: Mutex<Option<LatestFrame>>,
    frames: AtomicU64,
    stop: AtomicBool,
    error: Mutex<Option<String>>,
}

/// A CDP connection to one page of a [`Browser`], streaming its screencast.
pub struct Session {
    shared: Arc<Shared>,
    tx: flume::Sender<Request>,
    wake: flume::Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    /// Connects, opens `url` in a new page and starts a jpeg screencast.
    pub fn start(browser: &Browser, url: &str) -> Result<Session> {
        let shared = Arc::new(Shared {
            frame: Mutex::new(None),
            frames: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            error: Mutex::new(None),
        });
        let (tx, rx) = flume::unbounded();
        let (wake_tx, wake) = flume::bounded(1);
        let ws_url = browser.ws_url();
        let url = url.to_string();
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("kiln-cdp".into())
            .spawn(move || {
                if let Err(e) = run(&ws_url, &url, rx, wake_tx, &sh) {
                    log::debug!("cdp session ended: {e:#}");
                    *sh.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{e:#}"));
                }
            })?;
        Ok(Session {
            shared,
            tx,
            wake,
            thread: Some(thread),
        })
    }

    /// Receiver that gets a message whenever a new frame is available.
    pub fn wake(&self) -> flume::Receiver<()> {
        self.wake.clone()
    }

    pub fn latest(&self) -> Option<LatestFrame> {
        self.shared.frame.lock().ok()?.clone()
    }

    pub fn frame_count(&self) -> u64 {
        self.shared.frames.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().ok()?.clone()
    }

    /// Fire-and-forget command on the page session.
    pub fn send(&self, method: &str, params: Value) {
        let _ = self.tx.send(Request {
            method: method.into(),
            params,
            on_page: true,
            reply: None,
        });
    }

    /// Command whose response can be awaited on the returned channel.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        on_page: bool,
    ) -> flume::Receiver<Result<Value, String>> {
        let (rtx, rrx) = flume::bounded(1);
        let _ = self.tx.send(Request {
            method: method.into(),
            params,
            on_page,
            reply: Some(rtx),
        });
        rrx
    }

    /// Blocking request with a timeout.
    pub fn call(&self, method: &str, params: Value, on_page: bool) -> Result<Value> {
        self.request(method, params, on_page)
            .recv_timeout(Duration::from_secs(10))
            .map_err(|e| anyhow!("{method}: {e}"))?
            .map_err(|e| anyhow!("{method}: {e}"))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Decodes a base64 jpeg into a GPUI image (BGRA, as `RenderImage` expects).
pub fn decode_frame(b64: &str) -> Result<Arc<RenderImage>> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64)?;
    let mut rgba =
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)?.into_rgba8();
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

type Ws = tungstenite::WebSocket<MaybeTlsStream<TcpStream>>;

fn send_cmd(
    ws: &mut Ws,
    id: &mut u64,
    method: &str,
    params: Value,
    sid: Option<&str>,
) -> Result<u64> {
    *id += 1;
    ws.send(Message::text(cdp::command(*id, method, params, sid)))?;
    Ok(*id)
}

fn run(
    ws_url: &str,
    url: &str,
    rx: flume::Receiver<Request>,
    wake: flume::Sender<()>,
    sh: &Shared,
) -> Result<()> {
    let (mut ws, _) = tungstenite::connect(ws_url).context("connecting to DevTools")?;
    if let MaybeTlsStream::Plain(s) = ws.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(15)))?;
        s.set_nodelay(true)?;
    }
    let mut next_id = 0u64;
    let mut session_id: Option<String> = None;
    let mut waiting: HashMap<u64, flume::Sender<Result<Value, String>>> = HashMap::new();
    // Bootstrap: create the target, attach (flattened), enable page, start screencast.
    #[derive(Clone, Copy, PartialEq)]
    enum Boot {
        Creating(u64),
        Attaching(u64),
        Starting(u64),
        Running,
    }
    let create = send_cmd(
        &mut ws,
        &mut next_id,
        "Target.createTarget",
        json!({ "url": url }),
        None,
    )?;
    let mut boot = Boot::Creating(create);

    while !sh.stop.load(Ordering::SeqCst) {
        if boot == Boot::Running {
            while let Ok(r) = rx.try_recv() {
                let sid = if r.on_page {
                    session_id.as_deref()
                } else {
                    None
                };
                let id = send_cmd(&mut ws, &mut next_id, &r.method, r.params, sid)?;
                if let Some(reply) = r.reply {
                    waiting.insert(id, reply);
                }
            }
        }
        let text = match ws.read() {
            Ok(Message::Text(t)) => t,
            Ok(Message::Close(_)) => bail!("browser closed the connection"),
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue
            }
            Err(e) => return Err(e.into()),
        };
        match cdp::parse_message(text.as_str()) {
            Some(Incoming::Response { id, result }) => match boot {
                Boot::Creating(b) if b == id => {
                    let v = result.map_err(|e| anyhow!("createTarget failed: {e}"))?;
                    let target = v["targetId"].as_str().context("no targetId")?;
                    let aid = send_cmd(
                        &mut ws,
                        &mut next_id,
                        "Target.attachToTarget",
                        json!({ "targetId": target, "flatten": true }),
                        None,
                    )?;
                    boot = Boot::Attaching(aid);
                }
                Boot::Attaching(b) if b == id => {
                    let v = result.map_err(|e| anyhow!("attachToTarget failed: {e}"))?;
                    let sid = v["sessionId"].as_str().context("no sessionId")?.to_string();
                    send_cmd(&mut ws, &mut next_id, "Page.enable", json!({}), Some(&sid))?;
                    let last = send_cmd(
                        &mut ws,
                        &mut next_id,
                        "Page.startScreencast",
                        json!({ "format": "jpeg", "quality": 70, "maxWidth": 1280, "maxHeight": 800, "everyNthFrame": 1 }),
                        Some(&sid),
                    )?;
                    session_id = Some(sid);
                    boot = Boot::Starting(last);
                }
                Boot::Starting(b) if b == id => {
                    result.map_err(|e| anyhow!("startScreencast failed: {e}"))?;
                    boot = Boot::Running;
                }
                _ => {
                    if let Some(reply) = waiting.remove(&id) {
                        let _ = reply.send(result);
                    }
                }
            },
            Some(Incoming::Event { method, params, .. }) if method == "Page.screencastFrame" => {
                let Some(f) = cdp::parse_screencast_frame(&params) else {
                    continue;
                };
                // Ack first so the browser keeps streaming while we decode.
                send_cmd(
                    &mut ws,
                    &mut next_id,
                    "Page.screencastFrameAck",
                    json!({ "sessionId": f.ack_session }),
                    session_id.as_deref(),
                )?;
                match decode_frame(&f.data) {
                    Ok(image) => {
                        let seq = sh.frames.fetch_add(1, Ordering::SeqCst) + 1;
                        *sh.frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(LatestFrame {
                            image,
                            meta: f.meta,
                            seq,
                        });
                        let _ = wake.try_send(());
                    }
                    Err(e) => log::warn!("bad frame: {e:#}"),
                }
            }
            _ => {}
        }
    }
    let _ = ws.close(None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_contain_expected_flags() {
        let a = browser_args(Path::new("/tmp/x"), true, false);
        assert!(a.contains(&"--remote-debugging-port=0".to_string()));
        assert!(a.contains(&"--headless=new".to_string()));
        assert!(a.iter().any(|s| s.starts_with("--user-data-dir=")));
        assert!(!a.contains(&"--no-sandbox".to_string()));
        let a = browser_args(Path::new("/tmp/x"), false, true);
        assert!(!a.contains(&"--headless=new".to_string()));
        assert!(a.contains(&"--no-sandbox".to_string()));
        assert_eq!(a.last().map(String::as_str), Some("about:blank"));
    }

    #[test]
    fn pick_prefers_override_and_requires_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("chrome");
        std::fs::write(&f, b"").unwrap();
        let missing = dir.path().join("nope");
        assert_eq!(
            pick_browser(Some(f.display().to_string()), vec![missing.clone()]),
            Some(f.clone())
        );
        assert_eq!(
            pick_browser(Some(missing.display().to_string()), vec![f.clone()]),
            None
        );
        assert_eq!(pick_browser(None, vec![missing, f.clone()]), Some(f));
        assert_eq!(pick_browser(None, vec![]), None);
    }

    /// Launches a real browser; skips cleanly when none is installed.
    #[test]
    fn real_browser_streams_and_dies() {
        let Some(exe) = find_browser() else {
            eprintln!("skip: no Chromium-family browser found");
            return;
        };
        let b = match Browser::launch_with_fallback(&exe, false) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skip: could not launch browser: {e:#}");
                return;
            }
        };
        let s = Session::start(&b, "data:text/html,<h1>kiln</h1>").unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while s.frame_count() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(s.frame_count() >= 1, "no frame; error: {:?}", s.error());
        let f = s.latest().unwrap();
        assert!(f.meta.device_width > 0.0);
        drop(s);
        b.kill();
        assert!(b.exited());
    }
}
