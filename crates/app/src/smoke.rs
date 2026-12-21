//! `--smoke`: drives the real UI through first-run, main and Settings, then exits.
//! Never touches the real config or data dirs.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{AsyncWindowContext, Entity};
use kiln_core::layout::{Axis, LAST_LAYOUT, LayoutStore};
use kiln_core::terminal::GridSize;
use kiln_core::{Dirs, Settings, Workspace, dirs::ENV_CONFIG_DIR, dirs::ENV_DATA_DIR};

use crate::app::{AppView, ScreenKind};
use crate::terminal_area::TerminalArea;
use crate::terminal_view::PAINTS;
use crate::ui::has_painted;

/// Enter key as the shell receives it.
const CR: &str = "\r";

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

    area.update_in(cx, |a, window, cx| a.split(Axis::Row, window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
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

    area.update_in(cx, |a, _, cx| a.save_layout("smoke", cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
    if !env.dirs.layouts_dir().join("smoke.json").is_file() {
        fail("layout file was not written");
    }
    area.update_in(cx, |a, window, cx| a.close_all(window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
    let s = summary(cx, &area);
    if s.terminals != 0 || !area.read_with(cx, |a, _| a.service().is_empty()) {
        fail("close did not remove the terminals");
    }
    println!("smoke: layout saved, all terminals closed");

    area.update_in(cx, |a, window, cx| a.load_layout("smoke", window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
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
    area.update_in(cx, |a, window, cx| a.close_all(window, cx))
        .unwrap_or_else(|e| fail(&e.to_string()));
}
