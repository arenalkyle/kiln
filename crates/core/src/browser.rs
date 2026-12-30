//! The Session's browser (ADR-0008): an installed Chromium-family browser, headless (headed
//! only if headless does not start), with a
//! DevTools port on loopback and a throwaway profile, plus the MCP config that points the
//! agent's Playwright MCP server at it.
//!
//! The browser's process tree dies with [`Browser::kill`] (or drop). If Kiln dies without
//! running either, a small watchdog shell sees its stdin pipe close and kills the tree.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::cdp::Endpoint;
use crate::error::{Error, Result};

/// Overrides browser discovery with the path of a Chromium-family executable.
pub const ENV_BROWSER: &str = "KILN_CHROME";
/// Set to launch with `--no-sandbox` (CI runners that restrict user namespaces).
pub const ENV_NO_SANDBOX: &str = "KILN_CHROME_NO_SANDBOX";

const START_TIMEOUT: Duration = Duration::from_secs(20);
const REMOVE_RETRY: Duration = Duration::from_millis(500);
const REMOVE_LIMIT: Duration = Duration::from_secs(300);

/// Folders still being removed in the background. Held only to change the list, never while
/// removing.
static REMOVING: Mutex<Vec<(PathBuf, Cancelled)>> = Mutex::new(Vec::new());

/// One folder's cancel flag, held during each try to remove it, so [`keep_folder`] waits out a
/// try of its own folder and no other.
type Cancelled = Arc<Mutex<bool>>;

/// [`ENV_BROWSER`], else an installed Chrome, Edge or Chromium. Nothing is downloaded.
pub fn find_browser() -> Option<PathBuf> {
    match std::env::var_os(ENV_BROWSER).filter(|v| !v.is_empty()) {
        Some(path) => Some(PathBuf::from(path)).filter(|p| p.is_file()),
        None => candidate_paths().into_iter().find(|p| p.is_file()),
    }
}

#[cfg(windows)]
fn candidate_paths() -> Vec<PathBuf> {
    let bases: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    [
        r"Google\Chrome\Application\chrome.exe",
        r"Microsoft\Edge\Application\msedge.exe",
        r"Chromium\Application\chrome.exe",
    ]
    .iter()
    .flat_map(|tail| bases.iter().map(move |b| b.join(tail)))
    .collect()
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

#[cfg(not(any(windows, target_os = "macos")))]
fn candidate_paths() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
    ]
    .iter()
    .flat_map(|name| std::env::split_paths(&path).map(move |dir| dir.join(name)))
    .collect()
}

/// Port `0` lets the browser pick a free one; it reports it in `DevToolsActivePort`.
///
/// At `"--use-mock-keychain".into()`: No OS keychain prompts for a throwaway profile.
fn browser_args(profile: &Path, headed: bool, no_sandbox: bool) -> Vec<String> {
    let mut args = vec![
        "--remote-debugging-address=127.0.0.1".to_owned(),
        "--remote-debugging-port=0".into(),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-background-networking".into(),
        "--disable-sync".into(),
        "--use-mock-keychain".into(),
        "--password-store=basic".into(),
        "--window-size=1280,800".into(),
    ];
    if !headed {
        args.push("--headless=new".into());
    }
    if no_sandbox {
        args.push("--no-sandbox".into());
    }
    args.push("about:blank".into());
    args
}

/// Chrome's `Local State` for a new profile, saying the blank-password check is already done.
/// Without it Chrome on Windows tries an empty-password logon on each new profile, and enough
/// of those lock the user's account.
const LOCAL_STATE: &str = r#"{"password_manager":{"os_password_blank":false,"os_password_last_changed":"9223372036854775807"}}"#;

/// The port and the browser WebSocket path from the `DevToolsActivePort` file.
///
/// At `let path = lines.next()?.trim();`: The second line (the WebSocket path) marks a completely
/// written file.
fn parse_active_port(text: &str) -> Option<(u16, String)> {
    let mut lines = text.lines();
    let port = lines.next()?.trim().parse().ok().filter(|p| *p != 0)?;
    let path = lines.next()?.trim();
    path.starts_with("/devtools/")
        .then(|| (port, path.to_owned()))
}

