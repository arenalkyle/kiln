//! `kiln-hook statusline`: the `statusLine` command of the settings Kiln starts Claude Code with.
//!
//! Claude Code replaces `statusLine` across settings levels, so this wrapper keeps the latest
//! stdin of the Session (`<KILN_DATA_DIR>/statusline/<session>.json`, where the usage figures
//! come from; `docs/FORMATS.md`, "Statusline snapshots") and then runs the user's own statusline
//! command, from their local, project or user settings, with the same stdin, printing what it
//! printed. It never fails, bounds the run time, uses no network and only reads settings files.

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::json::{self, Value};

/// How long the user's statusline may run.
const BUDGET: Duration = Duration::from_secs(5);
/// How long output is still collected after the command exited (a background job may keep the
/// pipe open).
const DRAIN: Duration = Duration::from_millis(200);
/// Most bytes of the user's output passed on.
const MAX_OUTPUT: usize = 64 * 1024;
/// Largest settings file read.
const MAX_SETTINGS: u64 = 1024 * 1024;
/// Set for the user's command, so that a statusline naming this wrapper does not loop.
const ENV_NESTED: &str = "KILN_STATUSLINE";

fn env(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// Keeps `input` as the Session's latest snapshot, atomically.
fn keep(data: &Path, session: &str, input: &[u8]) -> std::io::Result<()> {
    let text = String::from_utf8_lossy(input);
    if input.len() as u64 >= MAX_SETTINGS || crate::compact_object(&text).is_none() {
        return Ok(());
    }
    let dir = data.join("statusline");
    fs::create_dir_all(&dir)?;
    let temp = dir.join(format!("{session}.{}.tmp", std::process::id()));
    fs::write(
        &temp,
        crate::spool_line(session, crate::now_millis(), input),
    )?;
    fs::rename(&temp, dir.join(format!("{session}.json"))).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// The `.claude` settings files that can hold the user's `statusLine`, highest precedence first.
fn settings_files(project: Option<&Path>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Some(project) = project {
        let dir = project.join(".claude");
        files.push(dir.join("settings.local.json"));
        files.push(dir.join("settings.json"));
    }
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let user = env("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| env(home).map(|h| PathBuf::from(h).join(".claude")));
    files.extend(user.map(|d| d.join("settings.json")));
    files
}

/// The command of the `statusLine` that would apply without Kiln's: the first file that has the
/// key decides.
fn user_command(files: &[PathBuf]) -> Option<String> {
    let line = files.iter().find_map(|path| {
        let mut text = String::new();
        fs::File::open(path)
            .ok()?
            .take(MAX_SETTINGS)
            .read_to_string(&mut text)
            .ok()?;
        let settings = json::parse(&text)?;
        settings.get("statusLine").map(|v| match v.get("command") {
            Some(Value::Str(c)) if v.get("type").and_then(Value::as_str) != Some("static") => {
                Some(c.clone())
            }
            _ => None,
        })
    })??;
    (!line.trim().is_empty()).then_some(line)
}

/// Where Claude Code was started, from the statusline payload.
fn project_dir(input: &[u8]) -> Option<PathBuf> {
    let v = json::parse(&String::from_utf8_lossy(input))?;
    let text = |a: &str, b: &str| v.get(a).and_then(|w| w.get(b)).and_then(Value::as_str);
    text("workspace", "project_dir")
        .or_else(|| text("workspace", "current_dir"))
        .or_else(|| v.get("cwd").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// Git Bash, which Claude Code prefers on Windows. Never a bare `bash`: that can be WSL's.
#[cfg(windows)]
fn git_bash() -> Option<PathBuf> {
    if let Some(p) = env("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    let from_path = env("PATH").into_iter().flat_map(|path| {
        std::env::split_paths(&path)
            .filter(|d| d.join("git.exe").is_file())
            .flat_map(|d| {
                d.ancestors()
                    .skip(1)
                    .take(2)
                    .map(Path::to_path_buf)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    });
    let installed = [
        ("ProgramFiles", "Git"),
        ("ProgramFiles(x86)", "Git"),
        ("LOCALAPPDATA", "Programs\\Git"),
    ]
    .into_iter()
    .filter_map(|(var, rest)| Some(PathBuf::from(env(var)?).join(rest)));
    from_path
        .chain(installed)
        .map(|root| root.join("bin").join("bash.exe"))
        .find(|p| p.is_file())
}

/// `command` run the way Claude Code runs a statusline command.
#[cfg(windows)]
fn shell(command: &str) -> Command {
    match git_bash() {
        Some(bash) => {
            let mut c = Command::new(bash);
            c.args(["-c", command]);
            c
        }
        None => {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-NonInteractive", "-Command", command]);
            c
        }
    }
}

/// At `c.process_group(0);`: Its own group, so that a timeout can end everything it started.
#[cfg(not(windows))]
fn shell(command: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new("/bin/sh");
    c.args(["-c", command]);
    c.process_group(0);
    c
}

/// A command and everything it starts, so that all of it can be ended.
#[cfg(not(windows))]
struct Tree;

#[cfg(not(windows))]
impl Tree {
    fn of(_: &Child) -> Self {
        Tree
    }

    fn kill(self, child: &mut Child) {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A job object: Git Bash's forks leave no parent chain that `taskkill /T` could follow.
#[cfg(windows)]
struct Tree(win::Handle);

#[cfg(windows)]
impl Tree {
    fn of(child: &Child) -> Self {
        use std::os::windows::io::AsRawHandle;
        Tree(win::job_with(child.as_raw_handle()))
    }

    fn kill(self, child: &mut Child) {
        win::terminate(self.0);
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The few `kernel32` calls the wrapper needs, declared here to keep the hook dependency-free.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    pub type Handle = *mut c_void;
    const HANDLE_FLAG_INHERIT: u32 = 1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetHandleInformation(object: Handle, mask: u32, flags: u32) -> i32;
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> Handle;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, code: u32) -> i32;
    }

    /// Stops children inheriting the wrapper's own pipes. Claude Code waits for them to close,
    /// so a process left behind by the user's command must not hold one.
    pub fn keep_std_handles() {
        for handle in [
            std::io::stdin().as_raw_handle(),
            std::io::stdout().as_raw_handle(),
            std::io::stderr().as_raw_handle(),
        ] {
            // SAFETY: a flag change on a handle this process owns; a bad handle only fails.
            unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
        }
    }

    /// A new job holding `process`. Its handle closes when the wrapper exits.
    pub fn job_with(process: Handle) -> Handle {
        // SAFETY: null attributes and name are allowed; `process` is a live child's handle, and
        // failure of either call leaves a job that holds nothing.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            AssignProcessToJobObject(job, process);
            job
        }
    }

    pub fn terminate(job: Handle) {
        // SAFETY: `job` came from `job_with`; a null or stale handle only fails.
        unsafe { TerminateJobObject(job, 1) };
    }
}

/// Runs `command` with `input` on stdin. Its output, or `None` when it failed or took longer
/// than `budget`.
///
/// At `if let Some(mut stdin) = child.stdin.take()`: Both pipes on their own threads: a command
/// that reads nothing or says much must not stall.
fn run_user(command: &str, input: Vec<u8>, budget: Duration) -> Option<Vec<u8>> {
    #[cfg(windows)]
    win::keep_std_handles();
    let mut child = shell(command)
        .env(ENV_NESTED, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let tree = Tree::of(&child);
    let started = Instant::now();
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        while let Ok(n @ 1..) = stdout.read(&mut chunk) {
            if tx.send(chunk[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut out = Vec::new();
    let mut exited: Option<(bool, Instant)> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(chunk) if out.len() < MAX_OUTPUT => out.extend(chunk),
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) if exited.is_some() => break,
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(5)),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if exited.is_none()
            && let Some(status) = child.try_wait().ok()?
        {
            exited = Some((status.success(), Instant::now()));
        }
        if exited.is_some_and(|(_, at)| at.elapsed() >= DRAIN) {
            break;
        }
        if started.elapsed() >= budget {
            if exited.is_none() {
                tree.kill(&mut child);
                return None;
            }
            break;
        }
    }
    exited.filter(|(ok, _)| *ok).map(|_| out)
}

/// The wrapper's whole run.
///
/// At `let _ = keep(Path::new(&data), &session, &input);`: Best effort: the user's statusline shows
/// either way.
pub fn run() {
    let input = crate::read_stdin();
    let session = std::env::var("KILN_SESSION").unwrap_or_default();
    if let Some(data) = env("KILN_DATA_DIR")
        && crate::valid_session(&session)
    {
        let _ = keep(Path::new(&data), &session, &input);
    }
    if env(ENV_NESTED).is_some() {
        return;
    }
    let project = project_dir(&input).or_else(|| std::env::current_dir().ok());
    let Some(command) = user_command(&settings_files(project.as_deref())) else {
        return;
    };
    if let Some(out) = run_user(&command, input, BUDGET) {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(&out);
        let _ = stdout.flush();
    }
}
