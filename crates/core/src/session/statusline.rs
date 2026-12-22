//! The `statusLine` entry of the generated settings (the wrapper itself is `kiln-hook
//! statusline`). Claude Code takes the whole entry from one settings level, so the user's other
//! keys are copied into Kiln's. The user's files are only read.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// The `statusLine` keys besides the command that the user may have set.
const KEPT_KEYS: [&str; 3] = ["padding", "refreshInterval", "hideVimModeIndicator"];

/// The wrapper's command line. `powershell` is for Windows without Git Bash, where Claude Code
/// runs statusline commands in PowerShell.
pub(crate) fn command(hook: &Path, powershell: bool) -> String {
    let path = hook.to_string_lossy().replace('\\', "/");
    let plain = path
        .chars()
        .all(|c| c.is_alphanumeric() || "/._-:~+".contains(c));
    if plain {
        format!("{path} statusline")
    } else if powershell {
        format!("& '{}' statusline", path.replace('\'', "''"))
    } else {
        format!("'{}' statusline", path.replace('\'', r"'\''"))
    }
}

/// Whether Claude Code will find no Git Bash (the wrapper looks in the same places).
pub(crate) fn powershell_only() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let named = var("CLAUDE_CODE_GIT_BASH_PATH").is_some_and(|p| p.is_file());
    let on_path = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("git.exe").is_file()));
    let installed = [
        ("ProgramFiles", "Git"),
        ("ProgramFiles(x86)", "Git"),
        ("LOCALAPPDATA", "Programs/Git"),
    ]
    .iter()
    .any(|(k, rest)| var(k).is_some_and(|d| d.join(rest).join("bin/bash.exe").is_file()));
    !(named || on_path || installed)
}

/// The user's other `statusLine` keys as they would apply in `project`: local, then project,
/// then user settings.
pub(crate) fn user_keys(
    project: &Path,
    env: impl Fn(&str) -> Option<OsString>,
) -> Map<String, Value> {
    let get = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let user = get("CLAUDE_CONFIG_DIR").or_else(|| get(home).map(|h| h.join(".claude")));
    let local = project.join(".claude");
    let files = [
        Some(local.join("settings.local.json")),
        Some(local.join("settings.json")),
        user.map(|d| d.join("settings.json")),
    ];
    let line = files.into_iter().flatten().find_map(|p| {
        let text = std::fs::read_to_string(p).ok()?;
        let settings: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        settings.get("statusLine").cloned()
    });
    KEPT_KEYS
        .iter()
        .filter_map(|k| Some(((*k).to_owned(), line.as_ref()?.get(k)?.clone())))
        .collect()
}

/// Kiln's `statusLine` entry.
pub(crate) fn entry(hook: &Path, powershell: bool, keys: &Map<String, Value>) -> Value {
    let mut line = keys.clone();
    line.insert("type".into(), json!("command"));
    line.insert("command".into(), json!(command(hook, powershell)));
    Value::Object(line)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_quoted_for_each_shell() {
        let plain = Path::new(r"C:\Kiln\kiln-hook.exe");
        assert_eq!(command(plain, true), "C:/Kiln/kiln-hook.exe statusline");
        let odd = Path::new("/opt/it's $here/kiln-hook");
        assert_eq!(
            command(odd, false),
            r"'/opt/it'\''s $here/kiln-hook' statusline"
        );
        assert_eq!(
            command(odd, true),
            "& '/opt/it''s $here/kiln-hook' statusline"
        );
    }

    #[test]
    fn the_users_other_keys_are_kept_from_the_winning_file() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("claude");
        let project = tmp.path().join("p");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        let env = |k: &str| (k == "CLAUDE_CONFIG_DIR").then(|| home.clone().into_os_string());
        assert!(user_keys(&project, env).is_empty());
        std::fs::write(
            home.join("settings.json"),
            r#"{"statusLine":{"type":"command","command":"a","padding":2,"refreshInterval":5}}"#,
        )
        .unwrap();
        let keys = user_keys(&project, env);
        assert_eq!(keys.get("padding"), Some(&json!(2)));
        assert_eq!(keys.get("refreshInterval"), Some(&json!(5)));
        assert_eq!(keys.get("command"), None);
        std::fs::write(
            project.join(".claude/settings.json"),
            r#"{"statusLine":{"type":"command","command":"b"}}"#,
        )
        .unwrap();
        assert!(user_keys(&project, env).is_empty());
    }
}
