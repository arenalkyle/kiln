//! Opt-in check of a run's own screen against the real Claude Code: `KILN_REAL_CLAUDE=1
//! cargo test -p kiln-core --test real_claude_screen -- --nocapture`. No prompt is sent, so it
//! costs nothing. It runs in the repository, which must already be trusted by Claude Code. Run
//! it from a plain terminal: the `CLAUDECODE` variables of an outer session are inherited.
//! Skips (with a message) when the variable is unset or `claude` is not installed.
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use kiln_core::terminal::{GridSize, SpawnSpec, TermModel, TerminalHandle, TerminalService};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

const WAIT: Duration = Duration::from_secs(90);
/// Longer than the time a run may stay unconfirmed.
const PAST_CONFIRM: Duration = Duration::from_secs(12);
const SIZE: GridSize = GridSize {
    cols: 100,
    lines: 30,
};
const CLASSIC: (&str, &str) = ("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN", "1");

fn skip() -> bool {
    if std::env::var_os("KILN_REAL_CLAUDE").is_none() {
        eprintln!("skipping: set KILN_REAL_CLAUDE=1 to run against the real claude");
        return true;
    }
    let installed = Command::new("claude")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_ok();
    if !installed {
        eprintln!("skipping: claude is not installed");
    }
    !installed
}

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn lines(m: &TermModel) -> Vec<String> {
    let top = -i32::try_from(m.history_size()).unwrap();
    (top..i32::try_from(m.size().lines).unwrap())
        .map(|l| m.line_text(l))
        .collect()
}

fn dump(t: &TerminalHandle) -> String {
    t.with_model(|m| lines(m).join("\n").trim_end().to_string())
}

fn wait(t: &TerminalHandle, what: &str, pred: impl Fn(&TermModel) -> bool) {
    assert!(
        t.wait_for(WAIT, pred),
        "timed out waiting for {what}:\n{}",
        dump(t)
    );
}

/// Until nothing has been written for two seconds.
fn settle(t: &TerminalHandle) {
    let (mut seen, mut since) = (t.generation(), Instant::now());
    let start = Instant::now();
    while since.elapsed() < Duration::from_secs(2) && start.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(100));
        if t.generation() != seen {
            (seen, since) = (t.generation(), Instant::now());
        }
    }
}

/// Types `text`, then Enter on its own, as a person does.
fn enter(t: &TerminalHandle, text: &str) {
    t.write_user(text.as_bytes());
    std::thread::sleep(Duration::from_millis(500));
    t.write_user(b"\r");
}

/// The three lines are back and a command answers on the row below it.
fn shell_is_back(t: &TerminalHandle, tag: u32) {
    settle(t);
    enter(t, &format!("echo kiln-after-$(({tag}+1))"));
    let answer = format!("kiln-after-{}", tag + 1);
    wait(t, "the echo", |m| m.has_line_anywhere(&answer));
    settle(t);
    t.with_model(|m| {
        for line in ["kiln-one", "kiln-two", "kiln-three"] {
            assert!(m.has_line_anywhere(line), "{line} is gone");
        }
        let all = lines(m);
        let typed = all
            .iter()
            .rposition(|l| l.contains("echo kiln-after"))
            .unwrap();
        assert_eq!(all[typed + 1], answer, "{}", all.join("\n"));
    });
}

