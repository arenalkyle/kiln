//! Is a process alive? Used to end Sessions whose Kiln process is gone. Standard library only:
//! `/proc` on Linux, `kill -0` on other Unix, `tasklist` on Windows.

/// True when a process with this ID exists. When the check itself cannot run, the process is
/// assumed alive (a Session is never ended on a guess).
pub fn is_alive(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    check(pid).unwrap_or(true)
}

#[cfg(target_os = "linux")]
fn check(pid: u32) -> Option<bool> {
    Some(std::path::Path::new(&format!("/proc/{pid}")).exists())
}

#[cfg(all(unix, not(target_os = "linux")))]
fn check(pid: u32) -> Option<bool> {
    use std::process::{Command, Stdio};
    let status = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    Some(status.success())
}

#[cfg(windows)]
fn check(pid: u32) -> Option<bool> {
    use std::process::{Command, Stdio};
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let needle = format!("\"{pid}\"");
    Some(String::from_utf8_lossy(&out.stdout).contains(&needle))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn this_process_is_alive_and_a_reaped_child_is_not() {
        assert!(is_alive(std::process::id()));
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("cmd.exe", &["/c", "exit"])
        } else {
            ("sh", &["-c", "exit 0"])
        };
        let mut child = Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!is_alive(pid), "pid {pid} should be gone");
    }
}
