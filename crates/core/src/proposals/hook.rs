//! A proposed hook: a JSON draft, and the one entry it adds to a `settings.json` without
//! changing any other byte.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::scripts::card::visible;
use crate::scripts::looks_secret;

/// The hook events of Claude Code, with when each runs.
const EVENTS: [(&str, &str); 9] = [
    ("PreToolUse", "before Claude uses a tool"),
    ("PostToolUse", "after Claude uses a tool"),
    ("UserPromptSubmit", "each time you send a prompt"),
    ("Notification", "when Claude notifies you"),
    ("Stop", "when Claude finishes answering"),
    ("SubagentStop", "when a sub-agent finishes"),
    ("SessionStart", "when a Claude session starts"),
    ("SessionEnd", "when a Claude session ends"),
    ("PreCompact", "before Claude compacts the conversation"),
];
/// In `command`, stands for the quoted path the script is saved at.
pub const SCRIPT_MARK: &str = "{script}";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HookScript {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HookDraft {
    pub event: String,
    #[serde(default)]
    pub matcher: String,
    pub command: String,
    #[serde(default)]
    pub script: Option<HookScript>,
}

/// Whether a [`SCRIPT_MARK`] is inside quotes or touches one, so the quoted path put there would
/// end up unquoted.
fn quotes_mark(command: &str) -> bool {
    let mut open = None;
    let mut escaped = false;
    let mut before = ' ';
    for (at, c) in command.char_indices() {
        if command[at..].starts_with(SCRIPT_MARK) {
            let after = command[at + SCRIPT_MARK.len()..].chars().next();
            if open.is_some()
                || matches!(before, '"' | '\'' | '\\')
                || matches!(after, Some('"' | '\''))
            {
                return true;
            }
        }
        if escaped {
            escaped = false;
        } else if c == '\\' && open != Some('\'') {
            escaped = true;
        } else if open == Some(c) {
            open = None;
        } else if open.is_none() && matches!(c, '"' | '\'') {
            open = Some(c);
        }
        before = c;
    }
    false
}

/// The draft; `Err` lists every broken rule.
pub fn parse(text: &str) -> std::result::Result<HookDraft, Vec<String>> {
    let draft: HookDraft = serde_json::from_str(text)
        .map_err(|e| vec![format!("the JSON does not fit a hook: {e}")])?;
    let mut broken = Vec::new();
    if !EVENTS.iter().any(|(name, _)| *name == draft.event) {
        let names: Vec<&str> = EVENTS.iter().map(|(n, _)| *n).collect();
        broken.push(format!("`event` must be one of {}", names.join(", ")));
    }
    let one_line = |s: &str| s.chars().all(|c| c != '\n' && c != '\t' && visible(c));
    if !one_line(&draft.matcher) || draft.matcher.contains('`') {
        broken.push("`matcher` must be one line of visible text without backticks".to_owned());
    }
    if draft.command.trim().is_empty() || !one_line(&draft.command) {
        broken.push("`command` must be one line of visible text".to_owned());
    }
    if draft.script.is_some() != draft.command.contains(SCRIPT_MARK) {
        broken.push(format!(
            "`command` names the script as {SCRIPT_MARK}, and only when there is a `script`"
        ));
    }
    if quotes_mark(&draft.command) {
        broken.push(format!(
            "leave {SCRIPT_MARK} unquoted in `command`: Kiln quotes the path"
        ));
    }
    // The file's own text was checked, but JSON escapes hide from that.
    let fields = [&draft.matcher, &draft.command]
        .into_iter()
        .chain(draft.script.iter().flat_map(|s| [&s.name, &s.content]));
    if fields.into_iter().any(|f| looks_secret(f)) {
        broken.push("the draft holds what looks like a secret".to_owned());
    }
    if let Some(s) = &draft.script {
        let safe = !s.name.is_empty()
            && s.name.len() <= 64
            && !s.name.starts_with(['.', '-'])
            && !s.name.ends_with('.')
            && s.name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
            && !matches!(
                s.name.split('.').next(),
                Some("con" | "prn" | "aux" | "nul")
            );
        if !safe {
            broken.push("`script.name` must be a file name of `a-z 0-9 - _ .`".to_owned());
        }
        if !s.content.chars().all(visible) {
            broken.push("`script.content` has control or invisible characters".to_owned());
        }
    }
    if broken.is_empty() {
        Ok(draft)
    } else {
        Err(broken)
    }
}

/// When the hook runs, in words. The matcher holds no backtick.
pub fn when(draft: &HookDraft) -> String {
    let base = EVENTS
        .iter()
        .find(|(name, _)| *name == draft.event)
        .map_or("on a Claude event", |(_, words)| words);
    let only = if draft.matcher.is_empty() {
        String::new()
    } else {
        format!(", only for `{}`", draft.matcher)
    };
    format!("Runs by itself, without asking, {base}{only}.")
}

/// The entry appended to the event's list.
pub(super) fn group(matcher: &str, command: &str) -> Value {
    let hooks = json!([{"type": "command", "command": command}]);
    if matcher.is_empty() {
        json!({"hooks": hooks})
    } else {
        json!({"matcher": matcher, "hooks": hooks})
    }
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    i
}

fn skip_string(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    i + 1
}

/// The end of the value starting at `i` of text that parses as JSON.
fn skip_value(b: &[u8], mut i: usize) -> usize {
    match b.get(i) {
        Some(b'"') => skip_string(b, i),
        Some(b'{' | b'[') => {
            let mut depth = 0;
            while i < b.len() {
                match b[i] {
                    b'"' => {
                        i = skip_string(b, i);
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => depth -= 1,
                    _ => {}
                }
                i += 1;
                if depth == 0 {
                    break;
                }
            }
            i
        }
        _ => {
            while b
                .get(i)
                .is_some_and(|c| !c.is_ascii_whitespace() && !b",]}".contains(c))
            {
                i += 1;
            }
            i
        }
    }
}

/// Where the value of `key` starts in the object at `open`; the last one wins, as when parsing.
fn member(text: &str, open: usize, key: &str) -> Option<usize> {
    let b = text.as_bytes();
    let mut found = None;
    let mut i = skip_ws(b, open + 1);
    while b.get(i) == Some(&b'"') {
        let end = skip_string(b, i);
        let name: String = serde_json::from_str(text.get(i..end)?).ok()?;
        let value = skip_ws(b, skip_ws(b, end) + 1);
        if name == key {
            found = Some(value);
        }
        i = skip_ws(b, skip_value(b, value));
        if b.get(i) == Some(&b',') {
            i = skip_ws(b, i + 1);
        }
    }
    found
}

fn leading(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// `text` with `value` (as `"key": value` when `key` is given) added last to the container at
/// `open`.
fn insert(text: &str, open: usize, key: Option<&str>, value: &Value) -> Option<String> {
    let close = skip_value(text.as_bytes(), open).checked_sub(1)?;
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let unit = text
        .lines()
        .map(leading)
        .find(|w| !w.is_empty())
        .unwrap_or("  ");
    let line_start = text[..open].rfind('\n').map_or(0, |at| at + 1);
    let base = leading(&text[line_start..]);
    let inner = format!("{base}{unit}");
    let pretty = serde_json::to_string_pretty(value).ok()?;
    let mut item = key.map_or_else(String::new, |k| format!("{}: ", json!(k)));
    for (n, line) in pretty.lines().enumerate() {
        if n > 0 {
            item.push_str(newline);
            item.push_str(&inner);
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        item.push_str(&unit.repeat(spaces / 2));
        item.push_str(&line[spaces..]);
    }
    let last = text[..close].trim_end().len();
    Some(if last == open + 1 {
        let tail = if text[last..close].contains('\n') {
            String::new()
        } else {
            format!("{newline}{base}")
        };
        format!(
            "{}{newline}{inner}{item}{tail}{}",
            &text[..last],
            &text[last..]
        )
    } else {
        format!("{},{newline}{inner}{item}{}", &text[..last], &text[last..])
    })
}

/// `old` (`None`: no file yet) with `entry` appended to `hooks.<event>`. `Err` says why nothing
/// may be written.
pub(super) fn add_entry(
    old: Option<&str>,
    event: &str,
    entry: &Value,
) -> std::result::Result<String, String> {
    let Some(old) = old else {
        let new = json!({"hooks": {event: [entry]}});
        return serde_json::to_string_pretty(&new)
            .map(|t| t + "\n")
            .map_err(|e| e.to_string());
    };
    let bom = if old.starts_with('\u{feff}') { 3 } else { 0 };
    let text = &old[bom..];
    let mut want: Value =
        serde_json::from_str(text).map_err(|e| format!("it cannot be parsed ({e})"))?;
    let shape = || "`hooks` is not an object of lists".to_owned();
    let root = want.as_object_mut().ok_or("it is not a JSON object")?;
    let list = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(shape)?
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(shape)?;
    let present = list.iter().any(|g| {
        g.get("matcher").and_then(Value::as_str).unwrap_or("")
            == entry.get("matcher").and_then(Value::as_str).unwrap_or("")
            && g.get("hooks").and_then(Value::as_array).is_some_and(|hs| {
                hs.iter()
                    .any(|h| h.get("command") == entry["hooks"][0].get("command"))
            })
    });
    if present {
        return Err("this hook is already there".to_owned());
    }
    list.push(entry.clone());

    let open = skip_ws(text.as_bytes(), 0);
    let new = match member(text, open, "hooks") {
        None => insert(text, open, Some("hooks"), &json!({event: [entry]})),
        Some(hooks) => match member(text, hooks, event) {
            None => insert(text, hooks, Some(event), &json!([entry])),
            Some(list) => insert(text, list, None, entry),
        },
    }
    .filter(|new| serde_json::from_str::<Value>(new).is_ok_and(|v| v == want))
    .ok_or("the entry cannot be added without changing other text")?;
    Ok(format!("{}{new}", &old[..bom]))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// `new` must be `old` with one run of bytes put in.
    fn only_added(old: &str, new: &str) {
        let head = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b);
        let head = head.count();
        let rest = &old.as_bytes()[head..];
        assert!(new.as_bytes().ends_with(rest), "{old:?} -> {new:?}");
    }

    #[test]
    fn an_entry_is_added_and_every_other_byte_stays() {
        let entry = group("Edit", "fmt");
        for old in [
            "{}",
            "{\n}",
            "{\r\n\t\"model\": \"x}\",\r\n\t\"odd\":   [1,2]\r\n}\r\n",
            "\u{feff}{\"hooks\":{}}",
            "{\n  \"hooks\": {\n    \"Stop\": []\n  }\n}\n",
            "{\"hooks\":{\"PostToolUse\":[{\"matcher\":\"Bash\",\"hooks\":[]}]},\"z\":null}",
        ] {
            let new = add_entry(Some(old), "PostToolUse", &entry).unwrap();
            only_added(old, &new);
            let v: Value = serde_json::from_str(new.trim_start_matches('\u{feff}')).unwrap();
            let list = v["hooks"]["PostToolUse"].as_array().unwrap();
            assert_eq!(list.last(), Some(&entry), "{new}");
        }
        let created = add_entry(None, "Stop", &group("", "x")).unwrap();
        assert!(created.contains("\"Stop\"") && !created.contains("matcher"));
    }

    #[test]
    fn what_cannot_be_read_or_is_there_already_is_refused() {
        let entry = group("Edit", "fmt");
        for old in [
            "// mine\n{}",
            "{\"a\":1,}",
            "[]",
            "{\"hooks\":[]}",
            "{\"hooks\":{\"Stop\":{}}}",
        ] {
            assert!(add_entry(Some(old), "Stop", &entry).is_err(), "{old}");
        }
        let once = add_entry(None, "Stop", &entry).unwrap();
        assert!(add_entry(Some(&once), "Stop", &entry).is_err());
    }
}
