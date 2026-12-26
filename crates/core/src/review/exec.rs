//! The reviewer's runner: what the background terminal runs. Kiln's own binary is started with
//! `--review-exec` and `KILN_REVIEW_JOB=<job.json>`; it starts the reviewer CLI with the prompt
//! on stdin, copies its output to the terminal and to files (so the findings never depend on what
//! a pty did to the text), enforces the time limit, and writes `result.json`.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::process_trees::Live;

/// Environment variable that names the job file.
pub const ENV_JOB: &str = "KILN_REVIEW_JOB";
/// Command-line flag that makes a Kiln binary run a job.
pub const EXEC_FLAG: &str = "--review-exec";
/// Exit code of a job whose reviewer was killed for taking too long.
pub const TIMEOUT_EXIT: i32 = 124;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Piped to the reviewer's stdin.
    pub stdin_file: PathBuf,
    pub stdout_file: PathBuf,
    pub stderr_file: PathBuf,
    pub result_file: PathBuf,
    /// Where the runner writes the reviewer's process ID once started, so whoever cancels the
    /// terminal can still kill the reviewer's tree (see [`kill_orphan`]).
    #[serde(default)]
    pub pid_file: Option<PathBuf>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JobResult {
    pub exit: Option<i32>,
    pub timed_out: bool,
    /// Why the reviewer could not run at all.
    pub error: Option<String>,
}

impl Job {
    pub fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|e| Error::io("read", path, e))?;
        serde_json::from_str(&text).map_err(|e| Error::Parse {
            path: path.to_path_buf(),
            message: e.to_string(),
        })
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(|e| Error::Serialize {
            what: "review job",
            message: e.to_string(),
        })?;
        crate::settings::write_atomic(path, text.as_bytes())
    }
}

impl JobResult {
    pub fn read(path: &Path) -> Option<Self> {
        serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
    }
}

/// `program` as a path the OS can start: on Windows a bare name is looked up on `PATH` with the
/// usual extensions, so npm's `codex.cmd` shims work; elsewhere it is left to the OS.
pub fn resolve_program(program: &str) -> PathBuf {
    if !cfg!(windows) || program.contains(['/', '\\']) {
        return PathBuf::from(program);
    }
    let has_ext = Path::new(program).extension().is_some();
    let exts: &[&str] = if has_ext {
        &[""]
    } else {
        &[".exe", ".cmd", ".bat", ".com"]
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for ext in exts {
                let candidate = dir.join(format!("{program}{ext}"));
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    PathBuf::from(program)
}

/// Kills `pid` and everything it started. Windows: `taskkill /T /F`; elsewhere the reviewer
/// leads its own process group (see `run_job`), and the group is killed.
pub fn kill_pid_tree(pid: u32) {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("taskkill");
        c.args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("kill");
        c.args(["-KILL", "--", &format!("-{pid}")]);
        c
    };
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn kill_tree(child: &mut std::process::Child) {
    kill_pid_tree(child.id());
    let _ = child.kill();
}

/// For a cancelled review: the runner was killed (its terminal closed), which on every OS leaves
/// the reviewer and its children running. Kills the tree whose root PID the runner recorded.
pub fn kill_orphan(pid_file: &Path) {
    if let Some(pid) = fs::read_to_string(pid_file)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
    {
        kill_pid_tree(pid);
    }
}

/// Copies `from` to a file and to `echo`, until the pipe closes.
fn tee(
    mut from: impl Read + Send + 'static,
    file: PathBuf,
    echo: fn(&[u8]),
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut out = fs::File::create(&file).ok();
        let mut buf = [0u8; 8192];
        loop {
            match from.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Some(f) = out.as_mut() {
                        let _ = f.write_all(&buf[..n]);
                    }
                    echo(&buf[..n]);
                }
            }
        }
    })
}

fn echo_out(bytes: &[u8]) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(bytes);
    let _ = o.flush();
}

fn echo_err(bytes: &[u8]) {
    let mut o = std::io::stderr().lock();
    let _ = o.write_all(bytes);
    let _ = o.flush();
}

/// Runs the reviewer to the end or to the time limit.
pub fn run_job(job: &Job) -> JobResult {
    run(job, echo_out, echo_err, false)
}

/// [`run_job`] without printing the output, for a caller whose stdout is its own. The child stays
/// on the console, so that Ctrl-C reaches it on Windows.
pub(crate) fn run_job_quiet(job: &Job) -> JobResult {
    run(job, |_| {}, |_| {}, false)
}

/// [`run_job`] for a helper that nobody watches: output goes only to the files, no console window
/// opens on Windows, and the child does not look like it runs inside a Session.
pub(crate) fn run_job_hidden(job: &Job) -> JobResult {
    run(job, |_| {}, |_| {}, true)
}

