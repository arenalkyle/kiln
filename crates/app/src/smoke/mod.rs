//! `--smoke`: drives the real UI in independent scenarios, each in its own process with its own
//! scratch config, data and Workspace dirs, several at a time (`windows` alone). `--smoke-scenario <name>` runs
//! one of them. Never touches the real config or data dirs.

mod browser;
mod children;
mod docs;
mod drift;
mod files;
mod git;
mod results;
mod review;
mod sessions;
mod terminals;
mod ticker;
mod tickets;
mod windows;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::{AsyncWindowContext, Bounds, Entity, Pixels, font, point, px, size};
use kiln_core::cards::CardStore;
use kiln_core::drift::resolve_card;
use kiln_core::index::Index;
use kiln_core::layout::Axis;
use kiln_core::layout::TabSpec;
use kiln_core::session::{Binding, SessionState, default_hook_path, workspace_key_of};
use kiln_core::terminal::GridSize;
use kiln_core::ticket::{
    Priority, State, Ticket, create_ticket, create_ticket_with, edit_ticket, now_utc,
};
use kiln_core::ui_state::load_open_tabs;
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::{Dirs, Settings, Workspace, dirs::ENV_CONFIG_DIR, dirs::ENV_DATA_DIR};

use crate::app::{AppView, ScreenKind};
use crate::terminal_area::TerminalArea;
use crate::terminal_view::PAINTS;
use crate::ui::has_painted;

pub use children::{agent_child, stream_child};

/// Enter key as the shell receives it.
const CR: &str = "\r";

/// The final message of the result-card step's fake agent (a JSON string body: `\n` is a newline).
const SMOKE_RESULT: &str =
    r"Smoke final message.\n\nSecond paragraph.\n\nThird.\n\nFourth.\n\nFifth.";

const TIMEOUT: Duration = Duration::from_secs(90);

/// A scenario process that has not exited after this long aborts itself.
pub const SCENARIO_TIMEOUT: Duration = Duration::from_secs(120);

pub const SCENARIO_FLAG: &str = "--smoke-scenario";
const SLOT_FLAG: &str = "--smoke-slot";

/// Every scenario, longest first so the parallel run finishes sooner. Each one starts from the
/// common setup (first run, a new Workspace, saved Settings).
const SCENARIOS: [Scenario; 12] = [
    Scenario::Review,
    Scenario::Results,
    Scenario::Git,
    Scenario::Windows,
    Scenario::Ticker,
    Scenario::Docs,
    Scenario::Files,
    Scenario::Drift,
    Scenario::Tickets,
    Scenario::Sessions,
    Scenario::Terminals,
    Scenario::Browser,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    Terminals,
    Windows,
    Tickets,
    Sessions,
    Drift,
    Docs,
    Files,
    Git,
    Review,
    Results,
    Ticker,
    Browser,
}

impl Scenario {
    pub fn name(self) -> &'static str {
        match self {
            Self::Terminals => "terminals",
            Self::Windows => "windows",
            Self::Tickets => "tickets",
            Self::Sessions => "sessions",
            Self::Drift => "drift",
            Self::Docs => "docs",
            Self::Files => "files",
            Self::Git => "git",
            Self::Review => "review",
            Self::Results => "results",
            Self::Ticker => "ticker",
            Self::Browser => "browser",
        }
    }

    /// Whether the scenario runs with no other smoke window on screen, as macOS and X11 paint
    /// nothing for a window that another process's window covers. `windows` counts the frames
    /// its detached window paints. `ticker` waits for the activity log, which closes itself
    /// after a few idle seconds, painted or not.
    fn needs_the_screen(self) -> bool {
        matches!(self, Self::Windows | Self::Ticker)
    }

    fn parse(name: &str) -> Option<Self> {
        SCENARIOS.into_iter().find(|s| s.name() == name)
    }
}

/// The scenario this process was started to run (`--smoke-scenario <name>`); exits with an
/// error for an unknown name.
pub fn requested_scenario(args: &[String]) -> Option<Scenario> {
    let at = args.iter().position(|a| a == SCENARIO_FLAG)?;
    let name = args.get(at + 1).map(String::as_str).unwrap_or_default();
    Some(Scenario::parse(name).unwrap_or_else(|| {
        let known: Vec<&str> = SCENARIOS.iter().map(|s| s.name()).collect();
        fail(&format!(
            "unknown scenario {name:?}; one of: {}",
            known.join(", ")
        ))
    }))
}

