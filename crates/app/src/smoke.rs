//! `--smoke`: drives the real UI through first-run, main and Settings, then exits.
//! Never touches the real config or data dirs.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{AsyncWindowContext, Entity};
use kiln_core::cards::CardStore;
use kiln_core::drift::resolve_card;
use kiln_core::index::Index;
use kiln_core::layout::TabSpec;
use kiln_core::layout::{Axis, LAST_LAYOUT, LayoutStore};
use kiln_core::session::{Binding, SessionState, default_hook_path, workspace_key_of};
use kiln_core::terminal::GridSize;
use kiln_core::ticket::{
    Priority, State, Ticket, create_ticket, create_ticket_with, edit_ticket, now_utc,
};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::{Dirs, Settings, Workspace, dirs::ENV_CONFIG_DIR, dirs::ENV_DATA_DIR};

use crate::app::{AppView, ScreenKind};
use crate::terminal_area::TerminalArea;
use crate::terminal_view::PAINTS;
use crate::ui::has_painted;

/// Enter key as the shell receives it.
const CR: &str = "\r";

/// The final message of the result-card step's fake agent (a JSON string body: `\n` is a newline).
const SMOKE_RESULT: &str =
    r"Smoke final message.\n\nSecond paragraph.\n\nThird.\n\nFourth.\n\nFifth.";

const TIMEOUT: Duration = Duration::from_secs(30);

/// Scratch dirs for a smoke run: a fresh folder under `KILN_CONFIG_DIR` / `KILN_DATA_DIR` when
/// set, otherwise under the OS temp dir.
pub struct SmokeEnv {
    pub root: PathBuf,
    pub dirs: Dirs,
}

impl SmokeEnv {
    pub fn new() -> Self {
        let name = format!("kiln-smoke-{}", std::process::id());
        let base = |key: &str| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map_or_else(std::env::temp_dir, PathBuf::from)
        };
        let root = base(ENV_CONFIG_DIR).join(&name);
        let data = base(ENV_DATA_DIR).join(&name).join("data");
        let dirs = Dirs::new(root.join("config"), data);
        Self { root, dirs }
    }
}

pub fn fail(msg: &str) -> ! {
    eprintln!("SMOKE FAIL: {msg}");
    std::process::exit(1);
}

async fn wait_for(
    cx: &mut AsyncWindowContext,
    what: &str,
    mut ok: impl FnMut(&mut AsyncWindowContext) -> bool,
) {
    let step = Duration::from_millis(50);
    let mut waited = Duration::ZERO;
    while !ok(cx) {
        if waited >= TIMEOUT {
            fail(&format!("timed out waiting for {what}"));
        }
        cx.background_executor().timer(step).await;
        waited += step;
    }
}

pub async fn run(cx: &mut AsyncWindowContext, view: Entity<AppView>, env: &SmokeEnv) {
    let screen = |cx: &mut AsyncWindowContext| view.read_with(cx, |v, _| v.screen());

    // 1. No workspace: first-run paints.
    wait_for(cx, "first-run paint", |_| has_painted("first-run")).await;
    if screen(cx) != ScreenKind::FirstRun {
        fail("expected the first-run screen");
    }
    println!("smoke: first-run painted");

    // 2. Bypass the picker: init a Workspace over an existing markdown folder.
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

    // 3. Settings: change the agent command, add an external prefix row, save.
    view.update_in(cx, |v, window, cx| v.open_settings(window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "settings paint", |_| has_painted("settings")).await;
    let sv = view
        .read_with(cx, |v, _| v.settings_view().cloned())
        .unwrap_or_else(|| fail("settings view missing"));
    sv.update_in(cx, |s, window, cx| {
        s.set_agent_command("my-agent --fast", window, cx);
        s.add_row("UX", "https://linear.app/acme/issue/{id}", window, cx);
        s.save(cx);
    })
    .unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "return to main", |cx| {
        view.read_with(cx, |v, _| v.screen()) == ScreenKind::Main
    })
    .await;

    // 4. Reload from disk and assert.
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

    terminals(cx, &view, env).await;
    tickets_sidebar(cx, &view, env, &ws_root).await;
    sessions(cx, &view, env, &ws_root).await;
    println!("SMOKE OK");
    let _ = fs::remove_dir_all(&env.root);
}

fn assert_saved_path(dirs: &Dirs, expected: &Path) {
    let s = Settings::load_from(dirs).unwrap_or_else(|e| fail(&e.to_string()));
    if s.workspace_path.as_deref() != Some(expected) {
        fail("workspace path was not saved to settings");
    }
}

/// 5. Terminal area: shell echo, split, save, close all, load.
async fn terminals(cx: &mut AsyncWindowContext, view: &Entity<AppView>, env: &SmokeEnv) {
    let area = view
        .read_with(cx, |v, _| v.terminals().cloned())
        .unwrap_or_else(|| fail("terminal area missing on the main screen"));
    let summary = |cx: &mut AsyncWindowContext, area: &Entity<TerminalArea>| {
        area.read_with(cx, |a, _| a.summary())
    };
    wait_for(cx, "terminal paint", |_| {
        PAINTS.load(std::sync::atomic::Ordering::Relaxed) > 0
    })
    .await;
    wait_for(cx, "one live shell", |cx| {
        let s = summary(cx, &area);
        s.terminals == 1 && s.alive == 1
    })
    .await;
    println!("smoke: terminal area painted with one shell");

    let marker =
        |cx: &mut AsyncWindowContext, area: &Entity<TerminalArea>, index: usize, text: &str| {
            let t = area
                .read_with(cx, |a, _| {
                    a.layout()
                        .terminal_ids()
                        .get(index)
                        .and_then(|id| a.terminal(*id))
                })
                .unwrap_or_else(|| fail("terminal missing"));
            t.write(format!("echo {text}{CR}").as_bytes());
            (t, text.to_string())
        };
    let (t1, text) = marker(cx, &area, 0, "kiln-smoke-marker");
    wait_for(cx, "marker in the grid", |_| {
        t1.with_model(|m| m.screen_has_line(&text))
    })
    .await;
    println!("smoke: shell output reached the grid");

    area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx));
    wait_for(cx, "two panes with live shells", |cx| {
        let s = summary(cx, &area);
        s.panes == 2 && s.terminals == 2 && s.alive == 2
    })
    .await;
    let (t2, text) = marker(cx, &area, 1, "kiln-smoke-second");
    wait_for(cx, "marker in the split pane", |_| {
        t2.with_model(|m| m.screen_has_line(&text))
    })
    .await;
    // Each pane is laid out side by side, so both grids were resized below the 100 default.
    wait_for(cx, "both panes resized to their share", |_| {
        [&t1, &t2].iter().all(|t| {
            let cols = t.with_model(|m| m.size().cols);
            (5..GridSize::DEFAULT.cols).contains(&cols)
        })
    })
    .await;
    println!("smoke: split right gave two live terminals");

    area.update(cx, |a, cx| a.save_layout("smoke", cx));
    if !env.dirs.layouts_dir().join("smoke.json").is_file() {
        fail("layout file was not written");
    }
    area.update(cx, |a, cx| a.close_all(cx));
    let s = summary(cx, &area);
    if s.terminals != 0 || !area.read_with(cx, |a, _| a.service().is_empty()) {
        fail("close did not remove the terminals");
    }
    println!("smoke: layout saved, all terminals closed");

    area.update(cx, |a, cx| a.load_layout("smoke", cx));
    wait_for(cx, "layout restored", |cx| {
        let s = summary(cx, &area);
        s.panes == 2 && s.terminals == 2 && s.alive == 2
    })
    .await;
    let last = LayoutStore::new(&env.dirs)
        .load(LAST_LAYOUT)
        .unwrap_or_else(|e| fail(&e.to_string()))
        .unwrap_or_else(|| fail("the last layout was not saved"));
    if last.pane_count() != 2 {
        fail("the last layout does not have two panes");
    }
    println!("smoke: layout loaded with 2 panes");
    area.update(cx, |a, cx| a.close_all(cx));
    detached_windows(cx, &area, env).await;
}