/// The `--mcp-config` file: a `playwright` server running `words` plus `--cdp-endpoint`. On
/// Windows, anything but an `.exe` (`npx` is a `.cmd`) has to go through `cmd /c`.
fn mcp_config_json(words: &[String], endpoint: &str, windows: bool) -> String {
    let mut words = words.to_vec();
    if windows
        && words.first().is_some_and(|p| {
            let p = p.to_ascii_lowercase();
            p != "cmd" && !p.ends_with(".exe")
        })
    {
        words.splice(0..0, ["cmd".to_owned(), "/c".to_owned()]);
    }
    words.push("--cdp-endpoint".into());
    words.push(endpoint.to_owned());
    let command = words.remove(0);
    let doc = json!({ "mcpServers": { "playwright": { "command": command, "args": words } } });
    serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n"
}

/// A command that never opens a console window and, on Unix, leads its own process group.
fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

/// At `if matches!(child.try_wait(), Ok(None))`: Only while the process is unreaped is its ID
/// certainly still ours.
fn kill_tree(child: &mut Child) {
    if matches!(child.try_wait(), Ok(None)) {
        let pid = child.id().to_string();
        #[cfg(windows)]
        let _ = command("taskkill")
            .args(["/T", "/F", "/PID", &pid])
            .stdin(Stdio::null())
            .status();
        #[cfg(unix)]
        let _ = command("/bin/sh")
            .args(["-c", "kill -9 \"-$1\"", "sh", &pid])
            .stdin(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Waits for end of input on its stdin (held open by this process, so it closes however Kiln
/// dies), then kills `pid`'s tree and removes `dir`.
///
/// At `cmd.env("KILN_WATCH_PID", pid.to_string())`: `raw_arg` and environment variables keep
/// `cmd`'s quoting rules out of the path.
fn spawn_watchdog(pid: u32, dir: &Path) -> std::io::Result<Child> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut cmd = command("cmd.exe");
        cmd.env("KILN_WATCH_PID", pid.to_string())
            .env("KILN_WATCH_DIR", dir)
            .raw_arg(
                "/d /s /c \"set /p _= >nul 2>nul & taskkill /T /F /PID %KILN_WATCH_PID% \
                 & ping -n 3 127.0.0.1 >nul & rmdir /s /q \"%KILN_WATCH_DIR%\"\"",
            );
        cmd
    };
    #[cfg(unix)]
    let mut cmd = {
        let mut cmd = command("/bin/sh");
        cmd.args([
            "-c",
            "read -r _; kill -9 \"-$1\"; sleep 1; rm -rf -- \"$2\"",
            "sh",
            &pid.to_string(),
        ])
        .arg(dir);
        cmd
    };
    cmd.stdin(Stdio::piped()).spawn()
}

#[derive(Debug)]
struct Processes {
    browser: Child,
    watchdog: Child,
}

/// One running browser. Its folder (profile and MCP config) is removed when it is killed.
#[derive(Debug)]
pub struct Browser {
    processes: Mutex<Option<Processes>>,
    dir: PathBuf,
    port: u16,
    ws_path: String,
    headed: bool,
}

impl Browser {
    /// [`Browser::launch`] headless; if that brings no debug port, once more with a window.
    pub fn launch_with_fallback(exe: &Path, dir: &Path) -> Result<Arc<Self>> {
        Self::launch(exe, dir, false).or_else(|headless| {
            Self::launch(exe, dir, true)
                .map_err(|headed| Error::Session(format!("{headless} (with a window: {headed})")))
        })
    }

    /// Launches `exe` with its profile under `dir`, which this call creates and the Browser
    /// owns. Blocks until the debug port is up (call off the UI thread). `dir` must not belong
    /// to a browser still being killed.
    ///
    /// At `let mut this = Self`: Dropped on every error below, which kills both processes.
    pub fn launch(exe: &Path, dir: &Path, headed: bool) -> Result<Arc<Self>> {
        let fail = |what: String| Error::Session(format!("browser: {what}"));
        let profile = dir.join("profile");
        keep_folder(dir);
        std::fs::create_dir_all(&profile).map_err(|e| Error::io("create", &profile, e))?;
        if cfg!(windows) {
            let state = profile.join("Local State");
            std::fs::write(&state, LOCAL_STATE).map_err(|e| Error::io("write", &state, e))?;
        }
        let no_sandbox = std::env::var_os(ENV_NO_SANDBOX).is_some_and(|v| !v.is_empty());
        let mut browser = command(exe)
            .args(browser_args(&profile, headed, no_sandbox))
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| {
                let _ = std::fs::remove_dir_all(dir);
                fail(format!("cannot start {}: {e}", exe.display()))
            })?;
        let watchdog = match spawn_watchdog(browser.id(), dir) {
            Ok(w) => w,
            Err(e) => {
                kill_tree(&mut browser);
                let _ = std::fs::remove_dir_all(dir);
                return Err(fail(format!("cannot start the watchdog: {e}")));
            }
        };
        let mut this = Self {
            processes: Mutex::new(Some(Processes { browser, watchdog })),
            dir: dir.to_path_buf(),
            port: 0,
            ws_path: String::new(),
            headed,
        };
        let file = profile.join("DevToolsActivePort");
        let start = Instant::now();
        (this.port, this.ws_path) = loop {
            if let Some(found) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| parse_active_port(&t))
            {
                break found;
            }
            if !this.is_running() {
                return Err(fail(format!("{} exited at once", exe.display())));
            }
            if start.elapsed() > START_TIMEOUT {
                return Err(fail("no debug port after 20 s".into()));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let this = Arc::new(this);
        watch_exit(Arc::downgrade(&this));
        Ok(this)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where the screencast connects; loopback by construction.
    pub fn cdp_endpoint(&self) -> Endpoint {
        Endpoint {
            port: self.port,
            path: self.ws_path.clone(),
        }
    }

    /// True when headless did not start and the browser has a window of its own.
    pub fn headed(&self) -> bool {
        self.headed
    }

    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Writes the agent's `--mcp-config` file into the browser's folder. `words` is the
    /// Playwright MCP command line from Settings.
    pub fn write_mcp_config(&self, words: &[String]) -> Result<PathBuf> {
        let file = self.dir.join("mcp.json");
        let text = mcp_config_json(words, &self.endpoint(), cfg!(windows));
        crate::settings::write_atomic(&file, text.as_bytes())?;
        Ok(file)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Processes>> {
        self.processes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// True until the browser is killed or exits.
    pub fn is_running(&self) -> bool {
        self.lock()
            .as_mut()
            .is_some_and(|p| matches!(p.browser.try_wait(), Ok(None)))
    }

    /// Kills the process tree and removes the folder. Safe to call more than once.
    ///
    /// At `let _ = p.watchdog.kill();`: The watchdog first: it must not act on a process ID that is
    /// free again.
    pub fn kill(&self) {
        let Some(mut p) = self.lock().take() else {
            return;
        };
        let _ = p.watchdog.kill();
        let _ = p.watchdog.wait();
        kill_tree(&mut p.browser);
        remove_folder(&self.dir);
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.kill();
    }
}

fn unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// True once `dir` is gone.
fn removed(dir: &Path) -> bool {
    !matches!(std::fs::remove_dir_all(dir), Err(e) if e.kind() != std::io::ErrorKind::NotFound)
}

/// Removes a dead browser's folder. Windows keeps profile files locked for a moment after the
/// processes die, on a busy machine for more than the 2 s this call waits: the tries then go
/// on in the background, for at most [`REMOVE_LIMIT`]. A folder left when Kiln exits stays.
fn remove_folder(dir: &Path) {
    for _ in 0..40 {
        if removed(dir) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let dir = dir.to_path_buf();
    let cancelled = Cancelled::default();
    unpoisoned(&REMOVING).push((dir.clone(), cancelled.clone()));
    let _ = std::thread::Builder::new()
        .name("browser-remove".into())
        .spawn(move || {
            let start = Instant::now();
            loop {
                std::thread::sleep(REMOVE_RETRY);
                let stop = unpoisoned(&cancelled);
                if *stop {
                    return;
                }
                if removed(&dir) || start.elapsed() > REMOVE_LIMIT {
                    unpoisoned(&REMOVING).retain(|(_, c)| !Arc::ptr_eq(c, &cancelled));
                    return;
                }
            }
        });
}

/// A new browser takes `dir` (the headed fallback does): it is no longer to be removed.
fn keep_folder(dir: &Path) {
    let found = queued(dir);
    for cancelled in &found {
        *unpoisoned(cancelled) = true;
    }
    unpoisoned(&REMOVING).retain(|(_, c)| !found.iter().any(|f| Arc::ptr_eq(f, c)));
}

/// The cancel flags of the removals of `dir`.
fn queued(dir: &Path) -> Vec<Cancelled> {
    unpoisoned(&REMOVING)
        .iter()
        .filter(|(d, _)| d == dir)
        .map(|(_, c)| c.clone())
        .collect()
}

/// Cleans up when the browser exits on its own (crash, or closed over the debug port).
fn watch_exit(browser: Weak<Browser>) {
    let _ = std::thread::Builder::new()
        .name("browser-exit".into())
        .spawn(move || {
            while let Some(b) = browser.upgrade() {
                if !b.is_running() {
                    b.kill();
                    return;
                }
                drop(b);
                std::thread::sleep(Duration::from_millis(500));
            }
        });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};

    fn words(line: &str) -> Vec<String> {
        crate::session::split_command(line)
    }

    /// A browser folder beside another one, with a file that cannot be deleted while it is held.
    #[cfg(windows)]
    fn held_folder(root: &Path) -> (PathBuf, PathBuf, std::fs::File) {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, other) = (root.join("one"), root.join("two"));
        std::fs::create_dir_all(dir.join("profile")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let held = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(dir.join("profile").join("LOCK"))
            .unwrap();
        (dir, other, held)
    }

    /// Windows only: elsewhere an open file does not stop its folder being removed.
    #[cfg(windows)]
    #[test]
    fn a_folder_locked_past_the_first_tries_is_removed_once_released() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, other, held) = held_folder(tmp.path());
        remove_folder(&dir);
        assert!(dir.exists());
        drop(held);
        let start = Instant::now();
        while dir.exists() {
            assert!(start.elapsed() < Duration::from_secs(60), "folder left");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(other.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_taken_by_a_new_browser_is_no_longer_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, _, held) = held_folder(tmp.path());
        remove_folder(&dir);
        keep_folder(&dir);
        drop(held);
        std::thread::sleep(REMOVE_RETRY * 3);
        assert!(dir.exists());
    }

    /// Holding a folder's flag is what a try under way does. Had it held up the list too, this
    /// would hang.
    #[cfg(windows)]
    #[test]
    fn a_try_under_way_on_one_folder_does_not_hold_up_another() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (dir, _, held) = held_folder(first.path());
        let (next, _, next_held) = held_folder(second.path());
        remove_folder(&dir);
        let flags = queued(&dir);
        let under_way = unpoisoned(&flags[0]);
        remove_folder(&next);
        keep_folder(&next);
        drop(under_way);
        keep_folder(&dir);
        drop((held, next_held));
    }

    #[test]
    fn mcp_config_appends_the_endpoint() {
        let text = mcp_config_json(&words("npx @playwright/mcp@latest"), "http://x:1", false);
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let server = &v["mcpServers"]["playwright"];
        assert_eq!(server["command"], "npx");
        assert_eq!(
            server["args"],
            json!(["@playwright/mcp@latest", "--cdp-endpoint", "http://x:1"])
        );
    }

    /// At `assert_ne!(server["args"][1], "cmd", "{line}");`: Wrapped once, never twice.
    #[test]
    fn mcp_config_wraps_scripts_in_cmd_on_windows() {
        for (line, wrapped) in [
            ("npx m", true),
            (r"C:\n\npx.cmd m", true),
            (r"C:\n\node.EXE m", false),
            ("cmd /c npx m", false),
        ] {
            let v: serde_json::Value =
                serde_json::from_str(&mcp_config_json(&words(line), "u", true)).unwrap();
            let server = &v["mcpServers"]["playwright"];
            let first = crate::session::split_command(line).remove(0);
            let command = if wrapped { "cmd" } else { first.as_str() };
            assert_eq!(server["command"], command, "{line}");
            assert_ne!(server["args"][1], "cmd", "{line}");
        }
    }

    #[test]
    fn browser_args_are_headless_loopback_with_a_random_port_and_own_profile() {
        let args = browser_args(Path::new("p"), false, false);
        for wanted in [
            "--headless=new",
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=0",
            "--user-data-dir=p",
        ] {
            assert!(args.iter().any(|a| a == wanted), "{wanted}");
        }
        assert!(!args.iter().any(|a| a.starts_with("--remote-allow-origins")));
        assert!(!args.iter().any(|a| a == "--no-sandbox"));
        let headed = browser_args(Path::new("p"), true, false);
        assert!(!headed.iter().any(|a| a.starts_with("--headless")));
        assert!(
            headed
                .iter()
                .any(|a| a == "--remote-debugging-address=127.0.0.1")
        );
    }

    #[test]
    fn a_new_profile_says_the_password_check_is_done() {
        let state: serde_json::Value = serde_json::from_str(LOCAL_STATE).unwrap();
        let prefs = &state["password_manager"];
        assert_eq!(prefs["os_password_blank"], false);
        assert_eq!(prefs["os_password_last_changed"], i64::MAX.to_string());
    }

    #[test]
    fn active_port_needs_a_complete_file() {
        assert_eq!(
            parse_active_port("5123\n/devtools/browser/x"),
            Some((5123, "/devtools/browser/x".to_owned()))
        );
        for bad in [
            "",
            "5123",
            "5123\n",
            "0\n/devtools/x",
            "x\n/devtools/x",
            "1\n/x",
        ] {
            assert_eq!(parse_active_port(bad), None, "{bad:?}");
        }
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn sleeper() -> Child {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("ping", &["-n", "60", "127.0.0.1"])
        } else {
            ("sleep", &["60"])
        };
        command(program)
            .args(args)
            .stdin(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Closing the watchdog's stdin is what Kiln dying does.
    #[test]
    fn watchdog_kills_the_tree_and_removes_the_folder_when_its_pipe_closes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a b & c");
        std::fs::create_dir_all(dir.join("profile")).unwrap();
        let mut target = sleeper();
        let mut watchdog = spawn_watchdog(target.id(), &dir).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(target.try_wait().unwrap().is_none(), "killed too early");
        assert!(dir.exists());
        drop(watchdog.stdin.take());
        wait_until("target alive", || target.try_wait().unwrap().is_some());
        wait_until("folder left", || !dir.exists());
        watchdog.wait().unwrap();
    }

    /// At `let mut s = TcpStream::connect_timeout(&addr, …`: Generous: a browser that just started
    /// on a loaded runner answers late.
    fn get(port: u16, path: &str) -> String {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(60)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut buf = [0u8; 2048];
        let mut out = Vec::new();
        while let Ok(n) = s.read(&mut buf) {
            out.extend_from_slice(&buf[..n]);
            if n == 0 || String::from_utf8_lossy(&out).contains("webSocketDebuggerUrl") {
                break;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn an_installed_browser_answers_on_loopback_and_is_cleaned_up() {
        let Some(exe) = find_browser() else {
            eprintln!("skipped: no Chrome, Edge or Chromium (set {ENV_BROWSER})");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("browser");
        let browser = Browser::launch(&exe, &dir, false).unwrap();
        assert!(browser.is_running());
        assert!(dir.join("profile").join("DevToolsActivePort").is_file());
        assert!(get(browser.port(), "/json/version").contains("webSocketDebuggerUrl"));
        let file = browser.write_mcp_config(&words("npx m")).unwrap();
        assert!(
            std::fs::read_to_string(file)
                .unwrap()
                .contains(&browser.endpoint())
        );
        let port = browser.port();
        browser.kill();
        browser.kill();
        assert!(!browser.is_running());
        wait_until("profile left behind", || !dir.exists());
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        wait_until("port still open", || {
            TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err()
        });
    }

    /// At `assert!(Browser::launch(&exe, &dir, …`: The test binary rejects the browser's flags and
    /// exits.
    #[test]
    fn a_program_that_exits_at_once_is_an_error_and_leaves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("browser");
        let exe = std::env::current_exe().unwrap();
        assert!(Browser::launch(&exe, &dir, false).is_err());
        assert!(Browser::launch_with_fallback(&exe, &dir).is_err());
        wait_until("profile left behind", || !dir.exists());
    }
}
