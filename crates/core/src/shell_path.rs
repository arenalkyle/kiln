//! A desktop launch (Finder, a `.desktop` entry) starts Kiln with a bare `PATH`, without what the
//! user's shell profile adds, so `claude` and friends are not found. Ask the login shell.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

const BEGIN: &str = "__KILN_ENV_BEGIN__";
const END: &str = "__KILN_ENV_END__";

/// The `PATH` that `shell`, run as an interactive login shell, gives its programs. `None` when it
/// cannot be run, says nothing usable, or takes longer than `timeout`.
///
/// At `let script = format!("printf '\\n{BEGIN}\\n'; …`: `printf` and `env` behave the same in sh,
/// bash, zsh and fish (where `$PATH` is a list).
///
/// At `std::thread::spawn(move ||`: Reads up to the end marker, not end of file: a profile may
/// leave a program on the pipe.
pub fn login_shell_path(shell: &OsStr, timeout: Duration) -> Option<OsString> {
    let script = format!("printf '\\n{BEGIN}\\n'; /usr/bin/env; printf '{END}\\n'");
    let mut cmd = Command::new(shell);
    cmd.args(["-i", "-l", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn().ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut lines = Vec::new();
        for line in BufReader::new(out).split(b'\n') {
            let Ok(line) = line else { break };
            if line == END.as_bytes() {
                let _ = tx.send(parse(&lines));
                return;
            }
            lines.push(String::from_utf8_lossy(&line).into_owned());
        }
    });
    let path = rx.recv_timeout(timeout).ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    path.map(OsString::from)
}

/// The `PATH` line of the `env` output that follows the begin marker.
fn parse(lines: &[String]) -> Option<String> {
    let start = lines.iter().rposition(|l| l == BEGIN)?;
    lines[start..]
        .iter()
        .find_map(|l| l.strip_prefix("PATH="))
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
}

/// The shell's directories first, then any of `current` it did not have.
pub fn merge(shell: &OsStr, current: &OsStr) -> Option<OsString> {
    let mut seen = HashSet::<PathBuf>::new();
    let dirs = std::env::split_paths(shell)
        .chain(std::env::split_paths(current))
        .filter(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()));
    std::env::join_paths(dirs).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn path_is_read_after_the_marker_only() {
        let out = lines(&format!(
            "PATH=/from/profile/noise\n{BEGIN}\nA=1\nPATH=/a:/b"
        ));
        assert_eq!(parse(&out).as_deref(), Some("/a:/b"));
        assert_eq!(parse(&lines("PATH=/a")), None);
        assert_eq!(parse(&lines(&format!("{BEGIN}\nPATH="))), None);
    }

    #[test]
    fn merge_keeps_shell_order_and_drops_repeats() {
        let join = |d: &[&str]| std::env::join_paths(d).unwrap();
        let merged = merge(&join(&["a", "b"]), &join(&["c", "a"])).unwrap();
        assert_eq!(merged, join(&["a", "b", "c"]));
    }

    #[test]
    fn a_missing_shell_gives_nothing() {
        let none = login_shell_path(OsStr::new("/no/such/shell"), Duration::from_secs(1));
        assert_eq!(none, None);
    }

    /// At `let good = script("good", …`: Stands in for a shell: a "profile" that sets PATH, then
    /// the `-c` script.
    #[cfg(unix)]
    #[test]
    fn a_login_shell_reports_its_path_and_a_hung_one_times_out() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let file = tmp.path().join(name);
            std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            file
        };
        let good = script("good", "PATH=/from/profile:$PATH; export PATH; eval \"$4\"");
        let path = login_shell_path(good.as_os_str(), Duration::from_secs(20)).unwrap();
        assert!(path.to_string_lossy().starts_with("/from/profile:"));
        let hung = script("hung", "exec sleep 30");
        assert_eq!(
            login_shell_path(hung.as_os_str(), Duration::from_millis(200)),
            None
        );
    }
}