/// Child process for the multi-window smoke (`kiln-desktop --smoke-stream`): prints a marker
/// and 400 lines, waits for Enter, then streams 12000 more lines and stays alive until killed.
pub fn stream_child() -> ! {
    use std::io::{BufRead, Write};
    let out = std::io::stdout();
    let mut out = out.lock();
    let _ = writeln!(out, "kiln-smoke-marker");
    for i in 0..400 {
        let _ = writeln!(out, "stream {i}");
    }
    let _ = out.flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    for i in 400..12_400 {
        let _ = writeln!(out, "stream {i}");
        if i % 200 == 0 {
            let _ = out.flush();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let _ = writeln!(out, "stream done");
    let _ = out.flush();
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn os_windows(cx: &mut AsyncWindowContext) -> usize {
    cx.update(|_, cx| cx.windows().len())
        .unwrap_or_else(|e| fail(&e.to_string()))
}

// 6. Multi-window: detach a streaming tab, check the scrolled-up viewport, re-dock through
// the window-close path, save and restore a layout with a detached window.
async fn detached_windows(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
) {
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let spec = TabSpec {
        title: "stream".into(),
        program: Some(exe.display().to_string()),
        args: vec!["--smoke-stream".into()],
        cwd: None,
        doc: None,
        diff: None,
    };
    let id = area
        .update(cx, |a, cx| a.open_tab(MAIN_WINDOW, spec, cx))
        .unwrap_or_else(|| fail("could not start the stream program"));
    let t = area
        .read_with(cx, |a, _| a.terminal(id))
        .unwrap_or_else(|| fail("stream terminal missing"));
    wait_for(cx, "marker and 400 lines", |_| {
        t.with_model(|m| m.has_line_anywhere("kiln-smoke-marker") && m.history_size() >= 150)
    })
    .await;
    // Scroll up into history, as a user reading old output would.
    t.with_model(|m| m.scroll_lines(100));
    let (top, offset) = t.with_model(|m| (m.visible_top_line(), m.display_offset()));
    if !top.starts_with("stream ") || offset != 100 {
        fail(&format!(
            "could not scroll up (top {top:?}, offset {offset})"
        ));
    }
    println!("smoke: stream program running, scrolled up to {top:?}");

    // Detach: a second OS window appears, the pty is untouched.
    let paints = PAINTS.load(std::sync::atomic::Ordering::Relaxed);
    let wid = area
        .update(cx, |a, cx| a.detach(id, cx))
        .unwrap_or_else(|| fail("detach refused"));
    wait_for(cx, "two OS windows", |cx| {
        os_windows(cx) == 2 && area.read_with(cx, |a, _| a.window_handle(wid).is_some())
    })
    .await;
    wait_for(cx, "detached window paint", |_| {
        PAINTS.load(std::sync::atomic::Ordering::Relaxed) > paints
    })
    .await;
    let s = area.read_with(cx, |a, _| a.summary());
    if s.windows != 2 || s.terminals != 1 || s.alive != 1 || !t.is_alive() {
        fail("detach changed the terminal set");
    }
    if t.with_model(|m| m.visible_top_line()) != top {
        fail("detach moved the scrolled-up viewport");
    }
    println!("smoke: detached to a second window (2 OS windows)");

    // Output continues while detached; the scrolled-up viewport must not move.
    t.write(CR.as_bytes());
    let paints = PAINTS.load(std::sync::atomic::Ordering::Relaxed);
    let mut samples = 0u32;
    let mut waited = Duration::ZERO;
    while !t.with_model(|m| m.has_line_anywhere("stream done")) {
        if waited >= TIMEOUT {
            fail("the stream did not finish while detached");
        }
        let (now, off) = t.with_model(|m| (m.visible_top_line(), m.display_offset()));
        if now != top || off < 100 {
            fail(&format!(
                "viewport moved while streaming: {now:?} at offset {off}"
            ));
        }
        samples += 1;
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
        waited += Duration::from_millis(20);
    }
    let (hist, now) = t.with_model(|m| (m.history_size(), m.visible_top_line()));
    let frames = PAINTS.load(std::sync::atomic::Ordering::Relaxed) - paints;
    if now != top || hist < 12_000 || frames == 0 {
        fail(&format!(
            "after streaming: top {now:?}, history {hist}, frames {frames}"
        ));
    }
    println!("smoke: streamed while detached ({samples} samples, {frames} frames, history {hist})");

    // Re-dock through the window-close path (what the title-bar X runs).
    let os = area
        .read_with(cx, |a, _| a.window_handle(wid))
        .unwrap_or_else(|| fail("detached window handle missing"));
    area.update(cx, |a, cx| a.window_closed(wid, cx));
    cx.update(|_, cx| {
        let _ = os.update(cx, |_, window, _| window.remove_window());
    })
    .unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "one OS window after re-dock", |cx| os_windows(cx) == 1).await;
    let in_main = area.read_with(cx, |a, _| a.windows().main().terminal_ids());
    if in_main != vec![id] || !t.is_alive() {
        fail("re-dock lost the terminal or killed its program");
    }
    let (kept, same_top, hist_after) = t.with_model(|m| {
        (
            m.has_line_anywhere("kiln-smoke-marker") && m.has_line_anywhere("stream done"),
            m.visible_top_line() == top,
            m.history_size(),
        )
    });
    if !kept || !same_top || hist_after < hist {
        fail("scrollback or viewport changed across re-dock");
    }
    println!("smoke: re-docked via window close, pty alive, scrollback intact");

    // A layout saved with a detached window restores both windows.
    let wid = area
        .update(cx, |a, cx| a.detach(id, cx))
        .unwrap_or_else(|| fail("second detach refused"));
    wait_for(cx, "second window", |cx| {
        os_windows(cx) == 2 && area.read_with(cx, |a, _| a.window_handle(wid).is_some())
    })
    .await;
    area.update(cx, |a, cx| a.save_layout("smoke-windows", cx));
    let store = LayoutStore::new(&env.dirs);
    for name in ["smoke-windows", LAST_LAYOUT] {
        let saved = store
            .load(name)
            .unwrap_or_else(|e| fail(&e.to_string()))
            .unwrap_or_else(|| fail("layout not saved"));
        if saved.windows.len() != 1 || saved.spawn_specs().len() != 1 {
            fail(&format!("layout {name} lacks the detached window"));
        }
    }
    area.update(cx, |a, cx| a.close_all(cx));
    wait_for(cx, "windows closed by close all", |cx| os_windows(cx) == 1).await;
    area.update(cx, |a, cx| a.load_layout("smoke-windows", cx));
    wait_for(cx, "layout with a detached window restored", |cx| {
        let s = area.read_with(cx, |a, _| a.summary());
        os_windows(cx) == 2 && s.windows == 2 && s.terminals == 1 && s.alive == 1
    })
    .await;
    println!("smoke: layout with a detached window loaded (2 OS windows)");
    area.update(cx, |a, cx| a.close_all(cx));
    wait_for(cx, "back to one window", |cx| os_windows(cx) == 1).await;
}

/// Child process for the Session smoke (`kiln-desktop --smoke-agent [other-ticket] [--smoke-hold]`): a fake agent
/// that runs the real `kiln-hook` with Claude Code style payloads, under the env Kiln set. In a
/// Ticket Session (`KILN_TICKET`) it checks that the hook printed the Primer at `SessionStart`
/// (exit code 3 when it did not) and then prompts about `other-ticket`.
pub fn agent_child() -> ! {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let hook = default_hook_path().unwrap_or_else(|e| fail(&e.to_string()));
    let args: Vec<String> = std::env::args().collect();
    let other = args
        .iter()
        .position(|a| a == "--smoke-agent")
        .and_then(|i| args.get(i + 1))
        .filter(|a| !a.starts_with("--"))
        .cloned();
    let hold = args.iter().any(|a| a == "--smoke-hold");
    if let Some(dir) = args
        .iter()
        .position(|a| a == "--smoke-ticker")
        .and_then(|i| args.get(i + 1))
    {
        ticker_agent(&hook, Path::new(dir));
    }
    if let Some(dir) = args
        .iter()
        .position(|a| a == "--smoke-echo")
        .and_then(|i| args.get(i + 1))
    {
        echo_agent(&hook, Path::new(dir));
    }
    if args.iter().any(|a| a == "--smoke-edit") {
        // Like an agent working in its checkout: change a tracked file and create a new one.
        let edit = || -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new().append(true).open("tracked.txt")?;
            f.write_all(b"edited by the agent\n")?;
            fs::write("created.txt", "new file\n")
        };
        if let Err(e) = edit() {
            fail(&format!("fake agent cannot edit files: {e}"));
        }
    }
    let tools = args.iter().any(|a| a == "--smoke-tools");
    let result = args.iter().any(|a| a == "--smoke-result");
    let work_dir = std::env::current_dir().unwrap_or_default();
    if tools {
        // Like an agent that reads a.txt, edits b.txt, writes a new c.txt and searches.
        let edit = || -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new().append(true).open("b.txt")?;
            f.write_all(b"edited by tool\n")?;
            fs::write("c.txt", "brand new\n")
        };
        if let Err(e) = edit() {
            fail(&format!("fake agent cannot use its tools: {e}"));
        }
    }
    let ticket = std::env::var("KILN_TICKET").ok();
    let base = r#""session_id":"smoke-agent","transcript_path":"/t.jsonl","cwd":"/w""#;
    let prompt = match &other {
        Some(id) => format!("also do {id}"),
        None => "fix UX-12".to_owned(),
    };
    let mut payloads = vec![
        format!(r#"{{{base},"hook_event_name":"SessionStart","source":"startup"}}"#),
        format!(r#"{{{base},"hook_event_name":"UserPromptSubmit","prompt":"{prompt}"}}"#),
    ];
    if tools {
        let quoted = |name: &str| {
            let p = work_dir.join(name).to_string_lossy().into_owned();
            format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\""))
        };
        let mut call = |tool: &str, input: String, response: &str| {
            for event in ["PreToolUse", "PostToolUse"] {
                let extra = if event == "PostToolUse" {
                    format!(r#","tool_response":{response}"#)
                } else {
                    String::new()
                };
                payloads.push(format!(
                    r#"{{{base},"hook_event_name":"{event}","tool_name":"{tool}","tool_input":{input}{extra}}}"#
                ));
            }
        };
        call(
            "Read",
            format!(r#"{{"file_path":{}}}"#, quoted("a.txt")),
            r#"{"type":"text"}"#,
        );
        call(
            "Edit",
            format!(r#"{{"file_path":{}}}"#, quoted("b.txt")),
            "{}",
        );
        call(
            "Write",
            format!(
                r#"{{"file_path":{},"content":"brand new"}}"#,
                quoted("c.txt")
            ),
            r#"{"type":"create"}"#,
        );
        call("Grep", r#"{"pattern":"needle"}"#.to_owned(), "{}");
    }
    if result {
        payloads.push(format!(
            r#"{{{base},"hook_event_name":"Stop","last_assistant_message":"{SMOKE_RESULT}"}}"#
        ));
    } else {
        payloads.push(format!(r#"{{{base},"hook_event_name":"Stop"}}"#));
    }
    payloads.push(format!(
        r#"{{{base},"hook_event_name":"SessionEnd","reason":"other"}}"#
    ));
    let mut code = 0;
    for (n, payload) in payloads.iter().enumerate() {
        if hold && n > 0 {
            // Stay alive (Session running) until Kiln closes the terminal.
            std::thread::sleep(Duration::from_secs(25));
            std::process::exit(code);
        }
        let mut child = Command::new(&hook)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| fail(&format!("cannot run kiln-hook: {e}")));
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload.as_bytes());
        }
        let out = child
            .wait_with_output()
            .map(|o| o.stdout)
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&out);
        if n == 0
            && let Some(id) = &ticket
            && !(text.contains("additionalContext") && text.contains(id.as_str()))
        {
            code = 3;
        }
        if n > 0 && !text.is_empty() {
            code = 4; // only SessionStart may print
        }
    }
    std::process::exit(code);
}

/// Runs the real `kiln-hook` with `payload` on stdin.
fn run_hook(hook: &Path, payload: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| fail(&format!("cannot run kiln-hook: {e}")));
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
    }
    let _ = child.wait_with_output();
}

/// A Claude Code transcript line of an assistant message (`usage` is the JSON inside).
fn transcript_line(ts: &str, id: &str, usage: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","requestId":"req_{id}","message":{{"id":"{id}","role":"assistant","usage":{{{usage}}}}}}}"#
    )
}

