//! `kiln-hook`: Claude Code hook. Never blocks, never fails, always exits 0.
//!
//! Appends one line per invocation to the Session's spool file
//! `<KILN_DATA_DIR>/events/<KILN_SESSION>.jsonl` (format: `docs/FORMATS.md`, "Event log").
//! Outside Kiln (no `KILN_SESSION`/`KILN_DATA_DIR`) it does nothing. Standard library only.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::panic;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Upper bound on how long we wait for stdin.
const READ_BUDGET: Duration = Duration::from_secs(2);
/// Upper bound on bytes read.
const MAX_INPUT: u64 = 4 * 1024 * 1024;
/// Spool line format version.
const VERSION: u32 = 1;

fn read_stdin() -> Vec<u8> {
    let (tx, rx) = mpsc::channel();
    // Detached: if stdin never closes we give up and exit without joining.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin()
            .lock()
            .take(MAX_INPUT)
            .read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx.recv_timeout(READ_BUDGET).unwrap_or_default()
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` for `millis` since the Unix epoch (proleptic Gregorian, UTC).
fn rfc3339_utc(millis: u128) -> String {
    let secs = u64::try_from(millis / 1000).unwrap_or(0);
    let ms = u64::try_from(millis % 1000).unwrap_or(0);
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Days since 1970-01-01 to civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// `text` as a JSON string literal (with quotes).
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Returns `raw` as a single-line JSON object when it looks like one: first non-space char
/// `{`, balanced braces and brackets, closed strings, nothing after the closing `}`. Whitespace
/// outside strings is dropped so the line stays on one line. This is a shape check, not a
/// full JSON validation.
fn compact_object(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let (mut depth, mut in_string, mut escaped, mut closed) = (0usize, false, false, false);
    for c in raw.chars() {
        if closed {
            if c.is_whitespace() {
                continue;
            }
            return None;
        }
        if in_string {
            if u32::from(c) < 0x20 {
                return None;
            }
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            out.push(c);
            continue;
        }
        match c {
            c if c.is_whitespace() => continue,
            '"' => in_string = true,
            '{' | '[' => depth += 1,
            '}' | ']' => {
                depth = depth.checked_sub(1)?;
                closed = depth == 0;
            }
            _ => {}
        }
        if out.is_empty() && c != '{' {
            return None;
        }
        out.push(c);
    }
    (closed && out.ends_with('}')).then_some(out)
}

/// The payload as embedded JSON: the object itself when it looks like one, else a string.
fn payload_json(input: &[u8]) -> String {
    if u64::try_from(input.len()).unwrap_or(u64::MAX) >= MAX_INPUT {
        return format!("{{\"kiln_truncated\":true,\"bytes\":{}}}", input.len());
    }
    let text = String::from_utf8_lossy(input);
    compact_object(&text).unwrap_or_else(|| json_string(&text))
}

fn spool_line(session: &str, millis: u128, input: &[u8]) -> String {
    format!(
        "{{\"v\":{VERSION},\"ts\":\"{}\",\"session\":{},\"payload\":{}}}\n",
        rfc3339_utc(millis),
        json_string(session),
        payload_json(input)
    )
}

/// Session IDs name a file: only ASCII letters, digits, `-` and `_`.
fn valid_session(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn append(dir: &Path, session: &str, line: &str) -> std::io::Result<()> {
    let events = dir.join("events");
    fs::create_dir_all(&events)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(events.join(format!("{session}.jsonl")))?;
    // One write of one whole line: appends from concurrent hooks do not interleave.
    file.write_all(line.as_bytes())
}

fn record(dir: &Path, session: &str, input: &[u8]) {
    if input.is_empty() {
        return;
    }
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let line = spool_line(session, millis, input);
    if append(dir, session, &line).is_err() {
        // Best effort only; the hook never fails.
        let _ = append_error(dir, "could not append to the event log");
    }
}

fn append_error(dir: &Path, message: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("hook-errors.log"))?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    writeln!(file, "{} {message}", rfc3339_utc(millis))
}

fn run() {
    let session = std::env::var("KILN_SESSION").unwrap_or_default();
    let data = std::env::var_os("KILN_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let Some(data) = data.filter(|_| valid_session(&session)) else {
        return;
    };
    let input = read_stdin();
    record(&data, &session, &input);
}

fn main() -> ExitCode {
    panic::set_hook(Box::new(|_| {}));
    let _ = panic::catch_unwind(run);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_rfc3339_utc() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339_utc(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
        assert_eq!(rfc3339_utc(1_709_164_800_000), "2024-02-29T00:00:00.000Z");
        assert_eq!(rfc3339_utc(1_709_251_199_999), "2024-02-29T23:59:59.999Z");
        assert_eq!(rfc3339_utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(rfc3339_utc(4_102_444_800_000), "2100-01-01T00:00:00.000Z");
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(
            json_string("a\"b\\c\n\t\u{1}é"),
            "\"a\\\"b\\\\c\\n\\t\\u0001é\""
        );
    }

    #[test]
    fn objects_are_embedded_compact() {
        assert_eq!(
            compact_object(" {\n \"a\": [1, 2],\n \"b\": \"x y\"\n}\n").as_deref(),
            Some("{\"a\":[1,2],\"b\":\"x y\"}")
        );
        assert_eq!(
            compact_object("{\"s\":\"}\\\"{\"}").as_deref(),
            Some("{\"s\":\"}\\\"{\"}")
        );
    }

    #[test]
    fn non_objects_are_rejected() {
        for bad in [
            "",
            "[1]",
            "hello",
            "{",
            "{\"a\":1",
            "{\"a\":1} trailing",
            "{\"a\":1}}",
            "{\"a\":\"line\nbreak\"}",
            "{\"a\":\"open}",
        ] {
            assert_eq!(compact_object(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn lines_have_the_documented_shape() {
        let line = spool_line("s-1", 0, br#"{"hook_event_name":"Stop"}"#);
        assert_eq!(
            line,
            "{\"v\":1,\"ts\":\"1970-01-01T00:00:00.000Z\",\"session\":\"s-1\",\"payload\":{\"hook_event_name\":\"Stop\"}}\n"
        );
        let garbage = spool_line("s-1", 0, b"not json\n");
        assert!(garbage.ends_with("\"payload\":\"not json\\n\"}\n"));
        assert_eq!(garbage.matches('\n').count(), 1);
    }

    #[test]
    fn oversized_input_becomes_a_marker() {
        let big = vec![b'x'; usize::try_from(MAX_INPUT).unwrap_or(0)];
        assert!(payload_json(&big).starts_with("{\"kiln_truncated\":true"));
    }

    #[test]
    fn session_ids_cannot_escape_the_events_dir() {
        assert!(valid_session("0123abc-DEF_9"));
        for bad in ["", "../x", "a/b", "a\\b", "a.b", "a b"] {
            assert!(!valid_session(bad), "{bad:?}");
        }
    }
}
