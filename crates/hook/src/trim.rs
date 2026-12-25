//! Shortens long `Bash` and `PowerShell` results before Claude reads them. The whole output is
//! saved to `<KILN_DATA_DIR>/output/<session>/<n>.txt` first. Whatever goes wrong, nothing is
//! said and Claude gets the output as it is.
//!
//! Only `PostToolUse` can replace a result: Claude Code reports a command that exits non-zero as
//! `PostToolUseFailure`, which has no such field.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::json::{self, Value};
use crate::trim_rules::{MARK, cut_line, failures_and_edges};

/// Largest saved output of Claude Code's own that is read back, in bytes.
const MAX_PERSISTED: u64 = 32 * 1024 * 1024;

/// What the command does, which decides what stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Reads a file or searches: the first part.
    Reading,
    /// Anything else: start, failures and end.
    Other,
}

/// The JSON to print for `input`, when it is a result over `limit` characters.
pub fn run(data: &Path, session: &str, limit: usize, input: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(input).ok()?;
    if !text.contains("PostToolUse") {
        return None;
    }
    let event = json::parse(text)?;
    let field = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    if field(&event, "hook_event_name")? != "PostToolUse"
        || !matches!(field(&event, "tool_name")?.as_str(), "Bash" | "PowerShell")
    {
        return None;
    }
    let command = field(event.get("tool_input")?, "command")?;
    let response = event.get("tool_response")?;
    let flag = |key| response.get(key).and_then(Value::as_bool).unwrap_or(false);
    if flag("isImage") || reads_saved(&command, data) {
        return None;
    }
    let stderr = field(response, "stderr").unwrap_or_default();
    let stdout = match field(response, "persistedOutputPath") {
        Some(path) => read_persisted(Path::new(&path))?,
        None => field(response, "stdout")?,
    };
    if stdout.contains('\0') || stderr.contains('\0') {
        return None;
    }
    let (out_chars, err_chars) = (stdout.chars().count(), stderr.chars().count());
    if out_chars + err_chars <= limit {
        return None;
    }
    let trim_err = err_chars > limit;
    let budget = if trim_err {
        limit / 2
    } else {
        (limit - err_chars).max(limit / 4)
    };
    if !trim_err && out_chars <= budget {
        return None;
    }
    let mut whole = stdout.clone();
    if trim_err {
        whole.push_str("\n[stderr]\n");
        whole.push_str(&stderr);
    }
    let path = save(&data.join("output").join(session), &whole)?;
    let shown = path.display().to_string();
    let new_out = if out_chars <= budget {
        stdout
    } else {
        match kind(&command) {
            Kind::Reading => first_part(&stdout, budget, &shown),
            Kind::Other => failures_and_edges(&stdout, budget, &shown),
        }
    };
    let new_err = if trim_err {
        failures_and_edges(&stderr, limit / 2, &shown)
    } else {
        stderr
    };
    Some(format!(
        "{{\"hookSpecificOutput\":{{\"hookEventName\":\"PostToolUse\",\"updatedToolOutput\":\
         {{\"stdout\":{},\"stderr\":{},\"interrupted\":{},\"isImage\":false}}}}}}",
        crate::json_string(&new_out),
        crate::json_string(&new_err),
        flag("interrupted"),
    ))
}

/// True when `command` names a file under the saved outputs, of this or any Session.
fn reads_saved(command: &str, data: &Path) -> bool {
    let folder = data
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let needle = format!("{folder}/output/").to_lowercase();
    command
        .replace('\\', "/")
        .replace("//", "/")
        .to_lowercase()
        .contains(&needle)
}

/// Claude Code's own copy of an output too long for the hook's payload.
fn read_persisted(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_PERSISTED {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_PERSISTED).read_to_end(&mut bytes).ok()?;
    Some(
        String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    )
}

