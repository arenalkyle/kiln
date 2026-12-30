//! One `claude -p` call that reads a Session's facts and a few excerpts and scores it.
//!
//! Everything here blocks: keep it off the UI thread.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::normal::is_secret_value;
use super::{Facts, Reader, TokenCounts, normal_form};
use crate::accounts::{self, ENV_CLAUDE_DIR, LOGIN_ENV};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::Record;
use crate::review::exec::{kill_pid_tree, resolve_program};
use crate::scripts::looks_secret;
use crate::session::{is_claude, split_command};
use crate::settings::Account;
use crate::settings::Settings;
use crate::usage::subagent_transcripts;

const SYSTEM: &str = include_str!("prompt.md");
/// Most bytes of the whole prompt: under 20,000 tokens at 2.5 bytes to a token.
const PROMPT_BYTES: usize = 50_000;
/// Most output tokens of the answer.
pub const MAX_OUTPUT_TOKENS: u64 = 600;
const MAX_EXCERPTS: usize = 12;
const EXCERPT_CHARS: usize = 400;
/// Most entries of each list of facts that are sent.
const LIST: usize = 40;
/// Longest sentence kept of an answer, and longest answer that is looked at.
const SENTENCE_CHARS: usize = 300;
const ANSWER_CHARS: usize = 3_000;
const MAX_FINDINGS: usize = 3;
const TIMEOUT: Duration = Duration::from_secs(120);

/// What a finding proposes to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Script,
    Skill,
    Hook,
    Rule,
    Model,
    Tool,
    Workflow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: Kind,
    /// One of the facts.
    pub pattern: String,
    pub action: String,
    /// Keys added later, such as what became of the finding.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// An answer that fits the form.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// 0.0 to 5.0, one decimal.
    pub difficulty: f64,
    /// What the usage went on.
    pub usage: String,
    pub findings: Vec<Finding>,
}

/// What one call cost, and its answer unless that was thrown away.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub answer: Option<Answer>,
    pub tokens: TokenCounts,
    pub cost_micros: u64,
}

/// A short piece of a transcript around a failed or an expensive call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Excerpt {
    why: &'static str,
    tool: String,
    input: String,
    output: String,
}

/// The facts of one Session and the places worth a look.
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub facts: Facts,
    pub excerpts: Vec<Excerpt>,
}

struct Place {
    size: usize,
    failed: bool,
    excerpt: Excerpt,
}

/// `text` without lines and words that look like secrets and without absolute paths.
pub fn scrub(text: &str) -> String {
    let text = strip_ansi(text);
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.to_ascii_lowercase().contains("-----begin") {
            out.push("<secret>".into());
            break;
        }
        if looks_secret(line) {
            out.push("<secret line>".into());
            continue;
        }
        out.push(scrub_words(line));
    }
    out.join("\n")
}

