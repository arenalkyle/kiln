//! A run's own screen through the real pty, with a stand-in for Claude Code that sends its
//! markers.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use kiln_core::review::deliver::Terminals;
use kiln_core::terminal::{GridSize, RunTimers, SpawnSpec, TerminalService};

const WAIT: Duration = Duration::from_secs(60);
const SIZE: GridSize = GridSize {
    cols: 100,
    lines: 30,
};

/// Prints three lines, starts a "run" of 100 lines, waits for Enter, ends it.
fn fake_claude(dir: &Path) -> SpawnSpec {
    let spec = SpawnSpec {
        cwd: Some(dir.to_path_buf()),
        size: SIZE,
        ..SpawnSpec::default()
    };
    if cfg!(windows) {
        let script = dir.join("claude.ps1");
        std::fs::write(
            &script,
            r#"$e = [char]27
1..3 | ForEach-Object { [Console]::WriteLine("shell $_") }
[Console]::Write("$e[?2004h$e[?2031h$e[?1004h")
[Console]::Write("$e]7501;state=idle$e\")
1..100 | ForEach-Object { [Console]::WriteLine("run $_") }
[void][Console]::ReadLine()
[Console]::Write("$e[?2031l$e[?1004l$e[?2004l")
[Console]::WriteLine("after")
[void][Console]::ReadLine()
"#,
        )
        .unwrap();
        SpawnSpec {
            program: Some("powershell.exe".into()),
            args: ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]
                .iter()
                .map(|a| (*a).to_string())
                .chain([script.display().to_string()])
                .collect(),
            ..spec
        }
    } else {
        let script = r#"printf 'shell 1\nshell 2\nshell 3\n'
printf '\033[?2004h\033[?2031h\033[?1004h\033]7501;state=idle\033\\'
i=1; while [ $i -le 100 ]; do echo "run $i"; i=$((i+1)); done
read x
printf '\033[?2031l\033[?1004l\033[?2004l'
echo after
read x"#;
        SpawnSpec {
            program: Some("/bin/sh".into()),
            args: vec!["-c".into(), script.into()],
            ..spec
        }
    }
}

/// Prints "shell", sets mode 2031, sends `report`, prints "inside" and waits, as a program
/// that is not Claude does, or a Claude that was killed with its shell left idle.
fn silent_program(dir: &Path, report: bool) -> SpawnSpec {
    let spec = fake_claude(dir);
    let report = if report { "]7501;state=idle" } else { "]0;x" };
    if cfg!(windows) {
        let script = dir.join("silent.ps1");
        std::fs::write(
            &script,
            format!(
                r#"$e = [char]27
[Console]::WriteLine("shell")
[Console]::Write("$e[?2031h$e{report}$e\")
[Console]::WriteLine("inside")
[void][Console]::ReadLine()
"#
            ),
        )
        .unwrap();
        let mut args = spec.args.clone();
        *args.last_mut().unwrap() = script.display().to_string();
        SpawnSpec { args, ..spec }
    } else {
        let script = format!(
            r#"echo shell
printf '\033[?2031h\033{report}\033\\'
echo inside
read x"#
        );
        SpawnSpec {
            args: vec!["-c".into(), script],
            ..spec
        }
    }
}

/// The shell comes back although the program writes nothing more.
///
/// At `let runs: Vec<_> = [false, true]`: Unconfirmed (undone on time), and confirmed but never in
/// the process list.
#[cfg_attr(
    all(windows, not(target_arch = "x86_64")),
    ignore = "no vendored ConPTY"
)]
#[test]
fn a_silent_run_gives_the_shell_back() {
    let svc = TerminalService::with_run_timers(RunTimers {
        confirm_within: Duration::from_secs(1),
        idle_check_every: Duration::from_millis(200),
    });
    let runs: Vec<_> = [false, true]
        .map(|report| {
            let tmp = tempfile::tempdir().unwrap();
            let spec = silent_program(tmp.path(), report);
            let t = svc.get(svc.spawn(spec).unwrap()).unwrap();
            assert!(t.wait_for(WAIT, |m| m.screen_epoch() >= 1));
            (tmp, t)
        })
        .into();
    for (_tmp, t) in runs {
        assert!(t.wait_for(WAIT, |m| m.screen_epoch() == 2
            && m.has_line_anywhere("shell")));
        t.kill();
    }
}

#[test]
fn the_run_timers_are_ten_and_five_seconds() {
    let timers = RunTimers::default();
    assert_eq!(timers.confirm_within, Duration::from_secs(10));
    assert_eq!(timers.idle_check_every, Duration::from_secs(5));
}

/// At `let agent = || svc.facts(t.id().0, …`: What review delivery sees: whether this terminal may
/// be pasted into.
#[cfg_attr(
    all(windows, not(target_arch = "x86_64")),
    ignore = "no vendored ConPTY"
)]
#[test]
fn a_run_has_its_own_scrollback() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::new();
    let mut spec = fake_claude(tmp.path());
    spec.env.push(("KILN_SESSION".into(), "s1".into()));
    let t = svc.get(svc.spawn(spec).unwrap()).unwrap();
    let agent = || svc.facts(t.id().0, "s1").unwrap().agent;
    assert!(t.wait_for(WAIT, |m| m.has_line_anywhere("run 100")));
    t.with_model(|m| {
        assert!(m.has_line_anywhere("run 1"));
        assert!(!m.has_line_anywhere("shell 1"));
        assert_eq!(m.screen_epoch(), 1);
    });
    assert!(agent());
    t.write(b"\r");
    assert!(t.wait_for(WAIT, |m| m.has_line_anywhere("after")));
    t.with_model(|m| {
        assert!(m.has_line_anywhere("shell 1") && m.has_line_anywhere("shell 3"));
        assert!(!m.has_line_anywhere("run 1"));
        assert_eq!(m.screen_epoch(), 2);
    });
    assert!(!agent(), "the run is over, the process is not yet");
    t.kill();
}
