//! Script candidates (11.1): long or repeated command paths and multi-hop lookups, found in the
//! event logs of Sessions. Pure and deterministic; nothing here is stored (docs/FORMATS.md,
//! "Script candidates").
//!
//! Command text can hold secrets. A [`Candidate`] carries only a short preview (as long as the
//! one `kiln activity` shows, and none at all for text that looks secret) and [`StepRef`]s that
//! point back into the event log. The full text is read from the log on demand
//! ([`command_at`]) and must not be persisted elsewhere without the user seeing it first.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;
use time::OffsetDateTime;

use crate::activity::COMMAND_CHARS;
use crate::error::Result;
use crate::events::{Entry, HookKind, Record, read_from};

pub mod card;
pub mod skill;

#[cfg(test)]
mod tests;

/// When something counts as a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    /// Runs of a command path in one Session that make it repeated.
    pub repeats: usize,
    /// Sessions running a command path that make it repeated.
    pub sessions: usize,
    /// Longest run of consecutive commands looked at as one path.
    pub max_path: usize,
    /// A single command with fewer words and characters than these is not worth saving.
    pub min_words: usize,
    pub min_chars: usize,
    /// A single command with this many chained or piped parts is long.
    pub long_parts: usize,
    /// A single command of this many characters is long.
    pub long_chars: usize,
    /// Distinct steps and searches that make a chain of lookups multi-hop.
    pub lookup_steps: usize,
    pub lookup_searches: usize,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            repeats: 3,
            sessions: 2,
            max_path: 4,
            min_words: 4,
            min_chars: 40,
            long_parts: 4,
            long_chars: 200,
            lookup_steps: 5,
            lookup_searches: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CandidateKind {
    /// The same command, or run of commands, again and again.
    Repeated,
    /// One command with many parts.
    Long,
    /// A chain of searches and reads to find something.
    Lookup,
}

impl CandidateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Repeated => "repeated",
            Self::Long => "long",
            Self::Lookup => "lookup",
        }
    }
}

/// Where a step is in an event log: the index among the log's valid records. Logs are
/// append-only, so it does not move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRef {
    pub session: String,
    pub record: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateStep {
    pub tool: String,
    /// The command, search pattern or path on one line, cut to [`COMMAND_CHARS`]; `None` when it
    /// looks like it holds a secret.
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub ts: OffsetDateTime,
    /// The calls of this occurrence, in the order they ran.
    pub refs: Vec<StepRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: CandidateKind,
    /// Stable across runs and builds; use it to ask about a candidate only once.
    pub key: String,
    /// The steps of the first occurrence.
    pub steps: Vec<CandidateStep>,
    /// Oldest first.
    pub occurrences: Vec<Occurrence>,
    /// Some step's text looks like it holds a credential. A heuristic: `false` is no promise.
    pub maybe_secret: bool,
}

impl Candidate {
    /// The Sessions it was seen in.
    pub fn sessions(&self) -> BTreeSet<&str> {
        self.occurrences
            .iter()
            .flat_map(|o| o.refs.iter().map(|r| r.session.as_str()))
            .collect()
    }
}

/// One successful tool call of the main agent.
#[derive(Debug, Clone)]
struct Call {
    record: usize,
    ts: OffsetDateTime,
    tool: String,
    text: String,
    /// Identity for grouping.
    key: String,
    command: bool,
    lookup: bool,
    search: bool,
}

/// What one Session did, reduced to what detection needs.
#[derive(Clone, Default)]
pub struct SessionSteps {
    session: String,
    /// Runs of consecutive commands.
    commands: Vec<Vec<Call>>,
    /// Runs of consecutive lookups.
    lookups: Vec<Vec<Call>>,
}

/// The text a tool call was about: its command, search pattern or file.
fn call_text(tool: &str, input: &Value) -> Option<String> {
    let field = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let text = match tool {
        "Bash" | "PowerShell" => field("command")?.trim().to_owned(),
        "Read" => field("file_path")?.replace('\\', "/"),
        "Glob" | "Grep" => match field("path") {
            Some(p) => format!("{} in {}", field("pattern")?, p.replace('\\', "/")),
            None => field("pattern")?.to_owned(),
        },
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// The command of the `PostToolUse` line a [`StepRef`] points at, in full. `records` must be
/// those of the whole log of `at.session`. See the module note on secrets.
pub fn command_at<'a>(records: &'a [Record], at: &StepRef) -> Option<&'a str> {
    match &records.get(at.record)?.entry {
        Entry::Hook(h) => match &h.kind {
            HookKind::PostTool { input, .. } => input.get("command").and_then(Value::as_str),
            _ => None,
        },
        Entry::Kiln(_) => None,
    }
}