/// Writes `text` as the next free `<n>.txt` of `dir`; `None` when that is not possible.
fn save(dir: &Path, text: &str) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let last = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".txt")?
                .parse::<u64>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    for n in last + 1..last + 20 {
        let path = dir.join(format!("{n}.txt"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if file.write_all(text.as_bytes()).is_err() {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return None;
                }
                return Some(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

/// The words of a command line's segments (split at `&&`, `||`, `;` and newlines), each a list of
/// pipeline stages. Quoted text does not split.
fn segments(command: &str) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    let mut stages = Vec::new();
    let mut stage = String::new();
    let mut quote = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            stage.push(c);
            continue;
        }
        let double = |chars: &mut std::iter::Peekable<std::str::Chars>| chars.next_if_eq(&c);
        match c {
            '"' | '\'' => {
                quote = Some(c);
                stage.push(c);
            }
            ';' | '\n' => {
                stages.push(std::mem::take(&mut stage));
                all.push(std::mem::take(&mut stages));
            }
            '&' if double(&mut chars).is_some() => {
                stages.push(std::mem::take(&mut stage));
                all.push(std::mem::take(&mut stages));
            }
            '|' => {
                stages.push(std::mem::take(&mut stage));
                if double(&mut chars).is_some() {
                    all.push(std::mem::take(&mut stages));
                }
            }
            _ => stage.push(c),
        }
    }
    stages.push(stage);
    all.push(stages);
    all
}

/// The program a stage runs (lower case, without folder or `.exe`) and its arguments, looking
/// past assignments and wrappers such as `rtk`.
fn program(stage: &str) -> Option<(String, bool, Vec<&str>)> {
    let mut words = stage.split_whitespace();
    let mut rtk = false;
    loop {
        let word = words.next()?;
        let name = word
            .trim_matches(['"', '\'', '(', ')', '{', '}'])
            .rsplit(['/', '\\'])
            .next()?
            .to_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name).to_owned();
        match name.as_str() {
            "rtk" => rtk = true,
            "proxy" if rtk => rtk = false,
            "sudo" | "time" | "env" | "nice" | "command" | "" => {}
            "timeout" => {
                words.next();
            }
            _ if name.contains('=') => {}
            _ => return Some((name, rtk, words.collect())),
        }
    }
}

fn is_search(name: &str) -> bool {
    matches!(
        name,
        "grep" | "egrep" | "fgrep" | "rg" | "select-string" | "sls"
    )
}

fn kind(command: &str) -> Kind {
    let mut reading = false;
    for stages in segments(command) {
        let Some((name, rtk, args)) = stages.first().and_then(|s| program(s)) else {
            continue;
        };
        if matches!(
            name.as_str(),
            "cd" | "pushd"
                | "popd"
                | "set-location"
                | "echo"
                | "printf"
                | "export"
                | "set"
                | "true"
        ) {
            continue;
        }
        let reads = is_search(&name)
            || matches!(
                name.as_str(),
                "cat" | "head" | "get-content" | "gc" | "type"
            )
            || (name == "sed" && args.iter().any(|a| a.starts_with("-n")))
            || (rtk && name == "read")
            || (stages.len() > 1
                && stages
                    .last()
                    .and_then(|s| program(s))
                    .is_some_and(|(last, ..)| is_search(&last)));
        if !reads {
            return Kind::Other;
        }
        reading = true;
    }
    if reading { Kind::Reading } else { Kind::Other }
}

/// The first whole lines that fit in `budget` characters, and where the rest is.
fn first_part(text: &str, budget: usize, path: &str) -> String {
    let room = budget.saturating_sub(path.chars().count() + 2 * MARK);
    let total = text.lines().count();
    let mut out = String::new();
    let (mut used, mut shown) = (0, 0);
    for line in text.lines() {
        let cost = line.chars().count() + 1;
        if used + cost > room {
            break;
        }
        out.push_str(line);
        out.push('\n');
        used += cost;
        shown += 1;
    }
    if shown == 0 {
        let first = text.lines().next().unwrap_or_default();
        out = cut_line(first, room.saturating_sub(2 * MARK));
        out.push('\n');
        shown = 1;
    }
    out.push_str(&format!(
        "[Kiln: lines 1 to {shown} of {total} shown. The rest: {path}]"
    ));
    out
}

#[cfg(test)]
#[path = "trim_tests.rs"]
mod tests;