/// Main-window bounds of a scenario process. Concurrent processes get different slots and are
/// cascaded, so that none is fully covered: macOS and X11 stop painting an occluded window.
pub fn window_bounds(args: &[String]) -> Bounds<Pixels> {
    let slot: u16 = args
        .iter()
        .position(|a| a == SLOT_FLAG)
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let step = f32::from(slot) * 60.0;
    Bounds::new(
        point(px(step), px(30.0 + step)),
        size(px(1000.0), px(700.0)),
    )
}

/// Scratch dirs for a smoke run: a fresh folder under `KILN_CONFIG_DIR` / `KILN_DATA_DIR` when
/// set, otherwise under the OS temp dir.
pub struct SmokeEnv {
    pub root: PathBuf,
    pub dirs: Dirs,
}

fn base_dir(key: &str) -> PathBuf {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
}

impl SmokeEnv {
    /// At `let _ = fs::remove_dir_all(&root);`: Left over from an earlier failed run whose process
    /// had the same ID.
    pub fn new(scenario: Scenario) -> Self {
        let name = format!("kiln-smoke-{}-{}", scenario.name(), std::process::id());
        let root = base_dir(ENV_CONFIG_DIR).join(&name);
        let data = base_dir(ENV_DATA_DIR).join(&name).join("data");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&data);
        let dirs = Dirs::new(root.join("config"), data);
        Self { root, dirs }
    }
}

pub fn fail(msg: &str) -> ! {
    eprintln!("SMOKE FAIL: {msg}");
    std::process::exit(1);
}

