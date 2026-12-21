//! Opt-in check against the real Claude Code: `KILN_REAL_CLAUDE=1 cargo test -p kiln-hook
//! --test real_claude -- --nocapture`. Uses the Session machinery to build the `--settings` file
//! and env, then asks `claude -p` for the Ticket ID that only the Primer can have told it. Skips
//! (with a message) when the variable is unset or `claude` is not installed.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Stdio};

use kiln_core::session::{Binding, prepare_session};
use kiln_core::ticket::create_ticket_with;
use kiln_core::{Dirs, Settings, Workspace};

#[test]
fn real_claude_sees_the_ticket_id_from_the_primer() {
    if std::env::var_os("KILN_REAL_CLAUDE").is_none() {
        eprintln!("skipping: set KILN_REAL_CLAUDE=1 to run against the real claude");
        return;
    }
    if Command::new("claude")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_err()
    {
        eprintln!("skipping: claude is not installed");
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
