//! `kiln-hook statusline` against temp settings: the user's own statusline keeps working.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const HOOK: &str = env!("CARGO_BIN_EXE_kiln-hook");

struct Env {
    _tmp: tempfile::TempDir,
    /// Stands in for the home folder; holds `.claude/settings.json`.
    home: PathBuf,
    /// The folder Claude Code was started in, with a space and a quote in its name.
    project: PathBuf,
    data: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("temp dir");
        let home = tmp.path().join("home");
        let project = tmp.path().join("my project's");
        let data = tmp.path().join("data");
        for dir in [&home, &project, &data] {
            fs::create_dir_all(dir).expect("dir");
        }
        Self {
            _tmp: tmp,
            home,
            project,
            data,
        }
    }

    fn payload(&self) -> String {
        serde_json::json!({
            "session_id": "abc",
            "workspace": {"project_dir": self.project.to_string_lossy()},
            "rate_limits": {"five_hour": {"used_percentage": 12.5, "resets_at": 4_000_000_000_u64}},
        })
        .to_string()
    }

    fn run_with(&self, payload: &str) -> Output {
        let mut child = Command::new(HOOK)
            .arg("statusline")
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("KILN_STATUSLINE")
            .env("KILN_SESSION", "s-1")
            .env("KILN_DATA_DIR", &self.data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn kiln-hook");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(payload.as_bytes())
            .expect("write");
        let out = child.wait_with_output().expect("wait");
        assert!(out.status.success(), "{out:?}");
        out
    }

    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.run_with(&self.payload()).stdout).into_owned()
    }
}

/// Writes a settings file with a command statusline.
fn set(root: &Path, file: &str, command: &str) {
    let dir = root.join(".claude");
    fs::create_dir_all(&dir).expect("dir");
    let doc = serde_json::json!({"statusLine": {"type": "command", "command": command}});
    fs::write(dir.join(file), doc.to_string()).expect("write");
}

/// A command line every shell Claude Code uses understands (`sh`, Git Bash and PowerShell).
fn say(word: &str) -> String {
    format!("echo '{word}'")
}

#[test]
fn without_a_user_statusline_nothing_is_printed_and_the_payload_is_kept() {
    let env = Env::new();
    assert_eq!(env.stdout(), "");
    let kept = fs::read_to_string(env.data.join("statusline").join("s-1.json")).expect("snapshot");
    let kept: serde_json::Value = serde_json::from_str(&kept).expect("json");
    assert_eq!(kept["v"], 1);
    assert_eq!(kept["session"], "s-1");
    assert_eq!(
        kept["payload"]["rate_limits"]["five_hour"]["used_percentage"],
        12.5
    );
}

#[test]
fn local_beats_project_beats_user() {
    let env = Env::new();
    set(&env.home, "settings.json", &say("user"));
    assert_eq!(env.stdout().trim(), "user");
    set(&env.project, "settings.json", &say("project"));
    assert_eq!(env.stdout().trim(), "project");
    set(&env.project, "settings.local.json", &say("local"));
    assert_eq!(env.stdout().trim(), "local");
}

#[test]
fn a_config_dir_replaces_the_home_folder() {
    let env = Env::new();
    set(&env.home, "settings.json", &say("home"));
    let other = env.data.join("claude config");
    fs::create_dir_all(&other).expect("dir");
    fs::write(
        other.join("settings.json"),
        serde_json::json!({"statusLine": {"type": "command", "command": say("moved")}}).to_string(),
    )
    .expect("write");
    let mut child = Command::new(HOOK)
        .arg("statusline")
        .env("CLAUDE_CONFIG_DIR", &other)
        .env_remove("KILN_STATUSLINE")
        .env_remove("KILN_SESSION")
        .env_remove("KILN_WORKSPACE")
        .env_remove("KILN_DATA_DIR")
        .env_remove("KILN_CONFIG_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(env.payload().as_bytes())
        .expect("write");
    let out = child.wait_with_output().expect("wait");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "moved");
}

/// At `let dir = env.home.join("my scripts");`: A script in a folder with a space and a quote,
/// named the way users quote it.
#[test]
fn the_user_command_gets_the_same_stdin_and_keeps_its_quoting() {
    let env = Env::new();
    let dir = env.home.join("my scripts");
    fs::create_dir_all(&dir).expect("dir");
    let copy = dir.join("seen.json");
    let slashed = copy.to_string_lossy().replace('\\', "/");
    let command = if cfg!(windows) && !has_git_bash() {
        format!("$input | Set-Content -NoNewline \"{slashed}\"; echo \"two  spaces\"")
    } else {
        format!("cat > \"{slashed}\" && printf '%s\\n' \"two  spaces\"")
    };
    set(&env.home, "settings.json", &command);
    assert_eq!(env.stdout().trim_end(), "two  spaces");
    let seen = fs::read_to_string(copy).expect("the command saw stdin");
    assert_eq!(seen.trim(), env.payload());
}

/// At `set(&env.home, "settings.json", &say("user"));`: An unreadable higher file does not hide the
/// user's.
///
/// At `let out = env.run_with("not json");`: Garbage on stdin is not kept and does not stop the
/// wrapper.
#[test]
fn a_failing_or_broken_user_statusline_prints_nothing() {
    let env = Env::new();
    set(&env.home, "settings.json", "echo partial; exit 3");
    assert_eq!(env.stdout(), "");
    set(&env.home, "settings.json", "kiln-no-such-command-zz");
    assert_eq!(env.stdout(), "");
    set(&env.home, "settings.json", &say("user"));
    fs::create_dir_all(env.project.join(".claude")).expect("dir");
    fs::write(
        env.project.join(".claude").join("settings.json"),
        "{ not json",
    )
    .expect("write");
    assert_eq!(env.stdout().trim(), "user");
    let out = env.run_with("not json");
    assert!(out.status.success());
}

/// At `assert_eq!(env.stdout(), "");`: Returns, pipes closed, long before the command would have
/// ended.
#[test]
fn a_slow_user_statusline_is_cut_off() {
    let env = Env::new();
    set(&env.home, "settings.json", "sleep 60; echo late");
    let start = Instant::now();
    assert_eq!(env.stdout(), "");
    let took = start.elapsed();
    assert!(took >= Duration::from_secs(4), "{took:?}");
    assert!(took < Duration::from_secs(30), "{took:?}");
}

#[test]
fn a_statusline_naming_the_wrapper_does_not_loop() {
    let env = Env::new();
    let hook = HOOK.replace('\\', "/");
    let call = if cfg!(windows) && !has_git_bash() {
        format!("& '{hook}' statusline")
    } else {
        format!("'{hook}' statusline")
    };
    set(&env.home, "settings.json", &call);
    assert_eq!(env.stdout(), "");
}

fn has_git_bash() -> bool {
    cfg!(windows)
        && (Path::new(r"C:\Program Files\Git\bin\bash.exe").is_file()
            || std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").is_some())
}