/// The tool and full text of the call a [`StepRef`] points at, with CRLF line ends as LF.
/// `records` must be those of the whole log of `at.session`.
fn call_at(records: &[Record], at: &StepRef) -> Option<(String, String)> {
    let Entry::Hook(h) = &records.get(at.record)?.entry else {
        return None;
    };
    let HookKind::PostTool { tool, input, .. } = &h.kind else {
        return None;
    };
    Some((tool.clone(), call_text(tool, input)?.replace("\r\n", "\n")))
}

/// Splits at `&&`, `||`, `|`, `;`, `&` and newlines outside quotes.
///
/// At `escaped = true;`: A line continuation or an escaped character, not a separator.
///
/// At `out.push(&command[start..i]);`: `2>&1` is a redirect.
fn parts(command: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0;
    let mut prev = ' ';
    for (i, c) in command.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if matches!(c, '|' | ';' | '\n') || (c == '&' && prev != '>') {
            out.push(&command[start..i]);
            start = i + c.len_utf8();
        }
        prev = c;
    }
    out.push(&command[start..]);
    out.into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

/// The program a part runs and its first argument, past wrappers and `VAR=value`.
fn program(part: &str) -> (&str, &str) {
    let mut words = part.split_whitespace().peekable();
    while let Some(w) = words.peek() {
        let wrapper = matches!(*w, "rtk" | "proxy" | "sudo" | "time" | "nohup" | "timeout");
        let assignment = w.split_once('=').is_some_and(|(k, _)| {
            !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        });
        let number = w.starts_with(|c: char| c.is_ascii_digit());
        if !(wrapper || assignment || number) {
            break;
        }
        words.next();
    }
    (words.next().unwrap_or(""), words.next().unwrap_or(""))
}

fn is_lookup_part(part: &str) -> bool {
    match program(part) {
        ("git", sub) => matches!(sub, "log" | "show" | "grep" | "ls-files" | "blame"),
        ("sed", flag) => flag == "-n",
        ("find", _) => !part.contains("-exec") && !part.contains("-delete"),
        (p, _) => matches!(
            p,
            "ls" | "cat"
                | "head"
                | "tail"
                | "grep"
                | "rg"
                | "fd"
                | "tree"
                | "wc"
                | "Get-ChildItem"
                | "Get-Content"
                | "Select-String"
        ),
    }
}

/// Parts that are everyday steps or one-off actions, never a path worth saving on their own.
fn is_trivial_part(part: &str) -> bool {
    if is_lookup_part(part) {
        return true;
    }
    match program(part) {
        ("git", sub) => matches!(
            sub,
            "status" | "diff" | "add" | "commit" | "push" | "branch" | "checkout" | "stash"
        ),
        (p, _) => matches!(
            p,
            "" | "cd"
                | "pwd"
                | "echo"
                | "clear"
                | "which"
                | "sleep"
                | "date"
                | "whoami"
                | "true"
                | "kiln"
                | "Set-Location"
                | "Start-Sleep"
                | "Select-Object"
        ),
    }
}

fn is_search(tool: &str, text: &str) -> bool {
    match tool {
        "Grep" | "Glob" => true,
        "Bash" | "PowerShell" => parts(text).iter().any(|p| {
            matches!(
                program(p),
                ("grep" | "rg" | "find" | "fd" | "Select-String", _) | ("git", "grep")
            )
        }),
        _ => false,
    }
}