/// `text` without words that look like secrets or absolute paths. For the model's sentences,
/// which speak of tokens too often to drop every line that names one.
fn scrub_words(text: &str) -> String {
    let text = strip_ansi(text);
    if assigns_password(&text) {
        return "<secret line>".into();
    }
    scrub_paths(&text)
        .split_whitespace()
        .map(scrub_word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text` with every control character, line ends and escapes included, made a space. For the
/// model's words, before they are stored or printed.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `text` without terminal escape sequences, real ones or written out (`\x1b[0m`). A space takes
/// the place of one that stood between a word and a path.
fn strip_ansi(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(first) = rest.chars().next() {
        let Some(len) = escape_len(rest) else {
            out.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        };
        rest = &rest[len..];
        let drive = rest
            .as_bytes()
            .get(1..3)
            .is_some_and(|b| b[0] == b':' && b"/\\".contains(&b[1]));
        if out.ends_with(char::is_alphanumeric) && (rest.starts_with(['/', '\\', '~']) || drive) {
            out.push(' ');
        }
    }
    out
}

/// The length of the escape sequence that `s` starts with.
fn escape_len(s: &str) -> Option<usize> {
    let intro = if s.starts_with('\x1b') {
        1
    } else {
        ["\\x1b", "\\x1B", "\\u001b", "\\u001B", "\\033", "\\e"]
            .iter()
            .find(|i| s.starts_with(**i) && s[i.len()..].starts_with(['[', ']']))?
            .len()
    };
    let b = s.as_bytes();
    let skip = |mut at: usize, from: u8, to: u8| {
        while b.get(at).is_some_and(|c| (from..=to).contains(c)) {
            at += 1;
        }
        at
    };
    let end = match b.get(intro) {
        Some(b'[') => skip(skip(intro + 1, 0x30, 0x3f), 0x20, 0x2f),
        // A title or a link: to its bell or `ESC \`, within the line.
        Some(b']') => {
            let mut at = intro + 1;
            while at < b.len() && !matches!(b[at], 0x07 | 0x1b | b'\n') {
                at += 1;
            }
            return Some(match b.get(at..) {
                Some([0x07, ..]) => at + 1,
                Some([0x1b, b'\\', ..]) => at + 2,
                _ => at,
            });
        }
        _ => skip(intro, 0x20, 0x2f),
    };
    let last = b.get(end).is_some_and(|c| (0x30..=0x7e).contains(c));
    Some(end + usize::from(last))
}

/// Whether `text` gives a value to a name of a password: one with `pwd` or `pass` in it
/// (`DB_PWD=x`, `SMTP_PASS: x`, `["passphrase"] = x`).
fn assigns_password(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    ["pwd", "pass"].iter().any(|key| {
        low.match_indices(key).any(|(at, _)| {
            let (head, tail) = (&low[..at], &low[at + key.len()..]);
            let end = tail
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(tail.len());
            let (suffix, after) = tail.split_at(end);
            // Not `passed`, `passing` or `bypass`.
            if *key == "pass" {
                let named = suffix.is_empty()
                    || suffix.starts_with(|c: char| c == '_' || c.is_ascii_digit())
                    || ["phrase", "wd", "word", "wrd", "code", "key"]
                        .iter()
                        .any(|s| suffix.starts_with(s));
                let other = ["by", "com", "sur", "over", "under", "tres"]
                    .iter()
                    .any(|w| head.ends_with(w));
                if !named || other {
                    return false;
                }
            }
            let after = after.trim_start_matches(|c: char| {
                c.is_whitespace()
                    || "\"'`\\])}*+\u{2018}\u{2019}\u{201c}\u{201d}\u{ab}\u{bb}".contains(c)
            });
            let Some(value) = after.strip_prefix(['=', ':']) else {
                return false;
            };
            // A bare `pass:` inside a sentence is English: "the tests pass: all of them".
            let prose = *key == "pass"
                && suffix.is_empty()
                && after.starts_with(':')
                && !in_a_name(head)
                && !starts_a_field(head);
            !prose && !after.starts_with("::") && !value.trim().is_empty()
        })
    })
}

/// Whether `head` ends inside a longer name, such as `db_` or `db-`.
fn in_a_name(head: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    head.ends_with(word) || head.strip_suffix('-').is_some_and(|h| h.ends_with(word))
}

/// Whether what follows `head` is at the start of a line or of a field.
fn starts_a_field(head: &str) -> bool {
    let before = head.trim_end_matches(|c: char| {
        c.is_whitespace() || "\"'`\\-*[|>#\u{2018}\u{201c}".contains(c)
    });
    before.is_empty() || before.ends_with(['{', ',', '(', ';'])
}

/// `text` with every absolute path, wherever in a word it starts, made `<path>`.
fn scrub_paths(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut kept, mut at) = (String::new(), 0, 0);
    while at < bytes.len() {
        if path_starts(text, at) {
            out.push_str(&text[kept..at]);
            out.push_str("<path>");
            at = path_end(text, at);
            kept = at;
        } else {
            at += 1;
        }
    }
    out.push_str(&text[kept..]);
    out
}