/// `--smoke`: runs every scenario in child processes (those that need the screen one at a time,
/// then the rest in parallel), prints each one's output and exits non-zero if any failed.
pub fn run_all() -> ! {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let logs = base_dir(ENV_CONFIG_DIR).join(format!("kiln-smoke-logs-{}", std::process::id()));
    fs::create_dir_all(&logs).unwrap_or_else(|e| fail(&e.to_string()));
    let jobs = std::thread::available_parallelism()
        .map_or(2, std::num::NonZero::get)
        .clamp(2, 4);
    println!("smoke: {} scenarios, {jobs} at a time", SCENARIOS.len());
    let started = Instant::now();
    let (alone, shared): (Vec<_>, Vec<_>) =
        SCENARIOS.into_iter().partition(|s| s.needs_the_screen());
    let failed = Mutex::new(Vec::new());
    for scenario in alone {
        run_reported(&exe, &logs, scenario, 0, &failed);
    }
    let queue = Mutex::new(VecDeque::from(shared));
    std::thread::scope(|scope| {
        for slot in 0..jobs {
            let (exe, logs, queue, failed) = (&exe, &logs, &queue, &failed);
            scope.spawn(move || {
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(scenario) = next else { break };
                    run_reported(exe, logs, scenario, slot, failed);
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap_or_default();
    let secs = started.elapsed().as_secs_f32();
    if !failed.is_empty() {
        fail(&format!(
            "scenario(s) {} failed ({secs:.1}s); rerun one with {SCENARIO_FLAG} <name>",
            failed.join(", ")
        ));
    }
    let _ = fs::remove_dir_all(&logs);
    println!("SMOKE OK ({secs:.1}s)");
    std::process::exit(0);
}

/// Runs one scenario, prints its output and adds it to `failed` if it did not pass.
///
/// At `println!`: One print, so scenarios do not interleave.
fn run_reported(
    exe: &Path,
    logs: &Path,
    scenario: Scenario,
    slot: usize,
    failed: &Mutex<Vec<&'static str>>,
) {
    let began = Instant::now();
    let log = logs.join(format!("{}.log", scenario.name()));
    let result = run_child(exe, scenario, slot, &log);
    let output = fs::read(&log).unwrap_or_default();
    let verdict = match &result {
        Ok(()) => "ok".to_owned(),
        Err(e) => format!("FAILED, {e}"),
    };
    println!(
        "=== smoke scenario {}: {verdict} ({:.1}s)\n{}",
        scenario.name(),
        began.elapsed().as_secs_f32(),
        String::from_utf8_lossy(&output).trim_end()
    );
    if result.is_err()
        && let Ok(mut f) = failed.lock()
    {
        f.push(scenario.name());
    }
}

/// One scenario process, its output in `log` (a file, not a pipe: a program left behind by the
/// scenario must not keep the parent waiting).
///
/// At `let deadline = Instant::now() + SCENARIO_TIMEOUT …`: Longer than the scenario's own limit,
/// for a process too stuck to abort itself.
fn run_child(exe: &Path, scenario: Scenario, slot: usize, log: &Path) -> Result<(), String> {
    let out = fs::File::create(log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(exe)
        .args([SCENARIO_FLAG, scenario.name(), SLOT_FLAG, &slot.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| format!("cannot start: {e}"))?;
    let deadline = Instant::now() + SCENARIO_TIMEOUT + Duration::from_secs(30);
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => return Err(status.to_string()),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("hung, killed".to_owned());
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

async fn wait_for(
    cx: &mut AsyncWindowContext,
    what: &str,
    ok: impl FnMut(&mut AsyncWindowContext) -> bool,
) {
    wait_for_or(cx, ok, || format!("timed out waiting for {what}")).await;
}

/// [`wait_for`] with a failure message made when the wait gives up.
async fn wait_for_or(
    cx: &mut AsyncWindowContext,
    mut ok: impl FnMut(&mut AsyncWindowContext) -> bool,
    why: impl FnOnce() -> String,
) {
    let step = Duration::from_millis(50);
    let mut waited = Duration::ZERO;
    while !ok(cx) {
        if waited >= TIMEOUT {
            fail(&why());
        }
        cx.background_executor().timer(step).await;
        waited += step;
    }
}

/// Fails unless the platform has a real text system. GPUI's stand-in (macOS built without
/// `font-kit`) draws nothing and gives every character the same advance.
fn check_text(cx: &mut AsyncWindowContext) {
    let widths = cx.update(|_, cx| {
        let text = cx.text_system();
        let id = text.resolve_font(&font("IBM Plex Sans"));
        let width = |ch| text.advance(id, px(16.0), ch).map(|a| a.width).ok();
        (width('i'), width('W'))
    });
    match widths {
        Ok((Some(i), Some(w))) if i < w => {}
        other => fail(&format!(
            "text is not drawn: advances of 'i' and 'W' are {other:?}"
        )),
    }
}

/// Runs one scenario in this process's window.
pub async fn run(
    cx: &mut AsyncWindowContext,
    view: Entity<AppView>,
    env: &SmokeEnv,
    scenario: Scenario,
) {
    check_text(cx);
    let ws_root = setup(cx, &view, env).await;
    if let Some(area) = view.read_with(cx, |v, _| v.terminals().cloned()) {
        area.update(cx, |a, _| {
            a.set_poll_every(std::time::Duration::from_millis(250))
        });
    }
    match scenario {
        Scenario::Terminals => terminals::terminals(cx, &view, env).await,
        Scenario::Windows => {
            let area = clean_area(cx, &view).await;
            windows::detached_windows(cx, &area).await;
        }
        Scenario::Tickets => {
            clean_area(cx, &view).await;
            tickets::tickets_sidebar(cx, &view, env, &ws_root).await;
        }
        Scenario::Sessions => {
            let area = clean_area(cx, &view).await;
            sessions::sessions(cx, &area, env, &ws_root).await;
        }
        Scenario::Drift => {
            let area = clean_area(cx, &view).await;
            drift::drift(cx, &area, env, &ws_root).await;
        }
        Scenario::Docs => {
            let area = clean_area(cx, &view).await;
            docs::working_docs(cx, &area, env, &ws_root).await;
        }
        Scenario::Files => {
            let area = clean_area(cx, &view).await;
            files::file_tabs(cx, &area, env).await;
        }
        Scenario::Git => {
            let area = clean_area(cx, &view).await;
            git::git_snapshots(cx, &area, env, &ws_root).await;
        }
        Scenario::Review => {
            let area = clean_area(cx, &view).await;
            review::diff_and_review(cx, &view, &area, env, &ws_root).await;
        }
        Scenario::Results => {
            let area = clean_area(cx, &view).await;
            results::result_cards(cx, &view, &area, env, &ws_root).await;
        }
        Scenario::Browser => {
            let area = clean_area(cx, &view).await;
            browser::browser_panel(cx, &area, env).await;
        }
        Scenario::Ticker => {
            let area = clean_area(cx, &view).await;
            ticker::ticker_step(cx, &view, &area, env, &ws_root).await;
        }
    }
    println!("smoke: scenario {} passed", scenario.name());
    let _ = fs::remove_dir_all(&env.root);
}

/// The terminal area, which has no terminal at launch.
async fn clean_area(cx: &mut AsyncWindowContext, view: &Entity<AppView>) -> Entity<TerminalArea> {
    let area = view
        .read_with(cx, |v, _| v.terminals().cloned())
        .unwrap_or_else(|| fail("terminal area missing on the main screen"));
    if area.read_with(cx, |a, _| a.summary().terminals) != 0 {
        fail("a terminal was started at launch");
    }
    area
}

/// First run, a Workspace over an existing folder and saved Settings; returns the Workspace root.
///
/// At `s.set_tickets_enabled(true, cx);`: The scenarios use the Ticket UI, which is off by default.
async fn setup(cx: &mut AsyncWindowContext, view: &Entity<AppView>, env: &SmokeEnv) -> PathBuf {
    let screen = |cx: &mut AsyncWindowContext| view.read_with(cx, |v, _| v.screen());
    wait_for(cx, "first-run paint", |_| has_painted("first-run")).await;
    if screen(cx) != ScreenKind::FirstRun {
        fail("expected the first-run screen");
    }
    println!("smoke: first-run painted");

    let notes = env.root.join("notes");
    fs::create_dir_all(&notes).unwrap_or_else(|e| fail(&e.to_string()));
    let note = notes.join("a.md");
    fs::write(&note, "# keep me\n").unwrap_or_else(|e| fail(&e.to_string()));
    let ws = Workspace::init(&notes, "kiln").unwrap_or_else(|e| fail(&e.to_string()));
    if fs::read_to_string(&note).ok().as_deref() != Some("# keep me\n") {
        fail("init modified an existing file");
    }
    let ws_root = ws.root().to_path_buf();
    view.update_in(cx, |v, window, cx| v.workspace_opened(ws, window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "main paint", |_| has_painted("main")).await;
    let shown = view.read_with(cx, |v, _| v.workspace().map(|w| w.root().to_path_buf()));
    if screen(cx) != ScreenKind::Main || shown.as_deref() != Some(ws_root.as_path()) {
        fail("main view does not show the Workspace");
    }
    assert_saved_path(&env.dirs, &ws_root);
    println!("smoke: main painted for {}", ws_root.display());
    if view.read_with(cx, |v, _| v.sidebar().is_some()) {
        fail("Tickets must be off by default");
    }

    view.update_in(cx, |v, window, cx| v.open_settings(window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "settings paint", |_| has_painted("settings")).await;
    let sv = view
        .read_with(cx, |v, _| v.settings_view().cloned())
        .unwrap_or_else(|| fail("settings view missing"));
    sv.update_in(cx, |s, window, cx| {
        s.set_tickets_enabled(true, cx);
        s.set_agent_command("my-agent --fast", window, cx);
        s.add_row("UX", "https://linear.app/acme/issue/{id}", window, cx);
        s.save(cx);
    })
    .unwrap_or_else(|e| fail(&e.to_string()));
    // Save keeps Settings open, and a saved page closes without asking.
    wait_for(cx, "settings saved", |cx| {
        sv.read_with(cx, |s, cx| s.unsaved(cx)) == 0
    })
    .await;
    sv.update_in(cx, |s, window, cx| s.request_close(window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "return to main", |cx| {
        view.read_with(cx, |v, _| v.screen()) == ScreenKind::Main
    })
    .await;

    let on_disk = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    if on_disk.agent_command != "my-agent --fast" {
        fail("agent command was not persisted");
    }
    let ext = on_disk.external_prefixes.first();
    if on_disk.external_prefixes.len() != 1
        || ext.map(|e| (e.prefix.as_str(), e.url_template.as_str()))
            != Some(("UX", "https://linear.app/acme/issue/{id}"))
    {
        fail("external prefix row was not persisted");
    }
    if on_disk.workspace_path.as_deref() != Some(ws_root.as_path()) {
        fail("workspace path lost on settings save");
    }
    println!("smoke: settings persisted");

    ws_root
}

fn assert_saved_path(dirs: &Dirs, expected: &Path) {
    let s = Settings::load_from(dirs).unwrap_or_else(|e| fail(&e.to_string()));
    if s.workspace_path.as_deref() != Some(expected) {
        fail("workspace path was not saved to settings");
    }
}
