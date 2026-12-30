//! Real-shell tests for the terminal service. They spawn the system shell in a temp dir.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use kiln_core::terminal::{GridSize, SpawnSpec, TerminalService};

const WAIT: Duration = Duration::from_secs(30);

fn spec(cwd: &std::path::Path) -> SpawnSpec {
    SpawnSpec {
        cwd: Some(cwd.to_path_buf()),
        size: GridSize {
            cols: 100,
            lines: 30,
        },
        ..SpawnSpec::default()
    }
}

/// At `assert!(t.with_model(|m| …`: Exited terminals stay readable and listed until closed.
#[test]
fn shell_spawns_echoes_resizes_and_is_killed() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::with_scrollback(1000);
    let id = svc.spawn(spec(tmp.path())).unwrap();
    let t = svc.get(id).unwrap();
    assert!(t.is_alive());
    assert_eq!(t.exit_status(), None);

    t.write(b"echo kiln-ok\r");
    assert!(
        t.wait_for(WAIT, |m| m.screen_has_line("kiln-ok")),
        "shell did not echo"
    );
    let rx = t.subscribe();
    t.write(b"echo kiln-two\r");
    assert!(rx.recv_timeout(WAIT).is_ok(), "no wake-up on output");
    assert!(t.generation() > 0);

    let bigger = GridSize {
        cols: 120,
        lines: 40,
    };
    t.resize(bigger);
    assert_eq!(t.with_model(|m| m.size()), bigger);
    assert_eq!(
        t.snapshot(false, &kiln_core::terminal::colors::Palette::default())
            .rows
            .len(),
        40
    );
    assert!(t.is_alive());

    t.kill();
    assert!(t.wait_exit(WAIT).is_some(), "kill did not end the child");
    assert!(!t.is_alive());
    assert!(t.with_model(|m| m.screen_has_line("kiln-ok")));
    assert_eq!(svc.ids(), vec![id]);
    assert!(svc.close(id));
    assert!(svc.get(id).is_none());
    assert!(!svc.close(id));
}

/// At `t.write(b"echo ignored\r");`: Writing to a dead terminal must not panic or hang.
#[test]
fn exited_terminal_stays_readable_with_its_scrollback() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::new();
    let id = svc.spawn(spec(tmp.path())).unwrap();
    let t = svc.get(id).unwrap();
    t.write(b"echo before-exit\r");
    assert!(
        t.wait_for(WAIT, |m| m.screen_has_line("before-exit")),
        "no output; alive: {}; screen: {}",
        t.is_alive(),
        t.with_model(|m| (0..30)
            .map(|l| m.line_text(l))
            .collect::<Vec<_>>()
            .join("\n"))
    );
    t.write(b"exit\r");
    let code = t.wait_exit(WAIT);
    assert_eq!(code, Some(0), "shell should exit cleanly");
    assert!(!t.is_alive());
    assert!(t.with_model(|m| m.has_line_anywhere("before-exit")));
    t.write(b"echo ignored\r");
    assert_eq!(svc.len(), 1);
    svc.close_all();
    assert!(svc.is_empty());
}

/// The program, its arguments and its environment all come from the spec. The command goes in
/// as an argument, not as keystrokes: typing into an interactive shell right after spawn races
/// the shell's own start-up (job control and line editor set-up can reset or discard typed-ahead
/// input), which made the earlier form of this test time out now and then on Linux.
///
/// At `let (program, args): (&str, &[&str]) = if …`: The program stays alive after printing, so its
/// output is never lost to a fast exit.
#[test]
fn explicit_program_and_env_are_used() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::new();
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd.exe", &["/k", "echo %KILN_TEST_VAR%"])
    } else {
        ("sh", &["-c", "echo $KILN_TEST_VAR; sleep 60"])
    };
    let id = svc
        .spawn(SpawnSpec {
            program: Some(program.into()),
            args: args.iter().map(|s| s.to_string()).collect(),
            env: vec![("KILN_TEST_VAR".into(), "from-env".into())],
            ..spec(tmp.path())
        })
        .unwrap();
    let t = svc.get(id).unwrap();
    assert!(
        t.wait_for(WAIT, |m| m.screen_has_line("from-env")),
        "no output; screen: {}",
        t.with_model(|m| (0..6)
            .map(|l| m.line_text(l))
            .collect::<Vec<_>>()
            .join(" | "))
    );
    svc.close_all();
}

#[test]
fn spawning_a_missing_program_is_an_error() {
    let svc = TerminalService::new();
    let r = svc.spawn(SpawnSpec {
        program: Some("kiln-no-such-program-xyz".into()),
        ..SpawnSpec::default()
    });
    assert!(r.is_err());
    assert!(svc.is_empty());
}