/// Whether an absolute path starts at byte `at`: a drive, a share, `~`, `~name` or a root.
fn path_starts(text: &str, at: usize) -> bool {
    let s = text.as_bytes();
    let get = |i: usize| s.get(i).copied().unwrap_or(b' ');
    let prev = at.checked_sub(1).map(|i| s[i]);
    let before = text.get(..at).and_then(|t| t.chars().next_back());
    let escaped = escape_before(s, at);
    let edge = escaped || !before.is_some_and(char::is_alphanumeric);
    // A drive, `~` or a home folder is one even right after a letter of another script.
    let ascii_edge = escaped || !prev.is_some_and(|p| p.is_ascii_alphanumeric());
    let separator = |c: u8| c == b'/' || c == b'\\';
    match s[at] {
        c if c.is_ascii_alphabetic() => ascii_edge && get(at + 1) == b':' && separator(get(at + 2)),
        b'~' => {
            let name = |c: u8| c.is_ascii_alphanumeric() || c >= 0x80 || b"_-.".contains(&c);
            let mut end = at + 1;
            if get(end).is_ascii_alphabetic() || get(end) == b'_' || get(end) >= 0x80 {
                while name(get(end)) {
                    end += 1;
                }
            }
            ascii_edge && separator(get(end))
        }
        b'\\' => {
            let share = (escaped
                || before.is_none_or(|c| !c.is_ascii() || " \t\n\"'`=(:[{<,*|>".contains(c)))
                && get(at + 1) == b'\\'
                && (get(at + 2).is_ascii_alphanumeric() || get(at + 2) == b'?');
            share || (ascii_edge && !matches!(prev, Some(b'.' | b'\\')) && home_root(s, at))
        }
        b'/' => {
            if home_root(s, at)
                && ((ascii_edge && !matches!(prev, Some(b'.' | b'/'))) || in_app_url(&text[..at]))
            {
                return true;
            }
            // A short flag such as `-I/usr/include`.
            let flag = at >= 2
                && s[at - 1].is_ascii_alphabetic()
                && s[at - 2] == b'-'
                && (at == 2 || s[at - 3].is_ascii_whitespace());
            let open = edge && prev.is_none_or(|p| !b"._-~/*+)}]$%".contains(&p));
            if !(flag || open) {
                return false;
            }
            let run = s[at..].iter().take_while(|c| **c == b'/').count();
            let file = s[..at].to_ascii_lowercase().ends_with(b"file:");
            if prev == Some(b':') && run == 2 && !file {
                return false;
            }
            let mut rest = s[at + run..]
                .split(|c| c.is_ascii_whitespace() || b"\"'`".contains(c))
                .next()
                .unwrap_or_default()
                .split(|c| *c == b'/');
            let named = rest.next().is_some_and(|first| !first.is_empty());
            named && (rest.next().is_some() || prev == Some(b'=') || file)
        }
        _ => false,
    }
}

/// Whether a written-out `\n`, `\t`, `\r` or `\uXXXX` ends right before byte `at`.
fn escape_before(s: &[u8], at: usize) -> bool {
    matches!(s[..at], [.., b'\\', b'n' | b't' | b'r'])
        || matches!(s[..at], [.., b'\\', b'u', a, b, c, d]
            if [a, b, c, d].iter().all(u8::is_ascii_hexdigit))
}

/// Whether the separator at `at` starts `/home/name` or `/Users/name`.
fn home_root(s: &[u8], at: usize) -> bool {
    let sep = s[at];
    let roots: &[&[u8]] = if sep == b'/' {
        &[b"home", b"Users"]
    } else {
        &[b"Users"]
    };
    roots.iter().any(|root| {
        s[at + 1..]
            .strip_prefix(*root)
            .and_then(|rest| rest.strip_prefix(&[sep]))
            .and_then(|rest| rest.first())
            .is_some_and(|c| !c.is_ascii_whitespace() && *c != sep && *c != b'*')
    })
}

/// Whether `head` ends inside a URL of an app (`vscode://file`), whose path is one of this PC.
fn in_app_url(head: &str) -> bool {
    let word = head
        .rsplit(|c: char| c.is_whitespace() || "\"'`".contains(c))
        .next()
        .unwrap_or_default();
    let Some((scheme, _)) = word.split_once("://") else {
        return false;
    };
    let scheme = scheme
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '+' || c == '-'))
        .next()
        .unwrap_or_default();
    !["", "http", "https", "ws", "wss"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web))
}

