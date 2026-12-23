//! Opt-in check against the real Claude Code: `KILN_REAL_CLAUDE=1 cargo test -p kiln-hook
//! --test real_claude -- --nocapture`. Uses the Session machinery to build the `--settings` file
//! and env, then asks `claude -p` for the Ticket ID that only the Primer can have told it. Skips
//! (with a message) when the variable is unset or `claude` is not installed.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Stdio};

use kiln_core::checks::Outcome;
use kiln_core::digest::DigestTracker;
use kiln_core::events::{Entry, HookKind, read_log};
use kiln_core::session::{Binding, prepare_session};
use kiln_core::ticket::create_ticket_with;
use kiln_core::{Dirs, Settings, Workspace};

fn real_claude_available() -> bool {
    if std::env::var_os("KILN_REAL_CLAUDE").is_none() {
        eprintln!("skipping: set KILN_REAL_CLAUDE=1 to run against the real claude");
        return false;
    }
    let installed = Command::new("claude")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_ok();
    if !installed {
        eprintln!("skipping: claude is not installed");
    }
    installed
}

#[test]
fn real_claude_sees_the_ticket_id_from_the_primer() {
    if !real_claude_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let ws = Workspace::init(tmp.path().join("ws"), "zebra").unwrap();
    let ticket = create_ticket_with(&ws, "Polish the lighthouse lamp", None, |t| {
        t.set_body("The lamp flickers at night.\n");
    })
    .unwrap();
    let settings = Settings {
        agent_command: "claude".into(),
        ..Settings::default()
    };
    let prepared = prepare_session(
        &ws,
        &dirs,
        &settings,
        &PathBuf::from(env!("CARGO_BIN_EXE_kiln-hook")),
        Binding::Ticket(ticket.id.to_string()),
        ws.root(),
    )
    .unwrap();
    let mut cmd = Command::new("claude");
    cmd.args(["-p", "Reply with just the ticket ID from your context"])
        .args(["--model", "haiku"])
        .args(&prepared.spawn.args)
        .current_dir(ws.root())
        .stdin(Stdio::null());
    for (k, v) in &prepared.spawn.env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let reply = String::from_utf8_lossy(&out.stdout).into_owned();
    println!("claude replied: {reply}");
    println!("stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(
        reply.contains(&ticket.id.to_string()),
        "reply lacks {}: {reply}",
        ticket.id
    );
}

/// A passing and a failing `cargo test` show as such. `default` permission mode with nothing
/// allowed for `echo` also makes Claude Code ask, so `kiln-hook` sees `PermissionRequest` and
/// must leave its answer alone (no output, so `-p` refuses the call).
#[test]
fn real_claude_reports_a_passing_and_a_failing_cargo_test() {
    if !real_claude_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let ws = Workspace::init(tmp.path().join("ws"), "zebra").unwrap();
    for (name, body) in [("good", "1 + 1, 2"), ("bad", "1 + 1, 3")] {
        let root = ws.root().join(name);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n"
            ),
        )
        .unwrap();
        std::fs::write(
            root.join("src/lib.rs"),
            format!("#[test]\nfn adds() {{ let (a, b) = ({body}); assert_eq!(a, b); }}\n"),
        )
        .unwrap();
    }
    let settings = Settings {
        agent_command: "claude".into(),
        ..Settings::default()
    };
    let prepared = prepare_session(
        &ws,
        &dirs,
        &settings,
        &PathBuf::from(env!("CARGO_BIN_EXE_kiln-hook")),
        Binding::Scratch,
        ws.root(),
    )
    .unwrap();
    let mut cmd = Command::new("claude");
    cmd.args([
        "-p",
        "Run these with the Bash tool, one call each, exactly as written, and do not fix \
         anything: `cd good && cargo test` then `cd ../bad && cargo test` then \
         `touch made-by-the-agent`. Then reply done.",
    ])
    .args([
        "--model",
        "haiku",
        "--allowedTools",
        "Bash(cargo test:*)",
        "Bash(cd:*)",
    ])
    .args(&prepared.spawn.args)
    .current_dir(ws.root())
    .stdin(Stdio::null());
    for (k, v) in &prepared.spawn.env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    println!("claude replied: {}", String::from_utf8_lossy(&out.stdout));
    let log = dirs.events_dir().join(format!("{}.jsonl", prepared.id));
    let events = read_log(&log).unwrap().records;
    let asked = events.iter().any(
        |r| matches!(&r.entry, Entry::Hook(h) if matches!(h.kind, HookKind::PermissionAsk { .. })),
    );
    println!("permission asked: {asked}");
    let mut tracker = DigestTracker::new(&ws.root().to_string_lossy(), Vec::new());
    tracker.refresh(&log).unwrap();
    let mut runs = tracker.digest().checks;
    runs.reverse();
    println!("{runs:#?}");
    let outcomes: Vec<Outcome> = runs.iter().map(|r| r.outcome).collect();
    assert_eq!(outcomes, [Outcome::Pass, Outcome::Fail]);
    assert!(!ws.root().join("made-by-the-agent").exists());
}
