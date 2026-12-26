//! A Session typed into a shell: the command arrives as typed, quoting included, and the shell
//! stays when it exits.

use std::time::{Duration, Instant};

use kiln_core::review::deliver::Terminals;
use kiln_core::session::{Binding, StartOptions, prepare_session_opts};
use kiln_core::terminal::{AgentPhase, TerminalService, default_shell};
use kiln_core::{Dirs, Settings, Workspace};

/// At `let settings = Settings`: `git config` prints the value it was given, so the output shows
/// what the shell passed on.
#[test]
fn the_agent_command_is_typed_into_a_shell_that_stays() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("ws");
    std::fs::create_dir_all(&root).expect("mkdir");
    let ws = Workspace::init(&root, "kiln").expect("workspace");
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let settings = Settings {
        agent_command: r#"git -c "kiln.x=a  b's $HOME" config kiln.x"#.into(),
        ..Settings::default()
    };
    let opts = StartOptions {
        shell: Some(default_shell()),
        ..StartOptions::default()
    };
    let hook = tmp.path().join("kiln-hook");
    let p = prepare_session_opts(&ws, &dirs, &settings, &hook, Binding::Scratch, &root, &opts)
        .expect("prepare");
    assert!(p.typed.is_some());
    assert_eq!(p.spawn.program, Some(default_shell().program));

    let terminals = TerminalService::new();
    let id = terminals.spawn(p.spawn.clone()).expect("spawn");
    let t = terminals.get(id).expect("terminal");
    p.attached(&t);
    let shown = t.wait_for(Duration::from_secs(20), |m| {
        m.screen_has_line("a  b's $HOME")
    });
    assert!(shown, "the value did not come back");
    assert!(t.is_alive(), "the shell is gone");
    terminals.close_all();
}

/// At `let agent = if cfg!(windows)`: A child of the shell that lives long enough to count, then
/// exits without any hook.
#[test]
fn a_shell_left_by_its_agent_ends_the_session_and_is_not_the_agent() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("ws");
    std::fs::create_dir_all(&root).expect("mkdir");
    let ws = Workspace::init(&root, "kiln").expect("workspace");
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let flag = tmp.path().join("agent-may-leave");
    let path = flag.display();
    let agent = if cfg!(windows) {
        format!(
            r#"powershell -NoProfile -Command "while (-not (Test-Path '{path}')) {{ Start-Sleep -Milliseconds 100 }}""#
        )
    } else {
        format!(r#"sh -c "while [ ! -e '{path}' ]; do sleep 0.1; done""#)
    };
    let settings = Settings {
        agent_command: agent,
        ..Settings::default()
    };
    let opts = StartOptions {
        shell: Some(default_shell()),
        ..StartOptions::default()
    };
    let hook = tmp.path().join("kiln-hook");
    let p = prepare_session_opts(&ws, &dirs, &settings, &hook, Binding::Scratch, &root, &opts)
        .expect("prepare");
    let terminals = TerminalService::new();
    let id = terminals.spawn(p.spawn.clone()).expect("spawn");
    let t = terminals.get(id).expect("terminal");
    let agent_now = || terminals.facts(id.0, p.id.as_str()).expect("facts").agent;
    p.attached(&t);
    assert!(!agent_now(), "a shell before its agent is seen");

    let wait = |phase| {
        let start = Instant::now();
        while t.agent_phase() != phase && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(t.agent_phase(), phase);
    };
    wait(AgentPhase::Running);
    assert!(agent_now());
    std::fs::write(&flag, "").expect("flag");
    wait(AgentPhase::Exited);
    assert!(!agent_now());
    assert!(t.is_alive(), "the shell is gone");
    let log = dirs.events_dir().join(format!("{}.jsonl", p.id));
    let start = Instant::now();
    while !std::fs::read_to_string(&log).is_ok_and(|s| s.contains("agent exited")) {
        assert!(start.elapsed() < Duration::from_secs(5), "no session_ended");
        std::thread::sleep(Duration::from_millis(50));
    }
    terminals.close_all();
}
