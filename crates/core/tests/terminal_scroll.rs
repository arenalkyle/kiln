//! Scrolling through the real pty. Regression: the ConPTY built into Windows 10 swallowed the
//! alternate-screen and mouse-mode sequences of full-screen programs (Claude Code) and dropped the
//! wheel reports written back, so the wheel did nothing (see `vendor/conpty`).
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use kiln_core::terminal::mouse::{Cell, MouseMods};
use kiln_core::terminal::scroll::{WheelOutcome, WheelRouter};
use kiln_core::terminal::{GridSize, SpawnSpec, TermMode, TerminalService};

const WAIT: Duration = Duration::from_secs(60);
const SIZE: GridSize = GridSize {
    cols: 100,
    lines: 30,
};

/// A stand-in for a full-screen TUI: alternate screen, SGR mouse reporting, VT input, and
/// everything it reads appended to `log`.
fn full_screen_program(dir: &Path, log: &Path) -> SpawnSpec {
    let spec = SpawnSpec {
        cwd: Some(dir.to_path_buf()),
        size: SIZE,
        ..SpawnSpec::default()
    };
    if cfg!(windows) {
        let script = dir.join("tui.ps1");
        std::fs::write(
            &script,
            r#"param($log)
Add-Type -Namespace K -Name C -MemberDefinition '[DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int n); [DllImport("kernel32.dll")] public static extern bool SetConsoleMode(IntPtr h, uint m); [DllImport("kernel32.dll")] public static extern bool ReadFile(IntPtr h, byte[] b, int n, out int r, IntPtr o);'
$in = [K.C]::GetStdHandle(-10)
[void][K.C]::SetConsoleMode($in, 0x200)
$e = [char]27
[Console]::Write("$e[?1049h$e[?1000h$e[?1006hTUI-READY")
$b = New-Object byte[] 256
$n = 0
while ([K.C]::ReadFile($in, $b, 256, [ref]$n, [IntPtr]::Zero)) {
    [IO.File]::AppendAllText($log, [Text.Encoding]::ASCII.GetString($b, 0, $n))
}
"#,
        )
        .unwrap();
        let args = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"];
        SpawnSpec {
            program: Some("powershell.exe".into()),
            args: args
                .iter()
                .map(|a| (*a).to_string())
                .chain([script.display().to_string(), log.display().to_string()])
                .collect(),
            ..spec
        }
    } else {
        SpawnSpec {
            program: Some("/bin/sh".into()),
            args: vec![
                "-c".into(),
                r#"stty raw -echo; printf '\033[?1049h\033[?1000h\033[?1006hTUI-READY'; exec cat > "$0""#
                    .into(),
                log.display().to_string(),
            ],
            ..spec
        }
    }
}

#[cfg_attr(
    all(windows, not(target_arch = "x86_64")),
    ignore = "no vendored ConPTY"
)]
#[test]
fn a_full_screen_program_gets_the_wheel() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("input.log");
    let svc = TerminalService::new();
    let t = svc
        .get(svc.spawn(full_screen_program(tmp.path(), &log)).unwrap())
        .unwrap();
    assert!(t.wait_for(WAIT, |m| m.has_line_anywhere("TUI-READY")));
    let wanted = TermMode::ALT_SCREEN | TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
    assert!(
        t.wait_for(WAIT, |m| m.mode().contains(wanted)),
        "the program's modes never reached the emulator: {:?}",
        t.with_model(|m| m.mode())
    );

    let mut router = WheelRouter::default();
    let cell = Cell { col: 9, row: 4 };
    let out = t.with_model(|m| router.route(m, 20.0, 20.0, MouseMods::default(), cell));
    let WheelOutcome::Report(bytes) = out else {
        panic!("expected a mouse report, got {out:?}");
    };
    t.write(&bytes);
    let end = Instant::now() + WAIT;
    loop {
        let got = std::fs::read_to_string(&log).unwrap_or_default();
        if got.contains("\x1b[<64;10;5M") {
            break;
        }
        assert!(Instant::now() < end, "the program read only {got:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn shell_output_can_be_scrolled_back_with_the_wheel() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = TerminalService::new();
    let spec = SpawnSpec {
        cwd: Some(tmp.path().to_path_buf()),
        size: SIZE,
        ..SpawnSpec::default()
    };
    let t = svc.get(svc.spawn(spec).unwrap()).unwrap();
    let print = if cfg!(windows) {
        "1..200 | % { \"row $_\" }\r"
    } else {
        "i=1; while [ $i -le 200 ]; do echo \"row $i\"; i=$((i+1)); done\r"
    };
    t.write(print.as_bytes());
    assert!(t.wait_for(WAIT, |m| m.has_line_anywhere("row 200")));
    t.with_model(|m| {
        assert!((1..=200).all(|i| m.has_line_anywhere(&format!("row {i}"))));
        assert!(!m.screen_has_line("row 1"));
        let mut router = WheelRouter::default();
        let cell = Cell { col: 0, row: 0 };
        let out = router.route(m, 10_000.0 * 20.0, 20.0, MouseMods::default(), cell);
        assert!(
            matches!(out, WheelOutcome::Scrolled(n) if n > 150),
            "{out:?}"
        );
        assert!(m.screen_has_line("row 1"));
    });
}
