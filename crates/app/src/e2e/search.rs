//! The search box: a prompt of a Session that ended long ago is found and its card opened and
//! its diff shown without the mouse.

use std::process::Command;

use gpui::{KeyUpEvent, Keystroke, PlatformInput};
use gpui_component::{Theme, ThemeMode};
use kiln_core::events::{KilnEvent, SnapKind, append_line, kiln_line};
use kiln_core::git::snapshot::{Recorded, record};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::time::OffsetDateTime;
use kiln_core::time::format_description::well_known::Rfc3339;

use super::Harness;
use super::sessions::area;

const SESSION: &str = "5ea7c4ed-0000-4000-8000-000000000001";

/// At `let then = OffsetDateTime::now_utc() - …`: Older than the day the Sessions view keeps.
///
/// At `let taken = |kind| match record(&log, SESSION, …`: Claude Code's own events, with the
/// snapshots Kiln takes around the change.
///
/// At `h.update(|window, cx| window.blur(cx));`: With nothing focused the terminal area takes the
/// keyboard, as at launch.
///
/// At `h.update(|window_, cx| window.update(cx, |w, cx| …`: The screenshots take the keyboard away,
/// so the box is closed and opened by its key.
///
/// At `h.press("tab");`: Tab from the card to its file, Enter for the diff.
///
/// At `let key = …`: A button is pressed when the key comes up.
#[test]
fn a_prompt_of_an_old_session_is_found_and_its_card_opened() {
    // Snapshots are pruned by age at start (2 x done_retention_days); keep the fixed date's.
    let mut h = Harness::sized_with("search", 900.0, Some(|s| s.done_retention_days = 3650));
    let ws = h.open_workspace();
    let area = area(&mut h);
    let repo = h.neutral().join("repo");
    std::fs::create_dir_all(&repo).expect("repo");
    let done = Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q"])
        .output()
        .expect("git");
    assert!(done.status.success(), "{done:?}");
    let folder = repo.display().to_string().replace('\\', "/");

    let then = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("a time");
    std::fs::create_dir_all(h.dirs.events_dir()).expect("events");
    let log = h.dirs.events_dir().join(format!("{SESSION}.jsonl"));
    let kiln = |event: &KilnEvent| {
        append_line(&log, &kiln_line(SESSION, then, event)).expect("event log");
    };
    let hook = |mut payload: serde_json::Value| {
        payload["cwd"] = serde_json::json!(folder);
        let ts = then.format(&Rfc3339).expect("a time");
        let line = serde_json::json!({"v": 1, "ts": ts, "session": SESSION, "payload": payload});
        append_line(&log, &format!("{line}\n")).expect("event log");
    };
    kiln(&KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: workspace_key_of(&ws),
        cwd: folder.clone(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    });
    let taken = |kind| match record(&log, SESSION, kind, &repo) {
        Recorded::Taken(_) => {}
        other => panic!("no snapshot: {other:?}"),
    };
    taken(SnapKind::Start);
    std::fs::write(repo.join("limit.rs"), "pub const LIMIT: u32 = 3;\n").expect("a file");
    hook(serde_json::json!({"hook_event_name": "UserPromptSubmit",
        "prompt": "Limit the sign-in attempts"}));
    hook(
        serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Write",
        "tool_use_id": "1",
        "tool_input": {"file_path": format!("{folder}/limit.rs")}}),
    );
    taken(SnapKind::End);
    kiln(&KilnEvent::SessionEnded {
        reason: "exit".into(),
    });
    h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| a.living_terminal(SESSION).is_some())
    });
    assert!(area.read_with(&h.cx, |a, _| a.session_card_records().is_empty()));

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    let live = panel.read_with(&h.cx, |p, _| p.live().clone());
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-shift-s"
    } else {
        "ctrl-shift-s"
    };
    h.update(|window, cx| window.blur(cx));
    h.settle();
    let before = h.update(|window, cx| window.focused(cx));
    assert!(before.is_some());
    h.press(shortcut);
    assert!(window.read_with(&h.cx, |w, _| w.search().is_some()));
    h.press("escape");
    assert!(window.read_with(&h.cx, |w, _| w.search().is_none()));
    assert!(h.update(|window, cx| window.focused(cx)) == before);
    h.press(shortcut);
    let search = window
        .read_with(&h.cx, |w, _| w.search().cloned())
        .expect("the search box");
    h.type_text("attempts");
    h.wait_for("the hit", |h| {
        search.read_with(&h.cx, |s, _| s.sessions()) == [SESSION]
    });
    h.screenshot_pending("search-box");
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending("search-box-light");
    h.update(|window, cx| Theme::change(ThemeMode::Dark, Some(window), cx));

    h.update(|window_, cx| window.update(cx, |w, cx| w.toggle_search(window_, cx)));
    h.settle();
    h.press(shortcut);
    let search = window
        .read_with(&h.cx, |w, _| w.search().cloned())
        .expect("the search box");
    h.type_text("attempts");
    h.wait_for("the hit again", |h| {
        search.read_with(&h.cx, |s, _| s.sessions()) == [SESSION]
    });
    h.press("enter");
    assert!(window.read_with(&h.cx, |w, _| w.search().is_none()));
    h.wait_for("its card with the changed file", |h| {
        live.read_with(&h.cx, |l, cx| l.open_card(cx))
            .is_some_and(|c| c.session == SESSION && !c.changed.is_empty())
    });

    h.press("tab");
    h.press("enter");
    let key = Keystroke::parse("enter").expect("keystroke");
    h.update(|window, cx| {
        let up = PlatformInput::KeyUp(KeyUpEvent { keystroke: key });
        window.dispatch_event(up, cx);
    });
    h.wait_for("the diff tab", |h| {
        area.read_with(&h.cx, |a, _| !a.cards_open())
    });
    h.finish();
}