/// Where the path that starts at `start` ends. A quoted one ends at its quote. Any other may
/// hold spaces, so it runs to the end of the line, to a mark no file name has, or to a space
/// after a file name with an extension when no more of a path follows.
fn path_end(text: &str, start: usize) -> usize {
    let s = text.as_bytes();
    let line = s[start..]
        .iter()
        .position(|c| *c == b'\n')
        .map_or(s.len(), |n| start + n);
    let quote = start
        .checked_sub(1)
        .map(|i| s[i])
        .filter(|c| b"\"'`".contains(c));
    if let Some(quote) = quote
        && let Some(end) = (start..line)
            .find(|&i| s[i] == quote && !s.get(i + 1).is_some_and(u8::is_ascii_alphanumeric))
    {
        return end;
    }
    let trimmed = |end: usize| start + s[start..end].trim_ascii_end().len();
    for i in start + 1..line {
        let next = s.get(i + 1).copied();
        match s[i] {
            b'"' | b'`' | b'<' | b'>' | b'|' | b';' => return trimmed(i),
            b'&' if next == Some(b'&') => return trimmed(i),
            // Not the colon of a drive.
            b':' if i > start + 1 && !matches!(next, Some(b'/' | b'\\')) => return i,
            b' ' | b'\t' if names_file(&s[start..i]) && !path_goes_on(text, i, line) => return i,
            _ => {}
        }
    }
    trimmed(line)
}

/// Whether the last part of `path` is a name with an extension.
fn names_file(path: &[u8]) -> bool {
    let name = path
        .rsplit(|c| matches!(c, b'/' | b'\\' | b' '))
        .next()
        .unwrap_or_default();
    let end = name
        .iter()
        .rposition(|c| !b"),]}.'".contains(c))
        .map_or(0, |n| n + 1);
    let mut parts = name[..end].rsplitn(2, |c| *c == b'.');
    let ext = parts.next().unwrap_or_default();
    parts.next().is_some_and(|stem| !stem.is_empty())
        && (1..=5).contains(&ext.len())
        && ext.iter().all(u8::is_ascii_alphanumeric)
}

/// Whether the word after the space at `space` is the rest of a path: it has a separator and
/// starts no path of its own.
fn path_goes_on(text: &str, space: usize, line: usize) -> bool {
    let s = text.as_bytes();
    let Some(from) = (space..line).find(|&i| !s[i].is_ascii_whitespace()) else {
        return false;
    };
    let end = (from..line)
        .find(|&i| s[i].is_ascii_whitespace())
        .unwrap_or(line);
    s[from..end].iter().any(|c| matches!(c, b'/' | b'\\'))
        && !(from..end).any(|i| path_starts(text, i))
}

