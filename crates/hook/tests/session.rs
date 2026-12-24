//! A fake agent drives a whole Session: `start_session` spawns it in a terminal with the env
//! Kiln sets, it runs the real `kiln-hook` with fixture payloads, and the index follows the
//! Session from Starting to Ended and binds it to an External ticket.
//!
//! The fake agent is this test executable itself: `fake_agent` does nothing unless Kiln's
//! `KILN_SESSION` is set.
#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kiln_core::events::{Entry, HookKind, read_log};
use kiln_core::index::Index;
use kiln_core::session::{Binding, SessionState, start_session};
use kiln_core::terminal::TerminalService;
use kiln_core::{Dirs, ExternalPrefix, Settings, Workspace};

const HOOK: &str = env!("CARGO_BIN_EXE_kiln-hook");

fn fixtures() -> Vec<String> {
    let base = r#""session_id":"fake-1","transcript_path":"/t.jsonl","cwd":"/w""#;
    vec![
        format!(r#"{{{base},"hook_event_name":"SessionStart","source":"startup"}}"#),
        format!(r#"{{{base},"hook_event_name":"UserPromptSubmit","prompt":"please fix UX-12"}}"#),
        format!(
            r#"{{{base},"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{{"command":"cargo test"}}}}"#
        ),
        format!(
            r#"{{{base},"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{{"command":"cargo test"}},"tool_response":{{"stdout":"ok"}}}}"#
        ),
        format!(r#"{{{base},"hook_event_name":"Stop"}}"#),
        format!(r#"{{{base},"hook_event_name":"SessionEnd","reason":"other"}}"#),
    ]
}

/// Runs only inside a Kiln-started terminal (it is the "agent").
///
/// At `let ours = std::env::var_os("KILN_DATA_DIR")`: The tests may themselves run inside Kiln: act
/// only on the data of this file's Session, which is in a temp dir.
#[test]
fn fake_agent() {
    let ours = std::env::var_os("KILN_DATA_DIR")
        .is_some_and(|d| std::path::Path::new(&d).starts_with(std::env::temp_dir()));
    if std::env::var_os("KILN_SESSION").is_none() || !ours {
        return;
    }
    for payload in fixtures() {
        let mut child = Command::new(HOOK)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    }
}

/// At `if s.state == SessionState::Ended && …`: Ended once both the SessionEnd hook and the
/// terminal exit are recorded.
///
/// At `assert!(!dirs.agent_dir().exists());`: A non-claude agent command gets no --settings file.
#[test]
fn a_session_runs_from_start_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
    let exe = std::env::current_exe().unwrap();
    let settings = Settings {
        agent_command: format!("\"{}\" --exact fake_agent --nocapture", exe.display()),
        external_prefixes: vec![ExternalPrefix {
            prefix: "UX".into(),
            url_template: "https://linear.test/{id}".into(),
        }],
        ..Settings::default()
    };
    let terminals = TerminalService::new();
    let started = start_session(
        &ws,
        &dirs,
        &settings,
        &PathBuf::from(HOOK),
        &terminals,
        Binding::Scratch,
        ws.root(),
    )
    .unwrap();

    let mut index = Index::open(&ws, &dirs).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let session = loop {
        index
            .sync_sessions(&dirs, &settings.external_prefixes)
            .unwrap();
        let s = index.session(started.id.as_str()).unwrap();
        if s.state == SessionState::Ended && s.exit_code.is_some() {
            break s;
        }
        assert!(
            Instant::now() < deadline,
            "session did not end: {s:?}\n{}",
            terminals
                .get(started.terminal)
                .map(|t| t.with_model(|m| (0..10)
                    .map(|l| m.line_text(l))
                    .collect::<Vec<_>>()
                    .join(
                        "
"
                    )))
                .unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(session.exit_code, Some(0));
    assert_eq!(session.end_reason.as_deref(), Some("other"));
    assert_eq!(session.terminal, Some(started.terminal.0));
    assert_eq!(session.events, 6);
    assert_eq!((session.prompts, session.tools), (1, 1));
    assert_eq!(
        session.binding,
        Binding::External {
            id: "UX-12".into(),
            url: "https://linear.test/UX-12".into()
        }
    );
    assert_eq!(session.agent_session.as_deref(), Some("fake-1"));

    let log = dirs.events_dir().join(format!("{}.jsonl", started.id));
    let tail = read_log(&log).unwrap();
    assert_eq!(tail.skipped, 0);
    let kinds: Vec<_> = tail
        .records
        .iter()
        .filter_map(|r| match &r.entry {
            Entry::Hook(h) => Some(h.kind.name()),
            Entry::Kiln(_) => None,
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "session_start",
            "user_prompt",
            "pre_tool",
            "post_tool",
            "stop",
            "session_end"
        ]
    );
    assert!(matches!(
        &tail.records.iter().find_map(|r| match &r.entry {
            Entry::Hook(h) => Some(&h.kind),
            Entry::Kiln(_) => None,
        }),
        Some(HookKind::SessionStart { .. })
    ));
    assert!(!dirs.agent_dir().exists());
}