/// At `let prompt = t.with_model(|m| …`: As the shell will show it, whatever its prompt is.
#[test]
fn a_real_run_has_its_own_screen() {
    if skip() {
        return;
    }
    let svc = TerminalService::new();
    let spec = SpawnSpec {
        cwd: Some(repository()),
        size: SIZE,
        env: vec![(CLASSIC.0.into(), CLASSIC.1.into())],
        ..SpawnSpec::default()
    };
    let t = svc.get(svc.spawn(spec).unwrap()).unwrap();
    settle(&t);
    let print = if cfg!(windows) {
        "'kiln-one','kiln-two','kiln-three'"
    } else {
        "printf 'kiln-one\\nkiln-two\\nkiln-three\\n'"
    };
    enter(&t, print);
    wait(&t, "three lines", |m| m.has_line_anywhere("kiln-three"));
    settle(&t);
    let prompt = t.with_model(|m| lines(m).into_iter().rfind(|l| !l.is_empty()));
    let command = format!("{} claude", prompt.unwrap());

    enter(&t, "claude");
    wait(&t, "the run's screen", |m| m.screen_epoch() == 1);
    std::thread::sleep(PAST_CONFIRM);
    settle(&t);
    println!("--- Claude's screen ---\n{}", dump(&t));
    t.with_model(|m| {
        assert_eq!(m.screen_epoch(), 1, "the run ended while Claude ran");
        let all = lines(m).join("\n");
        assert!(!all.contains("kiln-one"), "shell text in the run:\n{all}");
        assert!(!all.contains(&command), "the command line:\n{all}");
    });
    enter(&t, "/exit");
    wait(&t, "the shell's screen", |m| m.screen_epoch() == 2);
    shell_is_back(&t, 1);
    assert!(
        t.with_model(|m| m.has_line_anywhere(&command)),
        "no {command:?}:\n{}",
        dump(&t)
    );

    enter(&t, "claude --resume");
    std::thread::sleep(PAST_CONFIRM);
    settle(&t);
    println!("--- claude --resume ---\n{}", dump(&t));
    t.write_user(b"\x1b");
    std::thread::sleep(Duration::from_secs(5));
    settle(&t);
    println!(
        "--- after Esc (epoch {}) ---\n{}",
        t.with_model(|m| m.screen_epoch()),
        dump(&t)
    );
    shell_is_back(&t, 2);
    t.kill();
}

/// Claude itself sends neither of the shell's prompt reports (each would end its run), and
/// its end marker comes before its process is gone, so the process list cannot overtake it.
///
/// At `let asked = out.windows(4).filter(|w| *w == …`: The pty asks where the cursor is and waits
/// for the answer.
#[test]
fn a_real_claude_sends_no_prompt_report() {
    if skip() {
        return;
    }
    let pair = native_pty_system()
        .openpty(PtySize {
            cols: 100,
            rows: 30,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut cmd = CommandBuilder::new(if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    });
    cmd.cwd(repository());
    cmd.env(CLASSIC.0, CLASSIC.1);
    cmd.env("TERM", "xterm-256color");
    let mut child = pair.slave.spawn_command(cmd).unwrap();
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().unwrap();
    let mut writer = pair.master.take_writer().unwrap();
    let (tx, rx) = mpsc::channel::<(Instant, Vec<u8>)>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n @ 1..) = reader.read(&mut buf) {
            if tx.send((Instant::now(), buf[..n].to_vec())).is_err() {
                break;
            }
        }
    });

    let mut out: Vec<u8> = Vec::new();
    let mut ended_at = None;
    let mut exited_at = None;
    let (mut answered, mut typed, mut entered) = (0, false, false);
    let start = Instant::now();
    while start.elapsed() < WAIT {
        if let Ok((at, bytes)) = rx.recv_timeout(Duration::from_millis(10)) {
            out.extend_from_slice(&bytes);
            if ended_at.is_none() && find(&out, b"\x1b[?2031l") {
                ended_at = Some(at);
            }
        }
        let asked = out.windows(4).filter(|w| *w == b"\x1b[6n").count();
        for _ in answered..asked {
            writer.write_all(b"\x1b[1;1R").unwrap();
        }
        answered = asked;
        if !typed && start.elapsed() > PAST_CONFIRM {
            writer.write_all(b"/exit").unwrap();
            typed = true;
        }
        if typed && !entered && start.elapsed() > PAST_CONFIRM + Duration::from_secs(1) {
            writer.write_all(b"\r").unwrap();
            entered = true;
        }
        writer.flush().unwrap();
        if exited_at.is_none() && child.try_wait().unwrap().is_some() {
            exited_at = Some(Instant::now());
        }
        if let (Some(_), Some(exit)) = (ended_at, exited_at)
            && exit.elapsed() > Duration::from_secs(1)
        {
            break;
        }
    }
    let _ = child.kill();
    let text = String::from_utf8_lossy(&out);
    assert!(find(&out, b"\x1b[?2031h"), "no start marker: {text:?}");
    for report in ["\x1b]133;A", "\x1b]7;", "\x1b]9;9"] {
        assert!(!find(&out, report.as_bytes()), "Claude sent {report:?}");
    }
    let ended = ended_at.expect("no end marker");
    let exited = exited_at.expect("claude did not exit");
    println!(
        "end marker {:?} before the process was gone",
        exited.saturating_duration_since(ended)
    );
    assert!(ended <= exited, "the process went first");
}

fn find(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}