fn scrub_word(word: &str) -> &str {
    let bare = word.trim_matches(|c: char| "\"'`()[]{},;:<>".contains(c));
    let long_mix = bare
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '+' || c == '='))
        .any(|p| {
            p.len() >= 20
                && p.bytes().any(|b| b.is_ascii_digit())
                && p.bytes().any(|b| b.is_ascii_alphabetic())
        });
    // A key cut up by `/`: long, and of both cases and digits. A file name is not one.
    let slashed = !names_file(bare.as_bytes())
        && bare
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '=' | '/')))
            .any(|p| {
                p.len() >= 20
                    && p.contains('/')
                    && p.bytes().any(|b| b.is_ascii_digit())
                    && p.bytes().any(|b| b.is_ascii_uppercase())
                    && p.bytes().any(|b| b.is_ascii_lowercase())
            });
    if is_secret_value(bare) || long_mix || slashed || (bare.contains("://") && bare.contains('@'))
    {
        return "<secret>";
    }
    word
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Keeps the calls of a transcript line by ID and turns their results into places.
fn places_of(line: &[u8], calls: &mut HashMap<String, (String, String)>, out: &mut Vec<Place>) {
    let Ok(v) = serde_json::from_slice::<Value>(line) else {
        return;
    };
    let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else {
        return;
    };
    for block in blocks {
        let str_of = |key: &str| block.get(key).and_then(Value::as_str);
        match str_of("type") {
            Some("tool_use") => {
                let (Some(id), Some(name)) = (str_of("id"), str_of("name")) else {
                    continue;
                };
                let input = block.get("input");
                let of = |key: &str| input.and_then(|i| i.get(key)).and_then(Value::as_str);
                let what = match (of("command"), of("file_path")) {
                    (Some(command), _) => normal_form(command, name == "PowerShell"),
                    (None, Some(file)) => scrub(file.rsplit(['/', '\\']).next().unwrap_or("")),
                    (None, None) => String::new(),
                };
                calls.insert(id.to_owned(), (name.to_owned(), what));
            }
            Some("tool_result") => {
                let Some((tool, input)) = str_of("tool_use_id").and_then(|id| calls.remove(id))
                else {
                    continue;
                };
                let text = block.get("content").map(text_of).unwrap_or_default();
                let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
                out.push(Place {
                    size: text.len(),
                    failed,
                    excerpt: Excerpt {
                        why: if failed { "failed" } else { "large output" },
                        tool,
                        input,
                        output: clip(&scrub(&clip(&text, 4 * EXCERPT_CHARS)), EXCERPT_CHARS),
                    },
                });
            }
            _ => {}
        }
    }
}

/// Half for the failed places, the rest for the largest outputs.
fn pick(mut places: Vec<Place>) -> Vec<Excerpt> {
    places.sort_by_key(|p| std::cmp::Reverse(p.size));
    let (failed, others): (Vec<_>, Vec<_>) = places.into_iter().partition(|p| p.failed);
    let failures = failed.len().min(MAX_EXCERPTS / 2);
    failed
        .into_iter()
        .take(failures)
        .chain(others.into_iter().take(MAX_EXCERPTS - failures))
        .map(|p| p.excerpt)
        .collect()
}

fn time_of(line: &[u8]) -> Option<OffsetDateTime> {
    const KEY: &[u8] = b"\"timestamp\":\"";
    let at = line.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let rest = &line[at..];
    let end = rest.iter().position(|b| *b == b'"')?;
    OffsetDateTime::parse(std::str::from_utf8(&rest[..end]).ok()?, &Rfc3339).ok()
}

/// The part of a shared conversation that is one Session's: from its start to the next one's.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub from: OffsetDateTime,
    pub to: Option<OffsetDateTime>,
}

impl Window {
    fn holds(&self, time: OffsetDateTime) -> bool {
        time >= self.from && self.to.is_none_or(|to| time < to)
    }
}

/// Reads a Session's transcripts, sub-agents included, once. A transcript with a window is cut
/// to it. `None` when no main transcript could be read.
pub fn gather(
    transcripts: &BTreeSet<String>,
    windows: &HashMap<String, Window>,
    log: &[Record],
) -> Option<Input> {
    let mut reader = Reader::default();
    let mut places = Vec::new();
    let mut calls = HashMap::new();
    let mut read_any = false;
    for transcript in transcripts {
        let window = windows.get(transcript).copied();
        let main = PathBuf::from(transcript);
        let subagents = subagent_transcripts(&main).into_iter().map(|p| {
            let name = p.file_stem().unwrap_or_default().to_string_lossy();
            (Some(name.into_owned()), p)
        });
        for (agent, path) in std::iter::once((None, main.clone())).chain(subagents) {
            let Ok(file) = File::open(&path) else {
                continue;
            };
            read_any |= agent.is_none();
            let mut file = BufReader::new(file);
            let mut line = Vec::new();
            while file.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                if window.is_none_or(|w| time_of(&line).is_none_or(|t| w.holds(t))) {
                    reader.transcript(agent.as_deref(), &line);
                    places_of(&line, &mut calls, &mut places);
                }
                line.clear();
            }
        }
    }
    if !read_any {
        return None;
    }
    reader.events(log);
    Some(Input {
        facts: reader.facts(),
        excerpts: pick(places),
    })
}

