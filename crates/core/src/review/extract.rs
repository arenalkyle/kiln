//! Getting the findings JSON out of what a reviewer printed. Sources, best first: the output
//! file the CLI wrote (Codex `--output-last-message`), the final message in a JSONL event stream
//! (Codex `--json`), the last balanced `{...}` in stdout (Copilot `-s`, or anything else).

use serde_json::Value;

use super::schema::{Findings, validate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    OutputFile,
    Jsonl,
    Stdout,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OutputFile => "output_file",
            Self::Jsonl => "jsonl",
            Self::Stdout => "stdout",
        }
    }
}

/// Why nothing usable was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoFindings {
    pub reason: String,
}

/// Removes ANSI escape sequences (CSI and OSC) from terminal text.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for n in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&n) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                while let Some(n) = chars.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

/// Every top-level balanced `{...}` in `text` that parses as JSON, in order. String contents
/// (with escapes) do not count towards balancing.
///
/// At `if let Ok(v) = …`: `{` and `}` are ASCII, so these are char boundaries.
pub fn json_objects(text: &str) -> Vec<Value> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        let (mut depth, mut in_str, mut esc) = (0usize, false, false);
        let mut end = None;
        for (j, &b) in bytes.iter().enumerate().skip(i) {
            if in_str {
                if esc {
                    esc = false;
                } else if b == b'\\' {
                    esc = true;
                } else if b == b'"' {
                    in_str = false;
                }
                continue;
            }
            match b {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(j);
                        break;
                    }
                }
                _ => {}
            }
        }
        match end {
            Some(j) => {
                if let Ok(v) = serde_json::from_str::<Value>(&text[i..=j]) {
                    out.push(v);
                }
                i = j + 1;
            }
            None => i += 1,
        }
    }
    out
}