/// The fake agent of the Ticker step (`--smoke-ticker <dir>`): writes a transcript with two
/// assistant messages (one of them twice), asks for permission to run `ls` (a `PreToolUse` and a
/// permission `Notification`), waits for `<dir>/proceed`, completes the call, then stays alive.
fn ticker_agent(hook: &Path, dir: &Path) -> ! {
    let transcript = dir.join("transcript.jsonl");
    let ts = kiln_core::events::format_ts(kiln_core::time::OffsetDateTime::now_utc());
    let m1 = transcript_line(
        &ts,
        "msg_1",
        r#""input_tokens":100,"output_tokens":20,"cache_read_input_tokens":1000"#,
    );
    let m2 = transcript_line(&ts, "msg_2", r#""input_tokens":50,"output_tokens":30"#);
    if let Err(e) = fs::write(&transcript, format!("{m1}\n{m1}\n{m2}\n")) {
        fail(&format!("fake agent cannot write its transcript: {e}"));
    }
    let path = transcript
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let base = format!(r#""session_id":"smoke-agent","transcript_path":"{path}","cwd":"/w""#);
    let tool = r#""tool_name":"Bash","tool_input":{"command":"ls"}"#;
    run_hook(
        hook,
        &format!(r#"{{{base},"hook_event_name":"SessionStart","source":"startup"}}"#),
    );
    run_hook(
        hook,
        &format!(r#"{{{base},"hook_event_name":"PreToolUse",{tool}}}"#),
    );
    run_hook(
        hook,
        &format!(
            r#"{{{base},"hook_event_name":"Notification","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt"}}"#
        ),
    );
    for _ in 0..250 {
        if dir.join("proceed").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run_hook(
        hook,
        &format!(
            r#"{{{base},"hook_event_name":"PostToolUse",{tool},"tool_response":{{"stdout":"a.txt"}}}}"#
        ),
    );
    std::thread::sleep(Duration::from_secs(25));
    std::process::exit(0);
}

/// The fake agent of the accept step (`--smoke-echo <dir>`): idle after `SessionStart` and `Stop`,
/// bracketed paste enabled, everything typed into it appended to `<dir>/received.txt` (and answered
/// with `UserPromptSubmit` + `Stop`, like an agent that took a prompt). `<dir>/prompt` makes it ask
/// for permission, `<dir>/proceed` completes the call, `<dir>/quit` ends the Session.
fn echo_agent(hook: &Path, dir: &Path) -> ! {
    use std::io::{Read, Write};
    let fire = |hook: &Path, name: &str, extra: &str| {
        let base = r#""session_id":"smoke-echo","transcript_path":"/t.jsonl","cwd":"/w""#;
        run_hook(
            hook,
            &format!(r#"{{{base},"hook_event_name":"{name}"{extra}}}"#),
        );
    };
    let tool = r#","tool_name":"Bash","tool_input":{"command":"ls"}"#;
    fire(hook, "SessionStart", r#","source":"startup""#);
    fire(hook, "Stop", "");
    print!("\x1b[?2004h");
    let _ = std::io::stdout().flush();
    let (reader_hook, received) = (hook.to_path_buf(), dir.join("received.txt"));
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut stdin = std::io::stdin();
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Ok(mut f) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&received)
            {
                let _ = f.write_all(&buf[..n]);
            }
            let base = r#""session_id":"smoke-echo","transcript_path":"/t.jsonl","cwd":"/w""#;
            for payload in [
                format!(r#"{{{base},"hook_event_name":"UserPromptSubmit","prompt":"input"}}"#),
                format!(r#"{{{base},"hook_event_name":"Stop"}}"#),
            ] {
                run_hook(&reader_hook, &payload);
            }
        }
    });
    let (mut asked, mut proceeded) = (false, false);
    for _ in 0..1200 {
        if dir.join("quit").exists() {
            fire(hook, "SessionEnd", r#","reason":"other""#);
            std::process::exit(0);
        }
        if !asked && dir.join("prompt").exists() {
            asked = true;
            fire(hook, "PreToolUse", tool);
            fire(
                hook,
                "Notification",
                r#","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt""#,
            );
        }
        if asked && !proceeded && dir.join("proceed").exists() {
            proceeded = true;
            fire(
                hook,
                "PostToolUse",
                &format!(r#"{tool},"tool_response":{{"stdout":"a.txt"}}"#),
            );
            fire(hook, "Stop", "");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::process::exit(0);
}

fn git_ok(dir: &Path, args: &[&str]) -> bool {
    std::process::Command::new("git")
        .args(["-c", "user.name=kiln", "-c", "user.email=kiln@example.test"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Step 10, git: a Ticket Session in a repository gets start and end snapshots and its diff shows
/// the agent's modified and new file; two held Sessions in one checkout raise one shared-checkout
/// card and warn on both chips; a Session started with "Use worktree" runs in its own worktree
/// and does not.
async fn git_snapshots(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use kiln_core::git::report::{SessionDiff, session_diff};
    use kiln_core::git::shared::{is_shared, sessions_of};

    let repo = env.root.join("smoke-repo");
    fs::create_dir_all(&repo).unwrap_or_else(|e| fail(&e.to_string()));
    let ready = git_ok(&repo, &["init", "-q"])
        && fs::write(repo.join("tracked.txt"), "one\n").is_ok()
        && fs::write(repo.join("a.txt"), "read me\n").is_ok()
        && fs::write(repo.join("b.txt"), "edit me\n").is_ok()
        && git_ok(&repo, &["add", "-A"])
        && git_ok(&repo, &["commit", "-q", "-m", "init"]);
    if !ready {
        println!("smoke: git is not available, skipping the git step");
        return;
    }
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let key = workspace_key_of(&ws);
    let ticket =
        create_ticket(&ws, "Smoke git ticket", None).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-edit", exe.display());
    settings.worktrees_dir = env
        .root
        .join("smoke-worktrees")
        .to_string_lossy()
        .into_owned();
    area.update(cx, |a, _| a.set_cwd(repo.clone()));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));

    // 1. A Ticket Session whose agent edits one file and creates another.
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.clone()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the git Session: {e}")));
    let id = id.as_str().to_owned();
    wait_for(cx, "the end snapshot", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index
            .snapshots(&id)
            .is_ok_and(|rows| rows.iter().filter(|r| r.is_ok()).count() == 2)
    })
    .await;
    let record = index.session(&id).unwrap_or_else(|e| fail(&e.to_string()));
    let SessionDiff::Diff(diff) =
        session_diff(&index, &record).unwrap_or_else(|e| fail(&e.to_string()))
    else {
        fail("the Session has no diff");
    };
    let got: Vec<(char, String, Option<u64>, Option<u64>)> = diff
        .files
        .iter()
        .map(|f| (f.status, f.path.clone(), f.added, f.removed))
        .collect();
    let want = [
        ('A', "created.txt".to_owned(), Some(1), Some(0)),
        ('M', "tracked.txt".to_owned(), Some(1), Some(0)),
    ];
    if got != want || diff.live {
        fail(&format!(
            "unexpected Session diff: {got:?} (live {})",
            diff.live
        ));
    }
    println!("smoke: Session diff shows 1 M and 1 A (+2 -0): {got:?}");
    area.update(cx, |a, acx| a.close_all(acx));
    diff_panel_step(cx, view, area, env, &mut index, &settings, &tid).await;

    // 2. Two held Sessions in one checkout: one card, a warning on both chips.
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-hold", exe.display());
    let mut held = Vec::new();
    for _ in 0..2 {
        let id = area
            .update(cx, |a, acx| {
                a.start_session_with(MAIN_WINDOW, &settings, Binding::Scratch, acx)
            })
            .unwrap_or_else(|e| fail(&format!("could not start a held Session: {e}")));
        let id = id.as_str().to_owned();
        wait_for(cx, "the held Session's start snapshot", |_| {
            let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
            index
                .snapshots(&id)
                .is_ok_and(|rows| rows.iter().any(|r| r.is_ok()))
        })
        .await;
        held.push(id);
    }
    let store = CardStore::new(env.dirs.cards_file());
    wait_for(cx, "the shared-checkout card", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        store.open_for(&key).is_ok_and(|c| c.iter().any(is_shared))
    })
    .await;
    let shared_cards: Vec<_> = store
        .open_for(&key)
        .unwrap_or_else(|e| fail(&e.to_string()))
        .into_iter()
        .filter(is_shared)
        .collect();
    let mut pair = held.clone();
    pair.sort();
    if shared_cards.len() != 1 || sessions_of(&shared_cards[0]) != pair {
        fail(&format!(
            "expected one shared-checkout card for {pair:?}, got {shared_cards:?}"
        ));
    }
    wait_for(cx, "warning glyphs on both chips", |cx| {
        area.read_with(cx, |a, _| {
            let chips = a.chips();
            held.iter()
                .all(|h| chips.iter().any(|c| c.session == *h && c.shared))
        })
    })
    .await;
    println!("smoke: shared-checkout card raised once; both chips carry the warning");

    // 3. A Ticket Session started with "Use worktree" runs in its own worktree: no new warning.
    let wt = area
        .update(cx, |a, acx| {
            a.start_session_opts(
                MAIN_WINDOW,
                &settings,
                Binding::Ticket(tid.clone()),
                true,
                acx,
            )
        })
        .unwrap_or_else(|e| fail(&format!("could not start the worktree Session: {e}")));
    let wt = wt.as_str().to_owned();
    wait_for(cx, "the worktree chip", |cx| {
        area.read_with(cx, |a, _| {
            a.chips().iter().any(|c| {
                c.session == wt && c.worktree.as_deref() == Some(tid.as_str()) && !c.shared
            })
        })
    })
    .await;
    let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
    let n = store
        .open_for(&key)
        .unwrap_or_else(|e| fail(&e.to_string()))
        .into_iter()
        .filter(is_shared)
        .count();
    if n != 1 {
        fail(&format!(
            "the worktree Session changed the shared-checkout cards ({n})"
        ));
    }
    println!("smoke: worktree Session {wt} runs in its own worktree, no extra warning");
    area.update(cx, |a, acx| {
        a.close_all(acx);
        a.set_cwd(ws_root.to_path_buf());
    });
}

/// Step 11, diff panel and file activity (7.2): a Ticket Session whose fake agent reads a.txt,
/// edits b.txt, writes a new c.txt and searches. After it ends the panel's activity shows all
/// four, the diff list shows the edit and the new file, a diff tab for b.txt holds one hunk with
/// the edit, and a saved layout with that tab reloads it.
async fn diff_panel_step(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    index: &mut Index,
    settings: &Settings,
    tid: &str,
) {
    use crate::diff_panel::{PanelTab, Sel, Subject};
    use crate::diff_view::ViewState;
    use kiln_core::activity::ActivityKind;
    use kiln_core::git::patch::LineKind;
    use kiln_core::layout::DiffTarget;

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = settings.clone();
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-tools", exe.display());
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.to_owned()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the tools Session: {e}")));
    let id = id.as_str().to_owned();
    wait_for(cx, "the tools Session's end snapshot", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index
            .snapshots(&id)
            .is_ok_and(|rows| rows.iter().filter(|r| r.is_ok()).count() == 2)
    })
    .await;

    // Open the panel on the Ticket and select that Session.
    view.update(cx, |v, vcx| v.set_diff_panel_collapsed(false, vcx));
    let panel = view
        .read_with(cx, |v, _| v.diff_panel().cloned())
        .unwrap_or_else(|| fail("diff panel missing"));
    let (sid, ticket) = (id.clone(), tid.to_owned());
    panel.update(cx, |p, pcx| {
        p.pin(Subject::Ticket(ticket), Some(sid), pcx);
        p.set_tab(PanelTab::Files, pcx);
    });
    wait_for(cx, "the panel to list the Session", |cx| {
        panel.read_with(cx, |p, _| {
            p.overview().sessions.iter().any(|r| r.record.id == id)
        })
    })
    .await;
    panel.update(cx, |p, pcx| p.select(Sel::Session(id.clone()), pcx));
    wait_for(cx, "the panel's activity", |cx| {
        panel.read_with(cx, |p, _| {
            p.selected() == Some(&Sel::Session(id.clone()))
                && !p.is_loading()
                && !p.activity().is_empty()
        })
    })
    .await;
    let got: Vec<(ActivityKind, String)> = panel.read_with(cx, |p, _| {
        p.activity()
            .iter()
            .map(|e| {
                let what = e
                    .path
                    .clone()
                    .or_else(|| e.detail.clone())
                    .unwrap_or_default();
                (e.kind, what)
            })
            .collect()
    });
    let want = [
        (ActivityKind::Read, "a.txt"),
        (ActivityKind::Edited, "b.txt"),
        (ActivityKind::Created, "c.txt"),
        (ActivityKind::Searched, "needle"),
    ];
    if got.len() != want.len() || got.iter().zip(want).any(|(g, w)| g.0 != w.0 || g.1 != w.1) {
        fail(&format!("unexpected file activity: {got:?}"));
    }
    let (line, touched) = panel.read_with(cx, |p, _| {
        (
            p.session_lines().into_iter().find(|l| l.id == id),
            p.file_activity().len(),
        )
    });
    if line.map(|l| l.files) != Some("2 files".to_owned()) || touched != 3 {
        fail(&format!(
            "unexpected panel summary: {touched} files touched"
        ));
    }
    println!(
        "smoke: activity view-model shows Read a.txt, Edited b.txt, Created c.txt, Searched: {got:?}"
    );
    let changed: Vec<String> = panel.update(cx, |p, pcx| {
        p.set_tab(PanelTab::Diff, pcx);
        p.rows()
            .iter()
            .filter_map(|r| match r {
                crate::diff_panel::ListRow::Change { change, .. } => Some(change.path.clone()),
                _ => None,
            })
            .collect()
    });
    if changed != ["b.txt", "c.txt"] {
        fail(&format!("unexpected diff list in the panel: {changed:?}"));
    }

    // A diff tab for b.txt: one hunk with the edit.
    if !panel.update(cx, |p, pcx| p.open_diff("b.txt", pcx)) {
        fail("the panel would not open b.txt's diff");
    }
    let target = DiffTarget::session(id.clone(), "b.txt");
    let find_view = |cx: &mut AsyncWindowContext| {
        area.read_with(cx, |a, _| {
            a.windows().terminal_ids().into_iter().find_map(|t| {
                let v = a.diff_view(t)?;
                (a.windows().tab(t)?.spec.diff.as_ref() == Some(&target)).then(|| v.clone())
            })
        })
    };
    let ready = |cx: &mut AsyncWindowContext| {
        find_view(cx)
            .is_some_and(|v| v.read_with(cx, |v, _| matches!(v.state(), ViewState::Ready(_))))
    };
    wait_for(cx, "the diff tab to load", |cx| ready(cx)).await;
    let dv = find_view(cx).unwrap_or_else(|| fail("diff tab missing"));
    let (hunks, added): (usize, Vec<String>) = dv.read_with(cx, |v, _| {
        let p = v.patch_model();
        (
            p.map_or(0, |p| p.hunks.len()),
            p.map(|p| {
                p.hunks
                    .iter()
                    .flat_map(|h| &h.lines)
                    .filter(|l| l.kind == LineKind::Added)
                    .map(|l| l.text.clone())
                    .collect()
            })
            .unwrap_or_default(),
        )
    });
    if hunks != 1 || added != ["edited by tool"] {
        fail(&format!(
            "unexpected patch for b.txt: {hunks} hunk(s), added {added:?}"
        ));
    }
    println!("smoke: diff tab for b.txt has 1 hunk with the edit");

    // The layout with the diff tab reloads it.
    area.update(cx, |a, acx| a.save_layout("smoke-diff", acx));
    area.update(cx, |a, acx| a.close_all(acx));
    if find_view(cx).is_some() {
        fail("the diff tab survived close_all");
    }
    area.update(cx, |a, acx| a.load_layout("smoke-diff", acx));
    wait_for(cx, "the reloaded diff tab", |cx| ready(cx)).await;
    println!("smoke: a saved layout reloads the diff tab");
    review_step(cx, area, &panel, env, index, &settings, &id).await;
    accept_step(
        cx,
        area,
        &panel,
        env,
        index.workspace().root(),
        &settings,
        &id,
    )
    .await;
    view.update(cx, |v, vcx| v.set_diff_panel_collapsed(true, vcx));
    area.update(cx, |a, acx| a.close_all(acx));
}

/// Step 11b, review (9.1): the fake reviewer in both CLIs' output formats answers for the tools
/// Session's diff. Codex format: two finding Decision cards (accept / dismiss) and the run listed
/// under the Session, its output openable as a tab. Copilot format: the same findings, no
/// duplicate cards. Then invalid output: one Info card.
async fn review_step(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    panel: &Entity<crate::diff_panel::DiffPanel>,
    env: &SmokeEnv,
    index: &mut Index,
    settings: &Settings,
    session: &str,
) {
    use crate::diff_panel::Sel;
    use kiln_core::ReviewerCli;
    use kiln_core::cards::CardKind;
    use kiln_core::review::cards::is_finding;

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let ws = index.workspace().clone();
    let cards = || {
        CardStore::new(env.dirs.cards_file())
            .load()
            .unwrap_or_else(|e| fail(&e.to_string()))
            .cards
    };
    let configure = |cx: &mut AsyncWindowContext, reviewer: ReviewerCli, extra: &str| {
        let mut s = settings.clone();
        s.reviewer_cli = reviewer;
        s.review_timeout_secs = 60;
        s.reviewer_command = Some(format!(
            "\"{}\" --smoke-reviewer {} {extra}",
            exe.display(),
            reviewer.as_str()
        ));
        let ws = ws.clone();
        area.update(cx, |a, _| a.set_context(ws, s));
    };

    // Not configured: the button is blocked with a hint.
    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
    let blocked = panel.read_with(cx, |p, app| p.review_blocked(app));
    if !blocked.is_some_and(|b| b.contains("Reviewer CLI")) {
        fail("Review is not disabled while no reviewer is chosen");
    }

    // Codex format, with an output file.
    let out_file = env.root.join("review-last-message.txt");
    configure(
        cx,
        ReviewerCli::Codex,
        &format!("canned=two out=\"{}\"", out_file.display()),
    );
    let sid = session.to_owned();
    panel.update(cx, |p, pcx| {
        p.select(Sel::Session(sid), pcx);
        p.start_review(pcx);
    });
    if !panel.read_with(cx, |p, _| p.reviewing()) {
        fail("Review did not start");
    }
    if panel
        .read_with(cx, |p, app| p.review_blocked(app))
        .is_none()
    {
        fail("a second review can start while one runs");
    }
    wait_for(cx, "the review's finding cards", |_| {
        cards().iter().filter(|c| is_finding(c)).count() == 2
    })
    .await;
    let found: Vec<_> = cards().into_iter().filter(is_finding).collect();
    let titles: Vec<&str> = found.iter().map(|c| c.title.as_str()).collect();
    let options_ok = found.iter().all(|c| {
        c.kind == CardKind::Decision
            && c.options.iter().map(|o| o.key.as_str()).collect::<Vec<_>>() == ["accept", "dismiss"]
            && c.session.as_ref().map(|s| s.as_str()) == Some(session)
    });
    if titles
        != [
            "[high] Unchecked index can panic",
            "[low] Result of write is ignored",
        ]
        || !options_ok
    {
        fail(&format!("unexpected finding cards: {titles:?}"));
    }
    if !out_file.is_file() {
        fail("the fake Codex did not write its output file");
    }
    wait_for(cx, "the review run in the panel", |cx| {
        panel.read_with(cx, |p, app| {
            !p.reviewing() && p.review_lines(app).iter().any(|l| l.status == "2 findings")
        })
    })
    .await;
    println!("smoke: review (codex format) raised {titles:?}");

    // "Show reviewer output" opens the background terminal as a tab.
    let terminal = panel
        .read_with(cx, |p, app| p.review_lines(app))
        .into_iter()
        .find_map(|l| l.terminal)
        .unwrap_or_else(|| fail("the review run lost its terminal"));
    panel.update(cx, |p, pcx| p.show_review_output(terminal, pcx));
    let shown = area.read_with(cx, |a, _| {
        a.windows()
            .terminal_ids()
            .into_iter()
            .any(|t| t.0 == terminal)
    });
    if !shown {
        fail("Show reviewer output did not open a tab");
    }
    println!("smoke: the reviewer's output opens as a tab");

    // Copilot format: the same findings are not raised twice.
    configure(cx, ReviewerCli::Copilot, "canned=two");
    panel.update(cx, |p, pcx| {
        p.select(Sel::Session(session.to_owned()), pcx);
        p.start_review(pcx);
    });
    wait_for(cx, "the copilot-format review", |cx| {
        // The panel follows focus, which the reviewer's output tab took; read the log instead.
        let done = kiln_core::review::ReviewStore::new(env.dirs.reviews_file())
            .load()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.finished.as_ref().is_some_and(|f| f.findings == 2))
            .count();
        done == 2 && !panel.read_with(cx, |p, _| p.reviewing())
    })
    .await;
    if cards().iter().filter(|c| is_finding(c)).count() != 2 {
        fail("a repeated review raised duplicate finding cards");
    }
    println!("smoke: review (copilot format) found the same 2, no duplicate cards");

    // Invalid output: one Info card.
    configure(cx, ReviewerCli::Codex, "canned=invalid");
    panel.update(cx, |p, pcx| {
        p.select(Sel::Session(session.to_owned()), pcx);
        p.start_review(pcx);
    });
    wait_for(cx, "the invalid-output card", |_| {
        cards()
            .iter()
            .any(|c| c.kind == CardKind::Info && c.title == "Review produced no valid findings")
    })
    .await;
    wait_for(cx, "the panel to settle", |cx| {
        panel.read_with(cx, |p, _| !p.reviewing())
    })
    .await;
    println!("smoke: invalid reviewer output raised an Info card");
    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
}

/// Step 11c, accept and dismiss (9.2). First on the review's real finding cards for the ended tools
/// Session: dismissing sends nothing and a repeated review does not bring the finding back;
/// accepting queues a delivery that stays pending ("the Session has ended") until it is cancelled.
/// Then on a live fake agent in a real terminal: accepting at a permission prompt writes nothing
/// and shows why, the answer lets it through once, two accepts go out as one paste, a double
/// accept queues once, and an ended Session is never written to.
async fn accept_step(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    panel: &Entity<crate::diff_panel::DiffPanel>,
    env: &SmokeEnv,
    ws_root: &Path,
    settings: &Settings,
    tools_session: &str,
) {
    use kiln_core::cards::Card;
    use kiln_core::review::cards::is_finding;
    use kiln_core::review::deliver::DeliveryStore;

    let store = CardStore::new(env.dirs.cards_file());
    let deliveries = || {
        DeliveryStore::for_dirs(&env.dirs)
            .load()
            .unwrap_or_else(|e| fail(&e.to_string()))
    };
    let open_findings = || -> Vec<Card> {
        store
            .load()
            .unwrap_or_else(|e| fail(&e.to_string()))
            .cards
            .into_iter()
            .filter(|c| c.is_open() && is_finding(c))
            .collect()
    };
    let label = |cx: &mut AsyncWindowContext, id: &str| {
        area.read_with(cx, |a, _| a.delivery_view(id).map(|d| d.label))
    };

    // Dismiss one real finding, accept the other (its Session ended).
    let found = open_findings();
    let find = |part: &str| {
        found
            .iter()
            .find(|c| c.title.contains(part))
            .cloned()
            .unwrap_or_else(|| fail(&format!("no finding card with {part:?}")))
    };
    let (accepted, dismissed) = (find("Unchecked index"), find("Result of write"));
    if found
        .iter()
        .any(|c| c.session.as_ref().map(|s| s.as_str()) != Some(tools_session))
    {
        fail("a finding card is not about the tools Session");
    }
    area.update(cx, |a, acx| {
        a.resolve_card_option(&dismissed.id, "dismiss", acx)
    });
    if !deliveries().is_empty() {
        fail("dismissing queued a delivery");
    }
    area.update(cx, |a, acx| {
        a.resolve_card_option(&accepted.id, "accept", acx)
    });
    area.update(cx, |a, acx| {
        a.resolve_card_option(&accepted.id, "accept", acx)
    });
    if deliveries().len() != 1 {
        fail("a double accept queued twice");
    }
    wait_for(
        cx,
        "the ended Session's delivery to show why it waits",
        |cx| label(cx, &accepted.id).is_some_and(|l| l.contains("Session has ended")),
    )
    .await;
    println!(
        "smoke: accepted finding for an ended Session stays pending (\"the Session has ended\"); dismiss sent nothing"
    );

    // Cancelling gives up the delivery.
    area.update(cx, |a, acx| a.cancel_delivery(&accepted.id, acx));
    if label(cx, &accepted.id).as_deref() != Some("Not sent (cancelled)") {
        fail("cancelling did not show");
    }

    // A repeated review brings back the accepted finding (still there) but not the dismissed one.
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let finished = || {
        kiln_core::review::ReviewStore::new(env.dirs.reviews_file())
            .load()
            .unwrap_or_default()
            .iter()
            .filter(|r| r.finished.is_some())
            .count()
    };
    let before = finished();
    let mut rs = settings.clone();
    rs.reviewer_cli = kiln_core::ReviewerCli::Codex;
    rs.review_timeout_secs = 60;
    rs.reviewer_command = Some(format!(
        "\"{}\" --smoke-reviewer codex canned=two",
        exe.display()
    ));
    let ws0 = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    area.update(cx, |a, _| a.set_context(ws0.clone(), rs));
    let sel = tools_session.to_owned();
    panel.update(cx, |p, pcx| {
        p.select(crate::diff_panel::Sel::Session(sel), pcx);
        p.start_review(pcx);
    });
    wait_for(cx, "the repeated review", |cx| {
        finished() > before && !panel.read_with(cx, |p, _| p.reviewing())
    })
    .await;
    let again: Vec<String> = open_findings().into_iter().map(|c| c.title).collect();
    if again != ["[high] Unchecked index can panic"] {
        fail(&format!("repeated review raised {again:?}"));
    }
    for c in open_findings() {
        area.update(cx, |a, acx| a.resolve_card_option(&c.id, "dismiss", acx));
    }
    println!("smoke: a repeated review did not bring back the dismissed finding");

    // A live agent.
    let dir = env.root.join("smoke-echo");
    fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&e.to_string()));
    let received = || fs::read_to_string(dir.join("received.txt")).unwrap_or_default();
    let mut fake = settings.clone();
    fake.agent_command = format!(
        "\"{}\" --smoke-agent --smoke-echo \"{}\"",
        exe.display(),
        dir.display()
    );
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    area.update(cx, |a, _| a.set_context(ws.clone(), fake.clone()));
    let session = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &fake, Binding::Scratch, acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the echo Session: {e}")));
    let key = workspace_key_of(&ws);
    let run = kiln_core::review::Started {
        id: "smoke-echo-review".into(),
        reviewer: "codex".into(),
        prompt_version: "v1".into(),
        scope: kiln_core::review::Scope::Session,
        ticket: None,
        session: Some(session.to_string()),
        workspace: key.clone(),
        repo: ws_root.to_string_lossy().into_owned(),
        from: "a".into(),
        to: "b".into(),
        files: 1,
        omitted: 0,
        pid: std::process::id(),
        terminal: None,
        dir: String::new(),
        at: kiln_core::time::OffsetDateTime::now_utc(),
    };
    let finding = |title: &str| -> String {
        let f = kiln_core::review::schema::Finding {
            id: title.into(),
            severity: kiln_core::review::schema::Severity::High,
            file: "a.rs".into(),
            line: Some(1),
            title: title.into(),
            // An escape sequence in the model's text must not reach the terminal.
            detail: format!("{title} detail\u{1b}[31m"),
            suggestion: None,
        };
        let c = kiln_core::review::cards::finding_card(&run, &f);
        store
            .append_created(&c)
            .unwrap_or_else(|e| fail(&e.to_string()));
        c.id
    };
    let (ca, cb, cc, cd) = (
        finding("Echo A"),
        finding("Echo B"),
        finding("Echo C"),
        finding("Echo D"),
    );
    let sid = session.to_string();
    wait_for(cx, "the echo agent to be running and idle", |cx| {
        area.read_with(cx, |a, _| {
            a.sessions()
                .iter()
                .any(|s| s.id == sid && s.state == SessionState::Running)
        })
    })
    .await;

    // At a permission prompt nothing is typed.
    fs::write(dir.join("prompt"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the agent's permission prompt", |cx| {
        area.read_with(cx, |a, _| {
            a.ticker_items()
                .first()
                .is_some_and(|i| i.text.contains("needs your permission"))
        })
    })
    .await;
    area.update(cx, |a, acx| a.resolve_card_option(&ca, "accept", acx));
    wait_for(cx, "the permission-prompt reason", |cx| {
        label(cx, &ca).is_some_and(|l| l.contains("permission prompt"))
    })
    .await;
    // Two more polls with the prompt open: still nothing typed.
    cx.background_executor()
        .timer(Duration::from_millis(4500))
        .await;
    if !received().is_empty() {
        fail(&format!(
            "text was typed at a permission prompt: {:?}",
            received()
        ));
    }
    if area.read_with(cx, |a, _| {
        a.delivery_view(&ca).is_some_and(|v| v.can_send_now)
    }) {
        fail("Send now is offered at a permission prompt");
    }
    println!("smoke: an accepted finding is not typed at a permission prompt and says why");

    // The prompt is answered: delivered once, as the agent's input.
    fs::write(dir.join("proceed"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the delivery after the prompt", |cx| {
        label(cx, &ca).as_deref() == Some("Sent to the agent")
    })
    .await;
    wait_for(cx, "the agent to receive the finding", |_| {
        received().contains("Echo A")
    })
    .await;
    cx.background_executor()
        .timer(Duration::from_millis(4500))
        .await;
    let got = received();
    if got.matches("- Echo A").count() != 1 || got.contains("[31m") {
        fail(&format!("unexpected input: {got:?}"));
    }
    println!("smoke: the finding reached the agent's terminal once, after the prompt");

    // Two accepts together are one paste; a double click queues once.
    wait_for(cx, "the agent to be idle again", |cx| {
        area.read_with(cx, |a, _| {
            a.ticker_items().iter().all(|i| !i.text.contains("needs"))
        })
    })
    .await;
    // The user has typed a draft in the terminal: accepted findings wait for it.
    let terminal = area
        .read_with(cx, |a, _| {
            a.sessions()
                .iter()
                .find(|s| s.id == sid)
                .and_then(|s| s.terminal)
        })
        .unwrap_or_else(|| fail("the echo Session has no terminal"));
    area.read_with(cx, |a, _| {
        a.service()
            .get(kiln_core::terminal::TerminalId(terminal))
            .map(|h| h.note_text_input(5))
    })
    .unwrap_or_else(|| fail("the echo terminal is gone"));
    for id in [&cb, &cc, &cb] {
        area.update(cx, |a, acx| a.resolve_card_option(id, "accept", acx));
    }
    wait_for(cx, "the draft reason", |cx| {
        label(cx, &cb).is_some_and(|l| l.contains("unsent text"))
    })
    .await;
    cx.background_executor()
        .timer(Duration::from_millis(4500))
        .await;
    let held = received();
    if held.contains("Echo B") || held.contains("Echo C") {
        fail(&format!("text was typed over the user's draft: {held:?}"));
    }
    if !area.read_with(cx, |a, _| {
        a.delivery_view(&cb)
            .is_some_and(|v| v.can_send_now && v.send_label == "Send after my text")
    }) {
        fail("no \"Send after my text\" for a draft");
    }
    println!("smoke: a draft in the terminal holds accepted findings back");
    area.update(cx, |a, acx| a.send_delivery_now(&cb, acx));
    if deliveries().iter().filter(|x| x.id == cb).count() != 1 {
        fail("double accept queued twice");
    }
    wait_for(cx, "both findings to be sent", |cx| {
        label(cx, &cb).as_deref() == Some("Sent to the agent")
            && label(cx, &cc).as_deref() == Some("Sent to the agent")
    })
    .await;
    wait_for(cx, "the agent to receive both", |_| {
        let r = received();
        r.contains("Echo B") && r.contains("Echo C")
    })
    .await;
    let got = received();
    let (ib, ic) = (got.find("- Echo B"), got.find("- Echo C"));
    if got.matches("- Echo B").count() != 1 || got.matches("- Echo C").count() != 1 || ib >= ic {
        fail(&format!("findings interleaved or repeated: {got:?}"));
    }
    println!("smoke: two accepted findings arrived together, in order, once each");

    // The Session ends: a later accept is never written.
    fs::write(dir.join("quit"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the echo Session to end", |cx| {
        area.read_with(cx, |a, _| {
            a.sessions()
                .iter()
                .any(|s| s.id == sid && s.state == SessionState::Ended)
        })
    })
    .await;
    let before = received();
    area.update(cx, |a, acx| a.resolve_card_option(&cd, "accept", acx));
    wait_for(cx, "the ended-Session reason", |cx| {
        label(cx, &cd).is_some_and(|l| l.contains("ended") || l.contains("closed"))
    })
    .await;
    cx.background_executor()
        .timer(Duration::from_millis(2500))
        .await;
    if received() != before {
        fail("text was written to an ended Session");
    }
    area.update(cx, |a, acx| a.cancel_delivery(&cd, acx));
    println!("smoke: accept after the Session ended wrote nothing");
    area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone()));
}

/// The text of every line of `text` as a sorted list, for a multiset comparison.
fn sorted_lines(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.lines().collect();
    v.sort_unstable();
    v
}

/// Lines in `a` that are not in `b` (multiset difference).
fn lines_only_in<'a>(a: &'a str, b: &str) -> Vec<&'a str> {
    let mut rest = sorted_lines(b);
    let mut out = Vec::new();
    for line in sorted_lines(a) {
        match rest.binary_search(&line) {
            Ok(i) => {
                rest.remove(i);
            }
            Err(_) => out.push(line),
        }
    }
    out
}