/// The facts as they are sent, each list cut to `n`.
fn shown(facts: &Facts, n: usize) -> Value {
    let mut f = facts.clone();
    let mut failed: Vec<_> = f
        .commands
        .iter()
        .filter(|c| c.failed > 0)
        .cloned()
        .collect();
    failed.sort_by_key(|c| std::cmp::Reverse(c.failed));
    f.commands.truncate(n);
    for c in failed.into_iter().take(n / 2) {
        if !f.commands.iter().any(|k| k.form == c.form) {
            f.commands.push(c);
        }
    }
    f.usage.truncate(n);
    f.repeats.truncate(n);
    f.repairs.truncate(n);
    f.reads.truncate(n);
    f.rewrites.truncate(n);
    f.sequences.truncate(n);
    f.subagents.truncate(n);
    f.asked = f.asked.into_iter().take(n).collect();
    f.refused = f.refused.into_iter().take(n).collect();
    let mut v = serde_json::to_value(&f).unwrap_or_default();
    if let Some(sequences) = v.get_mut("sequences").and_then(Value::as_array_mut) {
        for (value, s) in sequences.iter_mut().zip(&f.sequences) {
            *value = json!({"pattern": s.commands.join(" ; "), "count": s.count});
        }
    }
    v
}

/// The strings a finding may rest on: those of the facts that were sent.
fn patterns(sent: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let fields = [
        ("commands", &["form"][..]),
        ("repeats", &["form"]),
        ("repairs", &["failed", "fixed"]),
        ("reads", &["file"]),
        ("rewrites", &["file"]),
        ("sequences", &["pattern"]),
        ("usage", &["model"]),
        ("subagents", &["kind", "model"]),
    ];
    for (list, keys) in fields {
        for item in sent[list].as_array().into_iter().flatten() {
            out.extend(
                keys.iter()
                    .filter_map(|k| item[*k].as_str())
                    .map(str::to_owned),
            );
        }
    }
    for map in ["asked", "refused"] {
        out.extend(
            sent[map]
                .as_object()
                .into_iter()
                .flat_map(|m| m.keys().cloned()),
        );
    }
    let nonzero = [
        ("context", &sent["context"]["highest"]),
        ("thinking", &sent["output"]["thinking"]),
        ("expired_caches", &sent["expired_caches"]["count"]),
        ("corrections", &sent["corrections"]),
    ];
    for (name, value) in nonzero {
        if value.as_u64().is_some_and(|n| n > 0) {
            out.insert(name.to_owned());
        }
    }
    out
}

/// The message for the model and the patterns its findings may name. With the system prompt it
/// stays within [`PROMPT_BYTES`].
pub fn prompt(input: &Input) -> (String, BTreeSet<String>) {
    let room = PROMPT_BYTES - SYSTEM.len();
    let mut n = LIST;
    let mut excerpts = input.excerpts.len().min(MAX_EXCERPTS);
    loop {
        let sent = shown(&input.facts, n);
        let message = json!({"facts": sent, "excerpts": &input.excerpts[..excerpts]}).to_string();
        if message.len() <= room {
            return (message, patterns(&sent));
        }
        if n > 5 {
            n /= 2;
        } else if excerpts > 0 {
            excerpts /= 2;
        } else if n > 0 {
            n /= 2;
        } else {
            let mut end = room;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            return (message[..end].to_owned(), patterns(&sent));
        }
    }
}