/// The first of `candidates` (last one first) that is valid findings; else the last error.
fn first_valid(objects: &[Value]) -> Result<Findings, String> {
    let mut last_err = "no JSON object found".to_owned();
    for v in objects.iter().rev() {
        match validate(v) {
            Ok(f) => return Ok(f),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn from_text(text: &str) -> Result<Findings, String> {
    first_valid(&json_objects(text))
}

/// Strings in one JSONL event that may hold the reviewer's final message.
///
/// At `push(&mut out, event.pointer("/item/text"));`: Codex:
/// {"type":"item.completed","item":{"type":"agent_message","text":"..."}}
///
/// At `push(&mut out, event.pointer("/data/content"));`: Copilot-style and generic shapes.
fn message_texts(event: &Value) -> Vec<String> {
    fn push(out: &mut Vec<String>, v: Option<&Value>) {
        match v {
            Some(Value::String(s)) => out.push(s.clone()),
            Some(Value::Array(a)) => {
                let joined: String = a
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("");
                if !joined.is_empty() {
                    out.push(joined);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    push(&mut out, event.pointer("/item/text"));
    push(&mut out, event.pointer("/data/content"));
    push(&mut out, event.pointer("/message/content"));
    for key in ["content", "text", "result", "message", "final"] {
        push(&mut out, event.get(key));
    }
    out
}

fn from_jsonl(stdout: &str) -> Result<Findings, String> {
    let mut last_err = "no event carried a message".to_owned();
    let events: Vec<Value> = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .filter(Value::is_object)
        .collect();
    for ev in events.iter().rev() {
        for text in message_texts(ev) {
            match from_text(&text) {
                Ok(f) => return Ok(f),
                Err(e) => last_err = e,
            }
        }
    }
    Err(last_err)
}

/// Findings from a run: the output file when there is one, else the JSONL stream, else the last
/// object in stdout. Returns where they came from.
pub fn extract(output_file: Option<&str>, stdout: &str) -> Result<(Findings, Source), NoFindings> {
    let stdout = strip_ansi(stdout);
    let mut reasons = Vec::new();
    if let Some(text) = output_file.filter(|t| !t.trim().is_empty()) {
        match from_text(text) {
            Ok(f) => return Ok((f, Source::OutputFile)),
            Err(e) => reasons.push(format!("output file: {e}")),
        }
    }
    match from_jsonl(&stdout) {
        Ok(f) => return Ok((f, Source::Jsonl)),
        Err(e) => reasons.push(format!("event stream: {e}")),
    }
    match from_text(&stdout) {
        Ok(f) => Ok((f, Source::Stdout)),
        Err(e) => {
            reasons.push(format!("stdout: {e}"));
            Err(NoFindings {
                reason: reasons.join("; "),
            })
        }
    }
}

/// The last `max` characters of `text`, for the "raw tail" of a failed review.
pub fn tail(text: &str, max: usize) -> String {
    let text = strip_ansi(text);
    let text = text.trim();
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let skip = count - max;
    let start = text.char_indices().nth(skip).map_or(0, |(i, _)| i);
    format!("…{}", &text[start..])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(n: usize) -> String {
        let findings: Vec<Value> = (0..n)
            .map(|i| {
                json!({"id":format!("f{i}"),"severity":"low","file":"a.rs","line":i + 1,
                "title":format!("Problem {i} with {{braces}}"),"detail":"d \"q\"","suggestion":null})
            })
            .collect();
        json!({"version":1,"summary":"sum","findings":findings}).to_string()
    }

    /// At `let text = format!("Here you …`: Wrapped in a code fence and prose.
    #[test]
    fn the_output_file_wins() {
        let (f, src) = extract(Some(&doc(2)), "garbage").unwrap();
        assert_eq!(src, Source::OutputFile);
        assert_eq!(f.findings.len(), 2);
        let text = format!("Here you go:\n```json\n{}\n```\nbye", doc(1));
        assert_eq!(extract(Some(&text), "").unwrap().1, Source::OutputFile);
    }

    /// At `let (_, src) = extract(Some("not json"), …`: A broken output file falls through to the
    /// stream.
    #[test]
    fn jsonl_final_message_is_used_when_there_is_no_file() {
        let msg = doc(2);
        let lines = [
            json!({"type":"thread.started","thread_id":"t"}).to_string(),
            json!({"type":"item.completed","item":{"id":"i0","type":"reasoning","text":"thinking {x"}})
                .to_string(),
            json!({"type":"item.completed","item":{"id":"i1","type":"agent_message","text":msg}})
                .to_string(),
            json!({"type":"turn.completed","usage":{}}).to_string(),
        ]
        .join("\n");
        let (f, src) = extract(None, &lines).unwrap();
        assert_eq!(src, Source::Jsonl);
        assert_eq!(f.findings.len(), 2);
        let (_, src) = extract(Some("not json"), &lines).unwrap();
        assert_eq!(src, Source::Jsonl);
    }

    #[test]
    fn copilot_style_events_and_content_arrays_work() {
        let line = json!({"type":"assistant.message","data":{"content":doc(1)}}).to_string();
        assert_eq!(extract(None, &line).unwrap().1, Source::Jsonl);
        let line = json!({"message":{"content":[{"type":"text","text":doc(1)}]}}).to_string();
        assert_eq!(extract(None, &line).unwrap().1, Source::Jsonl);
    }

    /// At `let out = format!("{}\n{}\n{{\"version\":1}}", …`: Two documents: the last valid one
    /// wins; an invalid last one is skipped.
    #[test]
    fn stdout_fallback_takes_the_last_valid_object_through_ansi_and_prose() {
        let out = format!(
            "\u{1b}[32mReading files\u{1b}[0m {{\"a\": 1}}\nsome {{ stray\n```json\n{}\n```\nUsage: 3 requests",
            doc(1)
        );
        let (f, src) = extract(None, &out).unwrap();
        assert_eq!(src, Source::Stdout);
        assert_eq!(f.findings[0].id, "f0");
        let out = format!("{}\n{}\n{{\"version\":1}}", doc(1), doc(2));
        assert_eq!(extract(None, &out).unwrap().0.findings.len(), 2);
    }

    #[test]
    fn braces_inside_strings_do_not_break_balancing() {
        let v = json_objects(r#"x {"a":"}{ \" }","b":{"c":1}} y {"z":2}"#);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["b"]["c"], 1);
    }

    #[test]
    fn garbage_empty_and_invalid_documents_are_errors_with_reasons() {
        let e = extract(None, "nothing useful here").unwrap_err();
        assert!(e.reason.contains("stdout"), "{}", e.reason);
        assert!(extract(Some(""), "").is_err());
        let e = extract(
            Some("{\"version\":1,\"summary\":\"s\",\"findings\":[{\"id\":1}]}"),
            "",
        )
        .unwrap_err();
        assert!(e.reason.contains("output file"), "{}", e.reason);
        assert!(extract(None, "{\"unterminated\": ").is_err());
    }

    #[test]
    fn tail_keeps_the_end_and_strips_ansi() {
        assert_eq!(tail("\u{1b}[1mabc\u{1b}[0m", 10), "abc");
        assert_eq!(tail("0123456789", 4), "…6789");
        assert_eq!(tail("éééé", 2), "…éé");
    }
}
