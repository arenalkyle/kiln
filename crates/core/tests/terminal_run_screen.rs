//! A run's own screen through the real pty, with a stand-in for Claude Code that sends its
//! markers.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::Duration;

use kiln_core::terminal::{GridSize, SpawnSpec, TerminalService};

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

#[cfg_attr(
    all(windows, not(target_arch = "x86_64")),
    ignore = "no vendored ConPTY"
)]
#[test]
fn a_run_has_its_own_scrollback() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::new();
    let t = svc
        .get(svc.spawn(fake_claude(tmp.path())).unwrap())
        .unwrap();
    assert!(t.wait_for(WAIT, |m| m.has_line_anywhere("run 100")));
    t.with_model(|m| {
        assert!(m.has_line_anywhere("run 1"));
        assert!(!m.has_line_anywhere("shell 1"));
        assert_eq!(m.screen_epoch(), 1);
    });
    t.write(b"\r");
    assert!(t.wait_for(WAIT, |m| m.has_line_anywhere("after")));
    t.with_model(|m| {
        assert!(m.has_line_anywhere("shell 1") && m.has_line_anywhere("shell 3"));
        assert!(!m.has_line_anywhere("run 1"));
        assert_eq!(m.screen_epoch(), 2);
    });
    t.kill();
}