/// The answer in `text`, or `None` when it does not fit the form. A code fence around the
/// object is allowed.
pub fn parse(text: &str, patterns: &BTreeSet<String>) -> Option<Answer> {
    #[derive(Deserialize)]
    struct Form {
        difficulty: f64,
        usage: String,
        findings: Vec<Finding>,
    }
    if text.chars().count() > ANSWER_CHARS {
        return None;
    }
    let mut body = text.trim();
    if let Some(inner) = body.strip_prefix("```") {
        body = inner
            .strip_prefix("json")
            .unwrap_or(inner)
            .strip_suffix("```")?;
    }
    let form: Form = serde_json::from_str(body.trim()).ok()?;
    let tenths = form.difficulty * 10.0;
    let sentence = |s: &str| !s.trim().is_empty() && s.chars().count() <= SENTENCE_CHARS;
    let fits = (0.0..=5.0).contains(&form.difficulty)
        && (tenths - tenths.round()).abs() < 1e-6
        && sentence(&form.usage)
        && form.findings.len() <= MAX_FINDINGS
        && form
            .findings
            .iter()
            .all(|f| patterns.contains(&f.pattern) && sentence(&f.action));
    fits.then(|| Answer {
        difficulty: tenths.round() / 10.0,
        // Escape sequences go before `plain` breaks them up.
        usage: scrub_words(&plain(&strip_ansi(&form.usage))),
        findings: form
            .findings
            .into_iter()
            .map(|f| Finding {
                action: scrub_words(&plain(&strip_ansi(&f.action))),
                extra: serde_json::Map::new(),
                ..f
            })
            .collect(),
    })
}

fn fail(message: impl Into<String>) -> Error {
    Error::Session(format!("retro: {}", message.into()))
}

/// The agent's program when that is Claude, else `claude`.
fn program(settings: &Settings) -> String {
    split_command(&settings.agent_command)
        .into_iter()
        .next()
        .filter(|p| is_claude(p))
        .unwrap_or_else(|| "claude".to_owned())
}

/// The further account a Session ran in; `None` for the first. One that is no longer in
/// Settings is an error: its excerpts go to no other account.
pub(super) fn further_account<'a>(
    settings: &'a Settings,
    id: Option<&str>,
) -> Result<Option<&'a Account>> {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    settings
        .accounts
        .iter()
        .find(|a| a.id == id)
        .map(Some)
        .ok_or_else(|| Error::Session(format!("no Claude account {id:?} in Settings")))
}

/// Points `cmd` at the login of `account`. `inherited` is the `CLAUDE_CONFIG_DIR` Kiln runs
/// with: inside a further account's Session it names that account, which is not the first.
pub(super) fn account_env(
    cmd: &mut Command,
    settings: &Settings,
    dirs: &Dirs,
    account: Option<&str>,
    inherited: Option<&Path>,
) -> Result<()> {
    let account = accounts::serving(settings, account)?;
    let further = further_account(settings, account.as_deref())?;
    let foreign = inherited.is_some_and(|dir| {
        dir.starts_with(dirs.data_dir().join("accounts"))
            || settings
                .accounts
                .iter()
                .any(|a| accounts::folder(dirs, a).is_ok_and(|f| f == dir))
    });
    if further.is_some() || foreign {
        for name in LOGIN_ENV {
            cmd.env_remove(name);
        }
    }
    if let Some(account) = further {
        cmd.env(ENV_CLAUDE_DIR, accounts::folder(dirs, account)?);
    } else if foreign {
        cmd.env_remove(ENV_CLAUDE_DIR);
    }
    Ok(())
}

/// Asks the `retro` model about `input`, on the account `account` (an id of Settings; `None` is
/// the first). The call has no tools, no MCP servers, no settings, no project files and saves
/// nothing. It thinks as little as it can: thinking counts against the output limit. An error means that no answer was paid for.
pub fn ask(
    settings: &Settings,
    dirs: &Dirs,
    account: Option<&str>,
    input: &Input,
) -> Result<Reply> {
    let (message, patterns) = prompt(input);
    let (out, status) = claude(settings, dirs, account, SYSTEM, &message)?;
    reply(&out, &patterns).ok_or_else(|| fail(format!("claude gave no answer ({status})")))
}

/// What a drafting call cost, and its text unless the call failed or said too much.
pub(super) struct Draft {
    pub text: Option<String>,
    pub tokens: TokenCounts,
    pub cost_micros: u64,
}

/// Asks the `retro` model for free text, under the same limits as [`ask`].
pub(super) fn draft(
    settings: &Settings,
    dirs: &Dirs,
    account: Option<&str>,
    system: &str,
    message: &str,
) -> Result<Draft> {
    let (out, status) = claude(settings, dirs, account, system, message)?;
    paid(&out)
        .map(|(v, tokens, cost_micros, good)| Draft {
            text: v["result"].as_str().filter(|_| good).map(str::to_owned),
            tokens,
            cost_micros,
        })
        .ok_or_else(|| fail(format!("claude gave no answer ({status})")))
}