/// At `std::thread::spawn(move ||`: On its own thread: a reviewer that never reads must not stall
/// the time limit.
///
/// At `for h in [out, err].into_iter().flatten()`: A grandchild may hold the pipes open; do not
/// wait for it for long.
fn run(job: &Job, out_echo: fn(&[u8]), err_echo: fn(&[u8]), hidden: bool) -> JobResult {
    let mut cmd = Command::new(resolve_program(&job.program));
    cmd.args(&job.args)
        .current_dir(&job.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    if hidden {
        for var in ["KILN_SESSION", "KILN_TICKET", "KILN_WORKSPACE"] {
            cmd.env_remove(var);
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("cannot start {}: {e}", job.program);
            err_echo(format!("{msg}\n").as_bytes());
            return JobResult {
                exit: None,
                timed_out: false,
                error: Some(msg),
            };
        }
    };
    let pid = child.id();
    let live = Live::add(pid, move || kill_pid_tree(pid));
    if let Some(mut stdin) = child.stdin.take() {
        let prompt = fs::read(&job.stdin_file).unwrap_or_default();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&prompt);
        });
    }
    if let Some(f) = &job.pid_file {
        let _ = fs::write(f, child.id().to_string());
    }
    let out = child
        .stdout
        .take()
        .map(|p| tee(p, job.stdout_file.clone(), out_echo));
    let err = child
        .stderr
        .take()
        .map(|p| tee(p, job.stderr_file.clone(), err_echo));
    let limit = Duration::from_secs(job.timeout_secs.max(1));
    let start = Instant::now();
    let (status, timed_out) = loop {
        match live.reap(&mut child) {
            Ok(Some(s)) => break (Some(s), false),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                live.end(|| {
                    kill_tree(&mut child);
                    let _ = child.wait();
                });
                break (None, true);
            }
            Err(_) => break (None, false),
        }
    };
    if !timed_out {
        for h in [out, err].into_iter().flatten() {
            let until = Instant::now() + Duration::from_secs(5);
            while !h.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
    JobResult {
        exit: status.and_then(|s| s.code()),
        timed_out,
        error: timed_out.then(|| format!("timed out after {} s", job.timeout_secs)),
    }
}

/// Entry point of a Kiln binary started with [`EXEC_FLAG`]: runs the job named by
/// [`ENV_JOB`] and returns the process exit code.
pub fn exec_main() -> i32 {
    let Some(path) = std::env::var_os(ENV_JOB) else {
        eprintln!("{ENV_JOB} is not set");
        return 2;
    };
    let path = PathBuf::from(path);
    let job = match Job::read(&path) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let result = run_job(&job);
    let code = if result.timed_out {
        TIMEOUT_EXIT
    } else {
        result.exit.unwrap_or(1)
    };
    if let Ok(text) = serde_json::to_string(&result) {
        let _ = crate::settings::write_atomic(&job.result_file, text.as_bytes());
    }
    code
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A command that prints its stdin and exits with `code`.
    fn echo_job(dir: &Path, code: i32) -> Job {
        fs::write(dir.join("prompt.md"), "hello prompt").unwrap();
        let (program, args): (&str, Vec<String>) = if cfg!(windows) {
            (
                "cmd.exe",
                vec!["/c".into(), format!("more & exit /b {code}")],
            )
        } else {
            (
                "sh",
                vec!["-c".into(), format!("cat; echo oops >&2; exit {code}")],
            )
        };
        Job {
            program: program.into(),
            args,
            cwd: dir.to_path_buf(),
            stdin_file: dir.join("prompt.md"),
            stdout_file: dir.join("stdout.txt"),
            stderr_file: dir.join("stderr.txt"),
            result_file: dir.join("result.json"),
            pid_file: None,
            timeout_secs: 20,
        }
    }

    #[test]
    fn a_job_pipes_the_prompt_and_captures_output_and_exit() {
        let d = tempfile::tempdir().unwrap();
        let job = echo_job(d.path(), 3);
        let r = run_job(&job);
        assert_eq!(r.exit, Some(3), "{r:?}");
        assert!(!r.timed_out);
        let out = fs::read_to_string(&job.stdout_file).unwrap();
        assert!(out.contains("hello prompt"), "{out:?}");
    }

    #[test]
    fn ending_all_kills_a_check_and_its_child() {
        use crate::process_trees::{self, tests as trees};

        let d = tempfile::tempdir().unwrap();
        let mut job = echo_job(d.path(), 0);
        (job.program, job.args) = trees::beating(d.path());
        let pid_file = d.path().join("pid");
        job.pid_file = Some(pid_file.clone());
        let (r, pid) = std::thread::scope(|scope| {
            let running = scope.spawn(|| run_job(&job));
            trees::wait_for_beat(d.path());
            let pid = fs::read_to_string(&pid_file).unwrap().parse().unwrap();
            assert!(trees::holds(pid));
            process_trees::end_all();
            (running.join().unwrap(), pid)
        });
        assert!(!r.timed_out, "{r:?}");
        assert!(trees::beat_has_stopped(d.path()));
        assert!(!trees::holds(pid));
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_panic() {
        let d = tempfile::tempdir().unwrap();
        let mut job = echo_job(d.path(), 0);
        job.program = "definitely-not-a-program-kiln".into();
        let r = run_job(&job);
        assert_eq!(r.exit, None);
        assert!(r.error.unwrap().contains("cannot start"));
    }

    #[test]
    fn the_time_limit_kills_the_reviewer() {
        let d = tempfile::tempdir().unwrap();
        let mut job = echo_job(d.path(), 0);
        let (program, args): (&str, Vec<String>) = if cfg!(windows) {
            ("ping", vec!["-n".into(), "30".into(), "127.0.0.1".into()])
        } else {
            ("sleep", vec!["30".into()])
        };
        job.program = program.into();
        job.args = args;
        job.timeout_secs = 1;
        let t = Instant::now();
        let r = run_job(&job);
        assert!(r.timed_out, "{r:?}");
        assert!(t.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn jobs_round_trip_through_their_file() {
        let d = tempfile::tempdir().unwrap();
        let job = echo_job(d.path(), 0);
        let path = d.path().join("job.json");
        job.write(&path).unwrap();
        assert_eq!(Job::read(&path).unwrap(), job);
    }

    /// Entry for [`crate::review::run`]'s tests: they start this test binary as the runner.
    #[test]
    fn exec_entry_for_child_processes() {
        if std::env::var_os(ENV_JOB).is_some() {
            let code = exec_main();
            std::process::exit(code);
        }
    }
}
