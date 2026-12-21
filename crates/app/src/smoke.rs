//! `--smoke`: drives the real UI through first-run, main and Settings, then exits.
//! Never touches the real config or data dirs.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{AsyncWindowContext, Entity};
use kiln_core::{Dirs, Settings, Workspace, dirs::ENV_CONFIG_DIR, dirs::ENV_DATA_DIR};

use crate::app::{AppView, ScreenKind};
use crate::ui::has_painted;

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
    println!("SMOKE OK");
    let _ = fs::remove_dir_all(&env.root);
}

fn assert_saved_path(dirs: &Dirs, expected: &Path) {
    let s = Settings::load_from(dirs).unwrap_or_else(|e| fail(&e.to_string()));
    if s.workspace_path.as_deref() != Some(expected) {
        fail("workspace path was not saved to settings");
    }
}