/// One call in an empty folder of its own. Returns what it printed.
fn claude(
    settings: &Settings,
    dirs: &Dirs,
    account: Option<&str>,
    system: &str,
    message: &str,
) -> Result<(String, ExitStatus)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = dirs.data_dir().join("retro-call").join(format!(
        "{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).map_err(|e| Error::io("create", &dir, e))?;
    let outcome = call(settings, dirs, account, system, message, &dir);
    let _ = fs::remove_dir_all(&dir);
    outcome
}

fn call(
    settings: &Settings,
    dirs: &Dirs,
    account: Option<&str>,
    system_text: &str,
    message: &str,
    dir: &Path,
) -> Result<(String, ExitStatus)> {
    let [system, stdin, stdout] = ["system.md", "message.json", "stdout.json"].map(|n| dir.join(n));
    let write =
        |path: &Path, text: &str| fs::write(path, text).map_err(|e| Error::io("write", path, e));
    write(&system, system_text)?;
    write(&stdin, message)?;
    let mut cmd = Command::new(resolve_program(&program(settings)));
    cmd.args(["-p", "--model", &settings.models.retro])
        .args([
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ])
        .args(["--disable-slash-commands", "--no-session-persistence"])
        .args(["--effort", "low"])
        .args(["--output-format", "json", "--system-prompt-file"])
        .arg(&system)
        .current_dir(dir)
        .env(
            "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
            MAX_OUTPUT_TOKENS.to_string(),
        )
        .env("MAX_THINKING_TOKENS", "0")
        .env("CLAUDE_CODE_DISABLE_THINKING", "1")
        .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1")
        .stdin(File::open(&stdin).map_err(|e| Error::io("open", &stdin, e))?)
        .stdout(File::create(&stdout).map_err(|e| Error::io("create", &stdout, e))?)
        .stderr(Stdio::null());
    for var in ["KILN_SESSION", "KILN_TICKET", "KILN_WORKSPACE"] {
        cmd.env_remove(var);
    }
    let inherited = std::env::var_os(ENV_CLAUDE_DIR).map(PathBuf::from);
    account_env(&mut cmd, settings, dirs, account, inherited.as_deref())?;
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let mut child = cmd
        .spawn()
        .map_err(|e| fail(format!("cannot start claude: {e}")))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                kill_pid_tree(child.id());
                let _ = child.wait();
                return Err(fail("claude took too long"));
            }
        }
    };
    Ok((fs::read_to_string(&stdout).unwrap_or_default(), status))
}

/// What `--output-format json` printed: the answer, its tokens and cost, and whether it may be
/// used. `None` when nothing was paid for.
fn paid(out: &str) -> Option<(Value, TokenCounts, u64, bool)> {
    let v: Value = serde_json::from_str(out.trim()).ok()?;
    let count = |key: &str| v["usage"][key].as_u64().unwrap_or(0);
    let tokens = TokenCounts {
        input: count("input_tokens"),
        cache_write: count("cache_creation_input_tokens"),
        cache_read: count("cache_read_input_tokens"),
        output: count("output_tokens"),
    };
    if tokens.output == 0 {
        return None;
    }
    let cost = v["total_cost_usd"].as_f64().unwrap_or(0.0);
    let good = v["is_error"].as_bool() != Some(true) && tokens.output <= MAX_OUTPUT_TOKENS;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let cost_micros = (cost * 1e6).round().max(0.0) as u64;
    Some((v, tokens, cost_micros, good))
}

fn reply(out: &str, patterns: &BTreeSet<String>) -> Option<Reply> {
    let (v, tokens, cost_micros, good) = paid(out)?;
    Some(Reply {
        answer: v["result"]
            .as_str()
            .filter(|_| good)
            .and_then(|t| parse(t, patterns)),
        tokens,
        cost_micros,
    })
}
