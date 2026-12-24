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

/// Largest saved output of Claude Code's own that is read back, in bytes.
const MAX_PERSISTED: u64 = 32 * 1024 * 1024;
/// Longest line kept whole in the output of a command that is not reading, in characters.
const LINE_CAP: usize = 500;
/// Characters reserved for one mark.
const MARK: usize = 40;
/// Lines kept from the start and from the end.
const EDGE: usize = 40;
/// Lines from the end that are kept before anything else.
const LAST: usize = 10;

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

/// `line` cut to `max` characters, with a mark when something is left out.
fn cut_line(line: &str, max: usize) -> String {
    match line.char_indices().nth(max) {
        None => line.to_owned(),
        Some((at, _)) => format!(
            "{}[Kiln: {} characters left out of this line]",
            &line[..at],
            line[at..].chars().count()
        ),
    }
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

/// How strongly a line looks like a failure: 2 where a tool reports one, 1 where a word of it
/// appears, 0 otherwise. Lines of passed tests are 0 whatever the test is called.
fn failure(line: &str) -> u8 {
    let start = line.trim_start();
    if start.starts_with("PASS ") || (start.starts_with("test ") && start.ends_with("... ok")) {
        return 0;
    }
    if ["FAIL", "error", "Error", "ERROR", "fatal:", "panic"]
        .iter()
        .any(|p| start.starts_with(p))
        || line.contains("panicked at")
    {
        return 2;
    }
    let bytes = line.as_bytes();
    let words: [&[u8]; 5] = [b"error", b"fail", b"panic", b"exception", b"fatal"];
    let found = (0..bytes.len()).any(|i| {
        matches!(bytes[i] | 0x20, b'e' | b'f' | b'p')
            && words.iter().any(|w| {
                bytes
                    .get(i..i + w.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(w))
            })
    });
    u8::from(found)
}

/// Which lines stay, within a budget of characters.
struct Pick {
    costs: Vec<usize>,
    keep: Vec<bool>,
    used: usize,
    budget: usize,
}

impl Pick {
    /// Keeps line `i` when it fits, counting the marks it adds or removes.
    fn add(&mut self, i: usize) {
        if self.keep.get(i) != Some(&false) {
            return;
        }
        let before = i > 0 && !self.keep[i - 1];
        let after = self.keep.get(i + 1) == Some(&false);
        let mut used = self.used + self.costs[i];
        if before && after {
            used += MARK;
        } else if !before && !after {
            used = used.saturating_sub(MARK);
        }
        if used <= self.budget {
            self.used = used;
            self.keep[i] = true;
        }
    }
}

/// The first and last lines and every failure with 2 lines around it, with a mark at every gap.
/// When not all of that fits: the last few lines, then failures, then the end, the start and the
/// lines around failures.
fn failures_and_edges(text: &str, budget: usize, path: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let cap = LINE_CAP.min(budget / 4);
    let marks: Vec<u8> = lines.iter().map(|l| failure(l)).collect();
    let mut pick = Pick {
        costs: lines
            .iter()
            .map(|l| match l.char_indices().nth(cap) {
                None => l.chars().count() + 1,
                Some(_) => cap + MARK + 10,
            })
            .collect(),
        keep: vec![false; total],
        used: MARK,
        budget: budget.saturating_sub(path.chars().count() + 3 * MARK),
    };
    (total.saturating_sub(LAST)..total)
        .rev()
        .for_each(|i| pick.add(i));
    for level in [2, 1] {
        (0..total)
            .filter(|&i| marks[i] == level)
            .for_each(|i| pick.add(i));
    }
    (total.saturating_sub(EDGE)..total)
        .rev()
        .for_each(|i| pick.add(i));
    (0..EDGE.min(total)).for_each(|i| pick.add(i));
    for distance in [1, 2] {
        for i in (0..total).filter(|&i| marks[i] > 0) {
            if let Some(above) = i.checked_sub(distance) {
                pick.add(above);
            }
            pick.add(i + distance);
        }
    }
    let mut out = String::new();
    let (mut gap, mut shown, mut missed) = (0, 0, 0);
    for (i, line) in lines.iter().enumerate() {
        if pick.keep[i] {
            if gap > 0 {
                out.push_str(&format!("[Kiln: {gap} lines left out]\n"));
                gap = 0;
            }
            out.push_str(&cut_line(line, cap));
            out.push('\n');
            shown += 1;
        } else {
            gap += 1;
            missed += usize::from(marks[i] > 0);
        }
    }
    if gap > 0 {
        out.push_str(&format!("[Kiln: {gap} lines left out]\n"));
    }
    let failures = match missed {
        0 => String::new(),
        n => format!(" {n} lines that look like failures did not fit."),
    };
    out.push_str(&format!(
        "[Kiln: {shown} of {total} lines shown.{failures} All of it: {path}]"
    ));
    out
}

#[cfg(test)]
#[path = "trim_tests.rs"]
mod tests;