/// Step 6.1, ticket sidebar: grouping, quick-create, detail edits that touch only their own
/// lines, external edit refresh, and the running-Session dot.
async fn tickets_sidebar(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let fail_e = |e: kiln_core::Error| -> ! { fail(&e.to_string()) };
    let blocked = create_ticket(&ws, "Smoke blocked", None).unwrap_or_else(|e| fail_e(e));
    let blocker = create_ticket_with(&ws, "Smoke blocker", None, |t| {
        t.blocks.push(blocked.id.clone());
        t.set_body("Some body text\n");
    })
    .unwrap_or_else(|e| fail_e(e));
    create_ticket_with(&ws, "Smoke finished", None, |t| {
        t.state = State::Done;
        t.closed = Some(now_utc());
        t.close_reason = Some("done in smoke".into());
    })
    .unwrap_or_else(|e| fail_e(e));
    // An unknown frontmatter key that must survive the edits below.
    let path = ws.tickets_dir().join(format!("{}.md", blocker.id));
    let text = fs::read_to_string(&path).unwrap_or_else(|e| fail(&e.to_string()));
    let close = text
        .find("\n---\n")
        .unwrap_or_else(|| fail("no frontmatter end"));
    let with_key = format!("{}\nx_custom: keep{}", &text[..close], &text[close..]);
    fs::write(&path, &with_key).unwrap_or_else(|e| fail(&e.to_string()));

    // The toggle persists to ui.json (and back).
    view.update(cx, |v, cx| v.toggle_sidebar(cx));
    if !view.read_with(cx, |v, _| v.sidebar_collapsed())
        || !kiln_core::ui_state::SidebarState::load(&env.dirs).collapsed
    {
        fail("collapsing the sidebar was not remembered");
    }
    view.update(cx, |v, cx| v.toggle_sidebar(cx));
    if kiln_core::ui_state::SidebarState::load(&env.dirs).collapsed {
        fail("re-opening the sidebar was not remembered");
    }
    let sb = view
        .read_with(cx, |v, _| v.sidebar().cloned())
        .unwrap_or_else(|| fail("ticket sidebar missing"));
    wait_for(cx, "sidebar paint", |_| has_painted("sidebar")).await;
    wait_for(cx, "sidebar groups (Ready 1, Blocked 1, Done 1)", |cx| {
        sb.read_with(cx, |s, _| {
            let g = s.groups();
            s.loaded() && g.ready.len() == 1 && g.blocked.len() == 1 && g.done.len() == 1
        })
    })
    .await;
    let (ready, blocked_by) = sb.read_with(cx, |s, _| {
        (
            s.groups().ready[0].id.clone(),
            s.groups().blocked[0].blocked_by.clone(),
        )
    });
    if ready != blocker.id.to_string() || blocked_by != [blocker.id.to_string()] {
        fail(&format!(
            "unexpected groups: ready {ready}, blocked by {blocked_by:?}"
        ));
    }
    println!("smoke: sidebar groups Ready 1, Blocked 1 (by {ready}), Done 1");

    // Quick-create with tokens, then a child of the selected ticket.
    sb.update(cx, |s, cx| {
        s.quick_create("Fix login #auth !high", false, cx)
    });
    let fixed = sb
        .read_with(cx, |s, _| s.selected().map(str::to_owned))
        .unwrap_or_else(|| fail("the new ticket was not selected"));
    let t =
        Ticket::read(&ws.tickets_dir().join(format!("{fixed}.md"))).unwrap_or_else(|e| fail_e(e));
    if t.title != "Fix login" || t.labels != ["auth"] || t.priority != Some(Priority::High) {
        fail(&format!(
            "quick-create wrote {:?} {:?} {:?}",
            t.title, t.labels, t.priority
        ));
    }
    wait_for(cx, "the quick-created row", |cx| {
        sb.read_with(cx, |s, _| s.groups().ready.iter().any(|r| r.id == fixed))
    })
    .await;
    sb.update(cx, |s, cx| s.quick_create("Child task", true, cx));
    let child = sb
        .read_with(cx, |s, _| s.selected().map(str::to_owned))
        .unwrap_or_else(|| fail("the child was not selected"));
    if child != format!("{fixed}.1") {
        fail(&format!("expected child {fixed}.1, got {child}"));
    }
    wait_for(cx, "the child row indented under its parent", |cx| {
        sb.read_with(cx, |s, _| {
            s.groups()
                .ready
                .iter()
                .any(|r| r.id == child && r.depth == 1)
        })
    })
    .await;
    println!("smoke: quick-create wrote {fixed} (label auth, high) and child {child}");

    // Detail: comment and state change touch only their own lines.
    let id = blocker.id.to_string();
    sb.update(cx, |s, cx| s.open_detail(&id, cx));
    wait_for(cx, "the detail view", |cx| {
        sb.read_with(cx, |s, _| s.detail_id().as_deref() == Some(id.as_str()))
    })
    .await;
    let original = fs::read_to_string(&path).unwrap_or_else(|e| fail(&e.to_string()));
    sb.update(cx, |s, cx| s.add_comment("smoke comment", cx));
    sb.update(cx, |s, cx| s.set_state(State::InProgress, None, cx));
    let after = fs::read_to_string(&path).unwrap_or_else(|e| fail(&e.to_string()));
    let removed = lines_only_in(&original, &after);
    let added = lines_only_in(&after, &original);
    let removed_ok = removed
        .iter()
        .all(|l| l.starts_with("state:") || l.starts_with("updated:"));
    let added_ok = added.iter().all(|l| {
        l.starts_with("state: In Progress")
            || l.starts_with("updated:")
            || *l == "## Comments"
            || l.trim().is_empty()
            || (l.starts_with("- ") && l.ends_with(" user: smoke comment"))
    });
    if !removed_ok
        || !added_ok
        || !after.contains("x_custom: keep")
        || !after.contains("Some body text")
    {
        fail(&format!(
            "detail edit changed more than its fields: -{removed:?} +{added:?}"
        ));
    }
    println!("smoke: detail edits changed only state, updated and the comment");

    // An external edit refreshes the open detail.
    let renamed = "Smoke blocker renamed";
    edit_ticket(&ws, &path, |t| {
        t.title = renamed.to_owned();
        Ok(())
    })
    .unwrap_or_else(|e| fail_e(e));
    wait_for(cx, "the detail to follow an external edit", |cx| {
        sb.read_with(cx, |s, _| {
            s.detail_ticket().is_some_and(|t| t.title == renamed)
        })
    })
    .await;
    println!("smoke: an external edit refreshed the open detail");

    // Start a Session from the detail; its row shows the running dot.
    let area = view
        .read_with(cx, |v, _| v.terminals().cloned())
        .unwrap_or_else(|| fail("terminal area missing"));
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let real = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    let mut fake = real.clone();
    fake.agent_command = format!("\"{}\" --smoke-agent --smoke-hold", exe.display());
    area.update(cx, |a, _| a.set_context(ws.clone(), fake));
    sb.update(cx, |s, cx| s.start_session(cx));
    if let Some(e) = sb.read_with(cx, |s, _| s.detail_error().map(str::to_owned)) {
        fail(&e);
    }
    wait_for(cx, "the running-Session dot", |cx| {
        sb.read_with(cx, |s, _| s.row_running(&id))
    })
    .await;
    println!("smoke: running-Session dot shown on {id}");
    area.update(cx, |a, _| a.set_context(ws.clone(), real));
    area.update(cx, |a, acx| a.close_all(acx));
    sb.update(cx, |s, cx| s.close_detail(cx));
}

