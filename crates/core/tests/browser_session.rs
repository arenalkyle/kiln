//! A Claude Session's browser (ADR-0008). No agent runs: the terminal gets a shell instead.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use kiln_core::session::{Binding, StartOptions, prepare_session_opts};
use kiln_core::terminal::TerminalService;
use kiln_core::{Dirs, Settings, Workspace, browser};

/// Every file still below `dir`, for the failure message.
fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn a_claude_session_gets_a_browser_that_ends_with_its_terminal() {
    if browser::find_browser().is_none() {
        eprintln!("skipped: no Chrome, Edge or Chromium");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("cfg"), tmp.path().join("data"));
    let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
    let settings = Settings {
        playwright_mcp_command: "npx some-mcp".into(),
        ..Settings::default()
    };
    let opts = StartOptions {
        snapshot: false,
        ..StartOptions::default()
    };
    let mut prepared = prepare_session_opts(
        &ws,
        &dirs,
        &settings,
        Path::new("kiln-hook"),
        Binding::Scratch,
        tmp.path(),
        &opts,
    )
    .unwrap();

    assert_eq!(prepared.browser_error, None);
    let browser = prepared.browser.clone().unwrap();
    let args = prepared.spawn.args.clone();
    let at = args.iter().position(|a| a == "--mcp-config").unwrap();
    assert_eq!(args[at + 2], "--settings", "{args:?}");
    let config = std::fs::read_to_string(&args[at + 1]).unwrap();
    assert!(config.contains(&browser.endpoint()), "{config}");
    assert!(browser.is_running());

    prepared.spawn.program = Some(if cfg!(windows) { "cmd.exe" } else { "sh" }.into());
    prepared.spawn.args = vec![
        if cfg!(windows) { "/c" } else { "-c" }.into(),
        "exit".into(),
    ];
    let terminals = TerminalService::new();
    let id = terminals.spawn(prepared.spawn.clone()).unwrap();
    prepared.attached(&terminals.get(id).unwrap());

    let folder = dirs.data_dir().join("browser").join(prepared.id.as_str());
    let start = Instant::now();
    while browser.is_running() || folder.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "browser left: is_running {}, terminal exit {:?}, folder exists {}, files {:?}",
            browser.is_running(),
            terminals.get(id).and_then(|t| t.exit_status()),
            folder.exists(),
            files_under(&folder),
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    terminals.close_all();
}