/// Whether text looks like it holds a credential.
///
/// At `let mut words = low.split(|c: char| …`: Key prefixes, only at the start of a word ("task-1"
/// is not an `sk-` key).
///
/// At `let url_login = low.split_whitespace().any(|w|`: Credentials in a URL, or `curl -u
/// name:password`.
pub fn looks_secret(text: &str) -> bool {
    const MARKS: [&str; 16] = [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "api-key",
        "_key=",
        "authorization",
        "bearer ",
        "credential",
        "private key",
        "--pass",
        "github_pat_",
        "-----begin",
        "cookie:",
    ];
    const PREFIXES: [&str; 7] = ["sk-", "ghp_", "gho_", "ghs_", "xoxb-", "xoxp-", "akia"];
    let low = text.to_ascii_lowercase();
    if MARKS.iter().any(|m| low.contains(m)) {
        return true;
    }
    let mut words = low.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    if words.any(|w| {
        PREFIXES
            .iter()
            .any(|p| w.starts_with(p) && w.len() >= p.len() + 12)
    }) {
        return true;
    }
    let url_login = low.split_whitespace().any(|w| {
        w.split_once("://").is_some_and(|(_, rest)| {
            let authority = rest.split('/').next().unwrap_or("");
            authority
                .split_once('@')
                .is_some_and(|(user, _)| user.contains(':'))
        })
    });
    url_login || (low.contains("curl") && low.contains(" -u "))
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn call_of(record: usize, ts: OffsetDateTime, tool: &str, input: &Value) -> Option<Call> {
    let text = call_text(tool, input)?;
    let command = matches!(tool, "Bash" | "PowerShell");
    let lookup = !command || {
        let all = parts(&text);
        all.iter().any(|p| is_lookup_part(p))
            && all
                .iter()
                .all(|p| is_lookup_part(p) || matches!(program(p).0, "cd" | "echo" | "xargs"))
    };
    Some(Call {
        record,
        ts,
        tool: tool.to_owned(),
        key: format!("{tool}\0{}", flat(&text)),
        search: lookup && is_search(tool, &text),
        text,
        command,
        lookup,
    })
}

fn flush(run: &mut Vec<Call>, into: &mut Vec<Vec<Call>>) {
    if !run.is_empty() {
        into.push(std::mem::take(run));
    }
}

impl SessionSteps {
    /// Reduces the records of one Session's whole log. Only calls that succeeded (`PostToolUse`)
    /// of the main agent count; a prompt ends every run.
    ///
    /// At `flush(&mut commands, &mut out.commands);`: An edit or another kind of work ends both
    /// runs.
    ///
    /// At `commands.push(call);`: A trivial command neither joins nor breaks a path.
    pub fn from_records(session: &str, records: &[Record]) -> Self {
        let mut out = Self {
            session: session.to_owned(),
            ..Self::default()
        };
        let mut commands: Vec<Call> = Vec::new();
        let mut lookups: Vec<Call> = Vec::new();
        for (i, rec) in records.iter().enumerate() {
            let Entry::Hook(h) = &rec.entry else { continue };
            if h.subagent {
                continue;
            }
            match &h.kind {
                HookKind::UserPrompt { .. } => {
                    flush(&mut commands, &mut out.commands);
                    flush(&mut lookups, &mut out.lookups);
                }
                HookKind::PostTool { tool, input, .. } if tool != "TodoWrite" => {
                    let Some(call) = call_of(i, rec.ts, tool, input) else {
                        flush(&mut commands, &mut out.commands);
                        flush(&mut lookups, &mut out.lookups);
                        continue;
                    };
                    if call.lookup {
                        lookups.push(call.clone());
                    } else {
                        flush(&mut lookups, &mut out.lookups);
                    }
                    if !call.command {
                        flush(&mut commands, &mut out.commands);
                    } else if !parts(&call.text).iter().all(|p| is_trivial_part(p)) {
                        commands.push(call);
                    }
                }
                _ => {}
            }
        }
        flush(&mut commands, &mut out.commands);
        flush(&mut lookups, &mut out.lookups);
        out
    }

    /// Reads a Session's whole event log.
    pub fn load(session: &str, log: &Path) -> Result<Self> {
        Ok(Self::from_records(session, &read_from(log, 0)?.records))
    }
}

/// FNV-1a: the same everywhere and in every build.
fn fingerprint(kind: CandidateKind, keys: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in keys.iter().flat_map(|k| k.bytes().chain([0xff])) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{}-{h:016x}", kind.as_str())
}

/// Where something was seen: the Session and the calls.
type Found<'a> = Vec<(&'a str, &'a [Call])>;

fn candidate(kind: CandidateKind, keys: &[&str], found: &Found) -> Candidate {
    let mut seen = found.clone();
    seen.sort_by_key(|(session, calls)| (calls.first().map(|c| (c.ts, c.record)), *session));
    let steps = seen.first().map_or_else(Vec::new, |(_, calls)| {
        calls
            .iter()
            .map(|c| CandidateStep {
                tool: c.tool.clone(),
                preview: (!looks_secret(&c.text))
                    .then(|| flat(&c.text).chars().take(COMMAND_CHARS).collect()),
            })
            .collect()
    });
    Candidate {
        kind,
        key: fingerprint(kind, keys),
        steps,
        maybe_secret: seen
            .iter()
            .any(|(_, calls)| calls.iter().any(|c| looks_secret(&c.text))),
        occurrences: seen
            .iter()
            .map(|(session, calls)| Occurrence {
                ts: calls.first().map_or(OffsetDateTime::UNIX_EPOCH, |c| c.ts),
                refs: calls
                    .iter()
                    .map(|c| StepRef {
                        session: (*session).to_owned(),
                        record: c.record,
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// Whether one command alone is more than something simply typed again.
fn worth_saving(text: &str, t: &Thresholds) -> bool {
    let working = parts(text).iter().filter(|p| !is_trivial_part(p)).count();
    working >= 2
        || text.split_whitespace().count() >= t.min_words
        || text.chars().count() >= t.min_chars
}

/// At `!text.contains("<<")`: A heredoc is mostly data (a commit message, a file body), not a path.
fn is_long(text: &str, t: &Thresholds) -> bool {
    !text.contains("<<")
        && (parts(text).len() >= t.long_parts || text.chars().count() >= t.long_chars)
}

/// At `if len > 1 && …`: `a a` is just `a` again.
///
/// At `let overlaps = …`: Occurrences do not overlap.
///
/// At `let mut all: Vec<(Vec<&str>, Found)> = …`: Longest first: drop a path that only ever ran as
/// part of a longer one.
fn repeated<'a>(sessions: &[&'a SessionSteps], t: &Thresholds) -> Vec<(Vec<&'a str>, Found<'a>)> {
    let mut grams: BTreeMap<Vec<&str>, Found> = BTreeMap::new();
    for s in sessions {
        for run in &s.commands {
            for len in 1..=t.max_path.min(run.len()) {
                for window in run.windows(len) {
                    let keys: Vec<&str> = window.iter().map(|c| c.key.as_str()).collect();
                    if len > 1 && keys.iter().collect::<BTreeSet<_>>().len() < 2 {
                        continue;
                    }
                    let found = grams.entry(keys).or_default();
                    let overlaps = found.last().is_some_and(|(session, prev)| {
                        *session == s.session
                            && prev.last().map(|p| p.record) >= window.first().map(|c| c.record)
                    });
                    if !overlaps {
                        found.push((s.session.as_str(), window));
                    }
                }
            }
        }
    }
    grams.retain(|keys, found| {
        let mut per_session: BTreeMap<&str, usize> = BTreeMap::new();
        for (session, _) in found.iter() {
            *per_session.entry(session).or_default() += 1;
        }
        let often =
            per_session.values().any(|n| *n >= t.repeats) || per_session.len() >= t.sessions;
        often
            && (keys.len() > 1
                || found
                    .first()
                    .and_then(|(_, c)| c.first())
                    .is_some_and(|c| worth_saving(&c.text, t)))
    });
    let mut all: Vec<(Vec<&str>, Found)> = grams.into_iter().collect();
    all.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    let mut kept: Vec<(Vec<&str>, Found)> = Vec::new();
    for (keys, found) in all {
        let covered = found.iter().all(|(session, calls)| {
            kept.iter().any(|(_, longer)| {
                longer.iter().any(|(other, outer)| {
                    other == session
                        && calls
                            .iter()
                            .all(|c| outer.iter().any(|o| o.record == c.record))
                })
            })
        });
        if !covered {
            kept.push((keys, found));
        }
    }
    kept
}

/// The candidates in `sessions` (pass each Session once). Ordered by kind, then most seen.
///
/// At `let mut chains: BTreeMap<Vec<&str>, Found> = …`: The same set of steps is the same lookup,
/// whatever order it was done in.
pub fn detect(sessions: &[SessionSteps], t: &Thresholds) -> Vec<Candidate> {
    let mut ordered: Vec<&SessionSteps> = sessions.iter().collect();
    ordered.sort_by(|a, b| a.session.cmp(&b.session));

    let mut out = Vec::new();
    let mut in_repeated: BTreeSet<&str> = BTreeSet::new();
    for (keys, found) in repeated(&ordered, t) {
        in_repeated.extend(keys.iter().copied());
        out.push(candidate(CandidateKind::Repeated, &keys, &found));
    }

    let mut long: BTreeMap<&str, Found> = BTreeMap::new();
    for s in &ordered {
        for call in s.commands.iter().flatten() {
            if is_long(&call.text, t) && !in_repeated.contains(call.key.as_str()) {
                long.entry(&call.key)
                    .or_default()
                    .push((&s.session, std::slice::from_ref(call)));
            }
        }
    }
    for (key, found) in long {
        out.push(candidate(CandidateKind::Long, &[key], &found));
    }

    let mut chains: BTreeMap<Vec<&str>, Found> = BTreeMap::new();
    for s in &ordered {
        for run in &s.lookups {
            let distinct: BTreeSet<&str> = run.iter().map(|c| c.key.as_str()).collect();
            let searches: BTreeSet<&str> = run
                .iter()
                .filter(|c| c.search)
                .map(|c| c.key.as_str())
                .collect();
            if distinct.len() >= t.lookup_steps && searches.len() >= t.lookup_searches {
                chains
                    .entry(distinct.into_iter().collect())
                    .or_default()
                    .push((&s.session, run));
            }
        }
    }
    for (keys, found) in chains {
        out.push(candidate(CandidateKind::Lookup, &keys, &found));
    }

    out.sort_by(|a, b| {
        (a.kind, b.occurrences.len(), &a.key).cmp(&(b.kind, a.occurrences.len(), &b.key))
    });
    out
}