/// Step 7, Sessions: a Scratch Session whose agent is `--smoke-agent` reaches Ended and binds to the
/// External ticket named in its prompt.
async fn sessions(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    let area = view
        .read_with(cx, |v, _| v.terminals().cloned())
        .unwrap_or_else(|| fail("terminal area missing"));
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent", exe.display());
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Scratch, acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the Session: {e}")));
    // The tab opens once the start snapshot (git, off the UI thread) is done.
    wait_for(cx, "the Scratch tab", |cx| {
        area.read_with(cx, |a, _| {
            let l = a.layout();
            l.terminal_ids()
                .iter()
                .filter_map(|t| l.tab(*t))
                .any(|tab| a.tab_label(tab).starts_with("Scratch"))
        })
    })
    .await;
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the Session to end", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index
            .session(id.as_str())
            .is_ok_and(|s| s.state == SessionState::Ended && s.exit_code.is_some())
    })
    .await;
    // The tab title follows the binding (Scratch became UX-12), picked up by the app's poll.
    wait_for(cx, "the tab title to follow the binding", |cx| {
        area.read_with(cx, |a, _| {
            let l = a.layout();
            l.terminal_ids()
                .iter()
                .filter_map(|t| l.tab(*t))
                .any(|tab| a.tab_label(tab).starts_with("UX-12"))
        })
    })
    .await;
    let s = index
        .session(id.as_str())
        .unwrap_or_else(|e| fail(&e.to_string()));
    let ok_binding = matches!(
        &s.binding,
        Binding::External { id, url } if id == "UX-12" && url == "https://linear.app/acme/issue/UX-12"
    );
    if !ok_binding || s.events != 4 || s.prompts != 1 || s.exit_code != Some(0) {
        fail(&format!("unexpected Session record: {s:?}"));
    }
    println!(
        "smoke: Session {} ended, bound to {} ({} events)",
        s.id,
        s.binding.label(),
        s.events
    );
    area.update(cx, |a, acx| a.close_all(acx));
    drift(cx, &area, env, ws_root).await;
    working_docs(cx, &area, env, ws_root).await;
    git_snapshots(cx, view, &area, env, ws_root).await;
    result_cards(cx, view, &area, env, ws_root).await;
    ticker_step(cx, view, &area, env, ws_root).await;
}