/// At `let mut with_env = spec(tmp.path());`: A shell run with the Session's env but no program is
/// still a shell.
#[test]
fn delivery_facts_tell_a_session_agent_from_a_plain_shell() {
    use kiln_core::review::deliver::Terminals;
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::with_scrollback(100);
    let shell = svc.spawn(spec(tmp.path())).unwrap();
    let mut with_env = spec(tmp.path());
    with_env.env = vec![("KILN_SESSION".into(), "s1".into())];
    let shell_env = svc.spawn(with_env).unwrap();
    let f = svc.facts(shell.0, "s1").unwrap();
    assert!(f.alive && !f.agent && !f.bracketed);
    assert!(!svc.facts(shell_env.0, "s1").unwrap().agent);
    assert!(svc.facts(9999, "s1").is_none());
    assert!(!svc.send(9999, b"x"));
    svc.close_all();
    assert!(svc.facts(shell.0, "s1").is_none());
}

/// At `for bytes in`: Mouse and focus reports, Kiln's own writes, and keys that cannot make text.
#[test]
fn only_text_keys_and_pastes_count_as_the_user_typing() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::with_scrollback(100);
    let t = svc.get(svc.spawn(spec(tmp.path())).unwrap()).unwrap();
    assert!(t.text_inputs().is_empty());
    for bytes in [
        &b"\x1b[I"[..],
        b"\x1b[<0;1;1M",
        b"\r",
        b"\t",
        b"\x1b",
        b"\x1b[A",
        b"\x7f",
        b"\x1bx",
    ] {
        t.write(bytes);
        t.write_user(bytes);
    }
    t.write(b"x");
    assert!(t.text_inputs().is_empty());
    t.write_user(b"y");
    t.write_user("\u{e9}".as_bytes());
    t.paste("hello");
    let got: Vec<u32> = t.text_inputs().iter().map(|i| i.chars).collect();
    assert_eq!(got, [1, 1, 5]);
    t.kill();
}

#[test]
fn typed_chars_counts_plain_text_only() {
    use kiln_core::terminal::typed_chars;
    assert_eq!(typed_chars(b"y"), Some(1));
    assert_eq!(typed_chars(" ".as_bytes()), Some(1));
    assert_eq!(typed_chars("\u{e9}\u{4e2d}".as_bytes()), Some(2));
    for no in [
        &b""[..],
        b"\r",
        b"\t",
        b"\x03",
        b"\x7f",
        b"\x1b",
        b"\x1b[A",
        b"\x1bx",
    ] {
        assert_eq!(typed_chars(no), None, "{no:?}");
    }
}

/// Windows 10's ConPTY drops a resize that arrives while it is starting, leaving the program at
/// the old width while the grid has the new one (lines then overwrite each other).
#[cfg(windows)]
#[test]
fn a_resize_right_after_spawn_reaches_the_program() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::with_scrollback(100);
    let script = "Start-Sleep -Milliseconds 1500; \"w=$($Host.UI.RawUI.WindowSize.Width)\"; \
                  Start-Sleep 60";
    let terminals: Vec<_> = (0..6)
        .map(|_| {
            let id = svc
                .spawn(SpawnSpec {
                    program: Some("powershell.exe".into()),
                    args: ["-NoProfile", "-Command", script].map(str::to_owned).into(),
                    ..spec(tmp.path())
                })
                .unwrap();
            let t = svc.get(id).unwrap();
            std::thread::sleep(Duration::from_millis(1));
            t.resize(GridSize {
                cols: 60,
                lines: 30,
            });
            t
        })
        .collect();
    for t in &terminals {
        let shows = |m: &kiln_core::terminal::TermModel, start: &str| {
            (0..30).any(|l| m.line_text(l).starts_with(start))
        };
        assert!(t.wait_for(WAIT, |m| shows(m, "w=")), "no width printed");
        assert!(
            t.with_model(|m| shows(m, "w=60")),
            "the program kept the old width"
        );
    }
    svc.close_all();
}

/// Closing a terminal returns even while its program is still starting. Windows 10's
/// `ClosePseudoConsole` can block forever then, so it must not run on the caller's thread.
///
/// At `for w in 0..4`: Four workers: pty spawns dominate, and each spawn/close pair is independent.
#[test]
fn closing_a_terminal_that_is_still_starting_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::with_scrollback(100);
    let (done, closed) = std::sync::mpsc::channel();
    for w in 0..4 {
        let (closer, cwd, done) = (svc.clone(), tmp.path().to_path_buf(), done.clone());
        std::thread::spawn(move || {
            for i in 0..25 {
                let id = closer.spawn(spec(&cwd)).unwrap();
                std::thread::sleep(Duration::from_millis([0, 1, 3, 10, 30][(w + i) % 5]));
                closer.close(id);
                done.send(()).unwrap();
            }
        });
    }
    drop(done);
    for n in 0..100 {
        assert!(closed.recv_timeout(WAIT).is_ok(), "close {n} hung");
    }
}