/// Step 8, Primer and drift: a Ticket Session's agent gets the Primer at `SessionStart`, then
/// prompts about another Ticket: one open drift card, and resolving `rebind` rebinds the Session.
async fn drift(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let first = create_ticket(&ws, "Smoke first", None).unwrap_or_else(|e| fail(&e.to_string()));
    let second = create_ticket(&ws, "Smoke second", None).unwrap_or_else(|e| fail(&e.to_string()));
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent {}", exe.display(), second.id);
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(
                MAIN_WINDOW,
                &settings,
                Binding::Ticket(first.id.to_string()),
                acx,
            )
        })
        .unwrap_or_else(|e| fail(&format!("could not start the Ticket Session: {e}")));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the Ticket Session to end", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index
            .session(id.as_str())
            .is_ok_and(|s| s.state == SessionState::Ended && s.exit_code.is_some())
    })
    .await;
    let primer = env.dirs.primers_dir().join(format!("{id}.md"));
    if !fs::read_to_string(&primer).is_ok_and(|t| t.contains(&first.id.to_string())) {
        fail("the Primer file lacks the Ticket ID");
    }
    let s = index
        .session(id.as_str())
        .unwrap_or_else(|e| fail(&e.to_string()));
    // Exit code 3: the hook did not print the Primer with the Ticket ID; 4: it printed too much.
    if s.exit_code != Some(0) {
        fail(&format!(
            "the fake agent saw a bad Primer (exit {:?})",
            s.exit_code
        ));
    }
    let key = workspace_key_of(&ws);
    let store = CardStore::new(env.dirs.cards_file());
    wait_for(cx, "the drift card", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        store.open_for(&key).is_ok_and(|c| !c.is_empty())
    })
    .await;
    let open = store
        .open_for(&key)
        .unwrap_or_else(|e| fail(&e.to_string()));
    if open.len() != 1 || !open[0].title.contains(&second.id.to_string()) {
        fail(&format!("expected one drift card, got {open:?}"));
    }
    resolve_card(&ws, &env.dirs, &open[0].id, "rebind").unwrap_or_else(|e| fail(&e.to_string()));
    let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
    let bound = index
        .session(id.as_str())
        .map(|s| s.binding)
        .unwrap_or_else(|e| fail(&e.to_string()));
    if bound != Binding::Ticket(second.id.to_string()) {
        fail(&format!("Session not rebound: {bound:?}"));
    }
    println!(
        "smoke: Primer printed at SessionStart; drift card raised and resolved, Session {id} rebound to {}",
        second.id
    );
    wait_for(cx, "the tab title after the rebind", |cx| {
        area.read_with(cx, |a, _| {
            let l = a.layout();
            l.terminal_ids()
                .iter()
                .filter_map(|t| l.tab(*t))
                .any(|tab| a.tab_label(tab).starts_with(&second.id.to_string()))
        })
    })
    .await;
    area.update(cx, |a, acx| a.close_all(acx));
}

/// Step 9, header chips, Working Doc and External ticket stubs: a Ticket Session shows a chip; its
/// Working Doc is created and shown; a checkbox toggle and a paragraph edit change only their
/// bytes; the External ticket stub made by step 7 exists; the HTML helper loads a page and exits.
async fn working_docs(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use crate::terminal_area::DocTarget;
    use kiln_core::md::{BlockKind, plain};
    use kiln_core::workdoc::{self, DocKind, WorkingDoc};

    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));

    // The stub step 7's Scratch Session made when it bound to UX-12 (url from the template).
    let stub = ws_root.join("external").join("UX-12.md");
    let text = fs::read_to_string(&stub).unwrap_or_else(|e| fail(&format!("no UX-12 stub: {e}")));
    if !text.contains("id: UX-12") || !text.contains("url: 'https://linear.app/acme/issue/UX-12'") {
        fail(&format!("unexpected stub: {text}"));
    }
    println!("smoke: External ticket stub external/UX-12.md created on binding");

    // A Ticket Session whose agent stays alive: its chip appears in the header bar.
    let ticket =
        create_ticket(&ws, "Smoke chip ticket", None).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-hold", exe.display());
    let session = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.clone()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the Ticket Session: {e}")));
    wait_for(cx, "the header chip", |cx| {
        area.read_with(cx, |a, _| {
            a.chips().iter().any(|c| {
                c.label == tid && c.session == session.as_str() && c.title.contains("Smoke chip")
            })
        })
    })
    .await;
    println!("smoke: header chip for {tid} appeared");

    // Clicking the chip selects its tab; "more" shows details and the Working Doc button.
    let chip = area
        .read_with(cx, |a, _| a.chips().into_iter().next())
        .unwrap_or_else(|| fail("chip vanished"));
    area.update(cx, |a, acx| {
        a.focus_chip(&chip, acx);
        a.toggle_chip(&chip.session, acx);
    });
    if area.read_with(cx, |a, _| a.expanded_chip().map(str::to_owned)) != Some(chip.session.clone())
        || area.read_with(cx, |a, _| a.expanded_has_doc())
    {
        fail("chip did not expand, or claims a Working Doc that does not exist");
    }

    // Open the Working Doc, creating it; the viewer renders its heading.
    let target = DocTarget::Ticket(tid.clone());
    area.update(cx, |a, acx| {
        a.open_working_doc(MAIN_WINDOW, &target, true, acx)
    })
    .unwrap_or_else(|e| fail(&e));
    let doc_path = ws_root.join("tickets").join(&tid).join("doc.md");
    if fs::read_to_string(&doc_path).ok().as_deref() != Some("# Smoke chip ticket\n") {
        fail("the created Working Doc is not `# <title>`");
    }
    let doc_view = area
        .read_with(cx, |a, _| {
            a.windows()
                .terminal_ids()
                .into_iter()
                .find_map(|t| a.doc_view(t).cloned())
        })
        .unwrap_or_else(|| fail("no doc tab"));
    wait_for(cx, "the viewer to paint", |_| has_painted("doc")).await;
    let heading = doc_view.read_with(cx, |v, _| {
        v.doc().and_then(|d| match &d.blocks.first()?.kind {
            BlockKind::Heading { spans, .. } => Some(plain(spans)),
            _ => None,
        })
    });
    if heading.as_deref() != Some("Smoke chip ticket") {
        fail(&format!("viewer shows {heading:?}"));
    }
    println!("smoke: Working Doc created and rendered (heading shown)");

    // The doc tab is saved in the layout by path (version 3).
    let saved = LayoutStore::new(&env.dirs)
        .load(LAST_LAYOUT)
        .ok()
        .flatten()
        .unwrap_or_else(|| fail("no saved layout"));
    if !saved
        .spawn_specs()
        .iter()
        .any(|t| t.doc.as_deref() == Some(doc_path.as_path()))
    {
        fail("the doc tab is not in the saved layout");
    }
    // Opening it again selects the same tab instead of adding one.
    let tabs = area.read_with(cx, |a, _| a.windows().terminal_ids().len());
    area.update(cx, |a, acx| {
        a.open_working_doc(MAIN_WINDOW, &target, false, acx)
    })
    .unwrap_or_else(|e| fail(&e));
    if area.read_with(cx, |a, _| a.windows().terminal_ids().len()) != tabs {
        fail("opening the Working Doc twice added a tab");
    }

    // An agent writes the doc; the viewer reloads it.
    let body = "# Smoke chip ticket\n\nFirst paragraph.\n\n- [ ] one\n- [ ] two\n\nTail.\n";
    fs::write(&doc_path, body).unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the viewer to reload", |cx| {
        doc_view.read_with(cx, |v, _| v.text() == body)
    })
    .await;

    // Light edits: toggle one checkbox, replace one paragraph. Nothing else changes.
    let ok = doc_view.update(cx, |v, cx| {
        v.toggle(2, 1, cx) && v.edit_block_text(1, "Edited **paragraph**.", cx)
    });
    if !ok {
        let e = doc_view.read_with(cx, |v, _| v.error().map(str::to_owned));
        fail(&format!("edit failed: {e:?}"));
    }
    let expected =
        "# Smoke chip ticket\n\nEdited **paragraph**.\n\n- [ ] one\n- [x] two\n\nTail.\n";
    if fs::read_to_string(&doc_path).ok().as_deref() != Some(expected) {
        fail("the edit changed more than its own bytes");
    }
    println!("smoke: checkbox toggled and paragraph edited, other bytes untouched");

    // HTML Working Docs: the helper process loads a page and is gone afterwards.
    let html = env.root.join("smoke.html");
    fs::write(&html, "<!doctype html><title>t</title><h1>Kiln</h1>")
        .unwrap_or_else(|e| fail(&e.to_string()));
    let mut child = crate::webview::spawn_window(&html, true).unwrap_or_else(|e| fail(&e));
    let pid = child.id();
    let waited = cx
        .background_executor()
        .spawn(async move { crate::webview::wait_ok(&mut child, Duration::from_secs(60)) })
        .await;
    if let Err(e) = waited {
        fail(&format!("webview helper: {e}"));
    }
    if kiln_core::proc::is_alive(pid) {
        fail("the webview helper is still running");
    }
    println!("smoke: webview helper loaded the HTML doc and exited");

    // HTML resolves to the helper, md wins when both exist.
    let dir = ws_root.join("tickets").join(&tid);
    fs::write(dir.join("doc.html"), "<p>x</p>").unwrap_or_else(|e| fail(&e.to_string()));
    let t = Ticket::read(&ws.tickets_dir().join(format!("{tid}.md")))
        .unwrap_or_else(|e| fail(&e.to_string()));
    if !matches!(
        workdoc::resolve_for_ticket(&ws, &t),
        Some(WorkingDoc::File {
            kind: DocKind::Markdown,
            ..
        })
    ) {
        fail("doc.md should win over doc.html");
    }

    area.update(cx, |a, acx| a.close_all(acx));
}

/// Step 11, result cards (8.1): a Ticket with result cards on gets an Info card when its Session
/// ends (next to a Decision drift card), the panel lists Decisions first and condenses the Info
/// body, resolving the Decision works from the panel, and attaching the result appends a section
/// to the Working Doc without touching the bytes before it.
async fn result_cards(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use crate::cards_model::CardFilter;
    use crate::cards_panel::CardCmd;
    use kiln_core::cards::CardKind;
    use kiln_core::result::is_result;

    let repo = env.root.join("smoke-result-repo");
    fs::create_dir_all(&repo).unwrap_or_else(|e| fail(&e.to_string()));
    fs::write(repo.join("tracked.txt"), "one\n").unwrap_or_else(|e| fail(&e.to_string()));
    let in_git = git_ok(&repo, &["init", "-q"])
        && git_ok(&repo, &["add", "-A"])
        && git_ok(&repo, &["commit", "-q", "-m", "init"]);
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let key = workspace_key_of(&ws);
    let ticket = create_ticket(&ws, "Smoke result", None).unwrap_or_else(|e| fail(&e.to_string()));
    let other = create_ticket(&ws, "Smoke other", None).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    let doc = ws.tickets_dir().join(&tid).join("doc.md");
    fs::create_dir_all(doc.parent().unwrap_or(ws_root)).unwrap_or_else(|e| fail(&e.to_string()));
    let original = "# Smoke result\r\n\r\nmy own notes, no final newline";
    fs::write(&doc, original).unwrap_or_else(|e| fail(&e.to_string()));
    // The toggle in the Ticket detail writes the preference file (off by default).
    let sidebar = view
        .read_with(cx, |v, _| v.sidebar().cloned())
        .unwrap_or_else(|| fail("the sidebar is missing"));
    wait_for(cx, "the Ticket detail", |cx| {
        sidebar.update(cx, |s, scx| s.open_detail(&tid, scx));
        sidebar.read_with(cx, |s, _| s.detail_id().as_deref() == Some(tid.as_str()))
    })
    .await;
    if sidebar.read_with(cx, |s, _| s.result_cards()) {
        fail("result cards must be off by default");
    }
    sidebar.update(cx, |s, scx| s.set_result_cards(true, scx));
    if !kiln_core::ticket_prefs::TicketPrefs::load(&env.dirs).result_cards(&ws, &tid) {
        fail("the Result cards toggle was not saved");
    }

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!(
        "\"{}\" --smoke-agent {} --smoke-edit --smoke-result",
        exe.display(),
        other.id
    );
    area.update(cx, |a, _| a.set_cwd(repo.clone()));
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.clone()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the result Session: {e}")));
    let id = id.as_str().to_owned();

    // The poll raises the Info card and the drift Decision card; the app list picks them up.
    wait_for(cx, "the result and drift cards in the app", |cx| {
        area.read_with(cx, |a, _| {
            let mine = |c: &&kiln_core::cards::Card| {
                c.workspace == key && c.session.as_ref().is_some_and(|s| s.as_str() == id)
            };
            a.cards().iter().filter(mine).any(is_result)
                && a.cards()
                    .iter()
                    .filter(mine)
                    .any(|c| c.kind == CardKind::Decision)
        })
    })
    .await;
    let panel = view
        .read_with(cx, |v, cx| {
            v.main_window().map(|w| w.read(cx).cards_panel().clone())
        })
        .unwrap_or_else(|| fail("the cards panel is missing"));
    area.update(cx, |a, acx| a.set_cards_open(true, acx));
    wait_for(cx, "the cards panel paint", |_| has_painted("cards-panel")).await;

    let views = |cx: &mut AsyncWindowContext| panel.read_with(cx, |p, cx| p.views(cx));
    let listed = views(cx);
    let kinds: Vec<CardKind> = listed.iter().map(|v| v.kind).collect();
    let first_info = kinds.iter().position(|k| *k == CardKind::Info);
    let last_decision = kinds.iter().rposition(|k| *k == CardKind::Decision);
    if first_info.zip(last_decision).is_none_or(|(i, d)| d > i) {
        fail(&format!("Decisions must come before Info cards: {kinds:?}"));
    }
    let info = listed
        .iter()
        .find(|v| v.kind == CardKind::Info && v.title.contains(&id[..12]))
        .cloned()
        .unwrap_or_else(|| fail("the panel does not list the result card"));
    let decision = listed
        .iter()
        .find(|v| v.kind == CardKind::Decision && v.title.contains(&other.id.to_string()))
        .cloned()
        .unwrap_or_else(|| fail("the panel does not list the drift card"));
    let keys: Vec<&str> = decision.options.iter().map(|o| o.key.as_str()).collect();
    if keys != ["rebind", "keep", "discovered"] {
        fail(&format!("drift card options: {keys:?}"));
    }
    let option_keys: Vec<&str> = info.options.iter().map(|o| o.key.as_str()).collect();
    if option_keys != ["attach", "dismiss"] || !info.expandable || info.expanded {
        fail(&format!("result card view: {info:?}"));
    }
    if info.body.text.contains("Fifth.") || !info.body.text.starts_with("Smoke final message.") {
        fail(&format!(
            "the Info body is not condensed: {:?}",
            info.body.text
        ));
    }
    let facts = info.facts.clone().unwrap_or_default();
    let want = if in_git {
        "2 files changed"
    } else {
        "changes unknown"
    };
    if !facts.contains(want) {
        fail(&format!("facts line {facts:?} lacks {want:?}"));
    }
    // "Show full" expands in place; filters and the Ticket filter narrow the list.
    panel.update(cx, |p, cx| {
        p.handle(CardCmd::ToggleExpand(info.id.clone()), cx)
    });
    let expanded = views(cx);
    let full = expanded
        .iter()
        .find(|v| v.id == info.id)
        .map(|v| v.body.text.clone());
    if !full.is_some_and(|t| t.contains("Fifth.")) {
        fail("Show full did not expand the Info card");
    }
    panel.update(cx, |p, cx| {
        p.handle(CardCmd::ToggleExpand(info.id.clone()), cx);
        p.set_filter(CardFilter::Info, cx);
    });
    if views(cx).iter().any(|v| v.kind != CardKind::Info) {
        fail("the Info filter lists other cards");
    }
    panel.update(cx, |p, cx| p.set_filter(CardFilter::Decisions, cx));
    if views(cx).iter().any(|v| v.kind != CardKind::Decision) {
        fail("the Decisions filter lists other cards");
    }
    panel.update(cx, |p, cx| {
        p.set_filter(CardFilter::All, cx);
        p.set_ticket_only(true, cx);
    });
    area.update(cx, |a, acx| {
        a.set_detail_ticket(Some(other.id.to_string()), acx)
    });
    if views(cx).iter().any(|v| v.id == info.id) {
        fail("the Ticket filter still lists another Ticket's card");
    }
    area.update(cx, |a, acx| a.set_detail_ticket(Some(tid.clone()), acx));
    if !views(cx).iter().any(|v| v.id == info.id) {
        fail("the Ticket filter hides the open Ticket's card");
    }
    area.update(cx, |a, acx| a.set_detail_ticket(None, acx));
    panel.update(cx, |p, cx| p.set_ticket_only(false, cx));
    println!(
        "smoke: result Info card and drift Decision card listed (Decisions first, condensed, filters work)"
    );

    // Resolve the Decision card through the panel, then attach the result from the Info card.
    panel.update(cx, |p, cx| {
        p.handle(
            CardCmd::Option {
                id: decision.id.clone(),
                key: "keep".into(),
            },
            cx,
        );
    });
    let store = CardStore::new(env.dirs.cards_file());
    let resolved = |cid: &str| {
        store
            .load()
            .ok()
            .and_then(|l| l.cards.into_iter().find(|c| c.id == cid))
            .and_then(|c| c.resolved.map(|r| r.option_key))
    };
    if resolved(&decision.id).as_deref() != Some("keep")
        || views(cx).iter().any(|v| v.id == decision.id)
    {
        fail("resolving the drift card from the panel did not work");
    }
    panel.update(cx, |p, cx| {
        p.handle(
            CardCmd::Option {
                id: info.id.clone(),
                key: "attach".into(),
            },
            cx,
        );
    });
    if resolved(&info.id).as_deref() != Some("attach") {
        fail("the result card was not resolved with attach");
    }
    let after = fs::read(&doc).unwrap_or_else(|e| fail(&e.to_string()));
    let text = String::from_utf8_lossy(&after).into_owned();
    if !after.starts_with(original.as_bytes())
        || !text[original.len()..].starts_with("\r\n\r\n## Result: Session ")
        || !text.contains("Smoke final message.")
        || !text.contains("Fifth.")
        || !text.contains(want)
    {
        fail(&format!("attached Working Doc: {text:?}"));
    }
    panel.update(cx, |p, cx| p.set_show_resolved(true, cx));
    if !views(cx)
        .iter()
        .any(|v| v.id == info.id && v.resolved.is_some())
    {
        fail("Show resolved does not list the resolved card");
    }
    println!(
        "smoke: drift card resolved from the panel; result attached to doc.md, original bytes intact"
    );
    area.update(cx, |a, acx| a.set_cards_open(false, acx));
    area.update(cx, |a, acx| a.close_all(acx));
}

/// Step 12, Ticker (8.2): a Scratch Session whose fake agent asks for permission shows first as
/// "needs you"; completing the call clears it. Two transcript messages (one written twice) give
/// the usage item, an open Decision card gives the "1 decisions" badge, and the badge's action
/// opens the cards popover with the Decisions filter.
async fn ticker_step(
    cx: &mut AsyncWindowContext,
    view: &Entity<AppView>,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use crate::cards_model::CardFilter;
    use crate::ticker_model::{Dot, TickerAction, TickerKind};
    use kiln_core::cards::{Card, CardKind};

    let dir = env.root.join("smoke-ticker");
    fs::create_dir_all(&dir).unwrap_or_else(|e| fail(&e.to_string()));
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let key = workspace_key_of(&ws);
    // Cards left open by earlier steps would change the badge counts.
    let store = CardStore::new(env.dirs.cards_file());
    let leftover: Vec<Card> = store
        .load()
        .unwrap_or_else(|e| fail(&e.to_string()))
        .cards
        .into_iter()
        .filter(|c| c.workspace == key && c.is_open())
        .collect();
    for c in &leftover {
        let option = c.options.first().map(|o| o.key.clone());
        if let Some(option) = option {
            let _ = resolve_card(&ws, &env.dirs, &c.id, &option);
        }
    }
    let mut decision = Card::new(CardKind::Decision, "Smoke decision", key.clone());
    decision.body_md = "Pick one.".into();
    decision.options = vec![kiln_core::cards::CardOption {
        key: "ok".into(),
        label: "Ok".into(),
    }];
    store
        .append_created(&decision)
        .unwrap_or_else(|e| fail(&e.to_string()));

    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!(
        "\"{}\" --smoke-agent --smoke-ticker \"{}\"",
        exe.display(),
        dir.display()
    );
    area.update(cx, |a, _| a.set_cwd(ws_root.to_path_buf()));
    area.update(cx, |a, acx| {
        a.start_session_with(MAIN_WINDOW, &settings, Binding::Scratch, acx)
    })
    .unwrap_or_else(|e| fail(&format!("could not start the Ticker Session: {e}")));

    let items = |cx: &mut AsyncWindowContext| area.read_with(cx, |a, _| a.ticker_items());
    wait_for(cx, "the Ticker to show the Session as needing you", |cx| {
        items(cx)
            .first()
            .is_some_and(|i| i.kind == TickerKind::NeedsYou)
    })
    .await;
    wait_for(cx, "the Ticker's usage item", |cx| {
        items(cx).iter().any(|i| i.kind == TickerKind::Usage)
    })
    .await;
    let got = items(cx);
    let texts: Vec<(TickerKind, &str)> = got.iter().map(|i| (i.kind, i.text.as_str())).collect();
    let want = [
        (
            TickerKind::NeedsYou,
            "! Scratch needs you: Claude needs your permission to use Bash",
        ),
        (TickerKind::Decisions, "1 decisions"),
        // 100 + 20 + 1000 for msg_1 once, 50 + 30 for msg_2.
        (TickerKind::Usage, "5h: 1.2k \u{b7} 7d: 1.2k"),
    ];
    if texts != want {
        fail(&format!("unexpected Ticker items: {texts:?}"));
    }
    if got[0].dot != Some(Dot::Waiting) {
        fail("the needs-you item has no waiting dot");
    }
    wait_for(cx, "the Ticker strip paint", |_| has_painted("ticker")).await;
    println!(
        "smoke: Ticker shows the Session first as needing you, 1 decisions, and usage 5h: 1.2k"
    );

    // Completing the tool call clears the wait; the Session shows as running its last tool.
    fs::write(dir.join("proceed"), "").unwrap_or_else(|e| fail(&e.to_string()));
    wait_for(cx, "the wait to clear", |cx| {
        let now = items(cx);
        !now.iter().any(|i| i.kind == TickerKind::NeedsYou)
            && now.iter().any(|i| i.kind == TickerKind::Running)
    })
    .await;
    let now = items(cx);
    let running = now.iter().find(|i| i.kind == TickerKind::Running);
    if !running.is_some_and(|i| {
        i.text.starts_with("Scratch ") && i.text.ends_with("Bash ls \u{b7} 1 blocked")
    }) {
        fail(&format!("unexpected running item: {running:?}"));
    }
    println!(
        "smoke: Ticker cleared the wait after PostToolUse, Session running with Bash ls, 1 blocked call"
    );

    // The Decisions badge opens the popover with the Decisions filter.
    let badge = now
        .iter()
        .find(|i| i.kind == TickerKind::Decisions)
        .unwrap_or_else(|| fail("the Decisions badge is missing"));
    if badge.action != TickerAction::OpenCards(CardFilter::Decisions) {
        fail(&format!("badge action: {:?}", badge.action));
    }
    let window = view
        .read_with(cx, |v, _| v.main_window().cloned())
        .unwrap_or_else(|| fail("the main window is missing"));
    let (ticker, panel) =
        window.read_with(cx, |w, _| (w.ticker().clone(), w.cards_panel().clone()));
    ticker.update(cx, |t, tcx| t.perform(badge.action, tcx));
    let open = area.read_with(cx, |a, _| a.cards_open());
    let shown = panel.read_with(cx, |p, cx| p.views(cx));
    if !open || shown.is_empty() || shown.iter().any(|v| v.kind != CardKind::Decision) {
        fail(&format!("badge click: open {open}, cards {shown:?}"));
    }
    println!("smoke: the decisions badge opened the cards popover with the Decisions filter");
    area.update(cx, |a, acx| a.set_cards_open(false, acx));
    panel.update(cx, |p, pcx| p.set_filter(CardFilter::All, pcx));
    area.update(cx, |a, acx| a.close_all(acx));
}
