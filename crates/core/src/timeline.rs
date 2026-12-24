//! What happened on a Ticket, over all its Sessions, oldest first. Derived from the event logs,
//! the digest and the card log every time it is asked for; nothing is stored, and neither git
//! nor a model is called (docs/FORMATS.md, "Timeline").

use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::Value;
use time::OffsetDateTime;

use crate::activity::{PathCtx, context_for};
use crate::cards::{Card, CardStore, DECISION_META, DECLINE, OTHER};
use crate::checks::{self, CheckEntry, CheckRun, Exit};
use crate::digest::{DigestTracker, tail_of};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{Entry, HookEvent, HookKind, Record, read_from};
use crate::index::Index;
use crate::session::{SessionRecord, SessionState};
use crate::shellcmd::{self, Part, Shell};

/// Longest prompt text of an entry.
pub const PROMPT_CHARS: usize = 400;

/// Only the newest entries are kept.
pub const MAX_ENTRIES: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub enum TimelineKind {
    Started,
    Ended {
        reason: Option<String>,
    },
    Prompt {
        /// At most [`PROMPT_CHARS`] characters, then `…`.
        text: String,
    },
    /// The edits of one Session between two of its other entries.
    Edits {
        /// Relative to the Session's repository where inside it; in the order first edited.
        files: Vec<String>,
    },
    Check(CheckRun),
    Commit {
        /// `None` when the output of the command did not show it.
        hash: Option<String>,
        subject: Option<String>,
    },
    Asked {
        card: String,
        title: String,
    },
    Answered {
        card: String,
        title: String,
        answer: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineEntry {
    /// The same every time the entry is read: the Session with where its log line starts, or
    /// the card.
    pub id: String,
    /// For edits, the first of them.
    pub ts: OffsetDateTime,
    /// The Session ID.
    pub session: String,
    /// The Session's terminal, which the app numbers.
    pub terminal: Option<u64>,
    pub kind: TimelineKind,
}

/// The Sessions bound to `ticket` now (a Ticket or External ticket ID), oldest first.
pub fn sessions_of(index: &Index, ticket: &str) -> Result<Vec<SessionRecord>> {
    let mut sessions: Vec<SessionRecord> = index
        .sessions()?
        .into_iter()
        .filter(|s| {
            s.binding
                .id()
                .is_some_and(|id| id.eq_ignore_ascii_case(ticket))
        })
        .collect();
    sessions.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
    Ok(sessions)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    /// Oldest first.
    pub entries: Vec<TimelineEntry>,
    /// Sessions whose event log could not be read; what was read before stays.
    pub unreadable: Vec<String>,
    /// Each Session's repository root (or folder), which the files of its edits are under.
    pub roots: HashMap<String, String>,
}

/// The timeline of `sessions`. `checks` are the Workspace's check commands. The Sessions are as
/// the index has them, so sync it first.
pub fn timeline(
    index: &Index,
    dirs: &Dirs,
    checks: &[CheckEntry],
    sessions: &[SessionRecord],
) -> Result<Timeline> {
    TimelineTracker::default().refresh(index, dirs, checks, sessions)
}

/// A timeline that is asked for again and again: each log line is parsed once.
#[derive(Default)]
pub struct TimelineTracker {
    checks: Vec<CheckEntry>,
    logs: HashMap<String, Log>,
}

/// What has been read of one Session's log.
struct Log {
    root: String,
    offset: u64,
    found: Vec<Found>,
    digest: DigestTracker,
}

impl Log {
    fn new(root: &str, checks: &[CheckEntry]) -> Self {
        Self {
            root: root.to_owned(),
            offset: 0,
            found: Vec::new(),
            digest: DigestTracker::new(root, checks.to_vec()),
        }
    }

    /// Reads what was appended to `path`. A missing log is an empty one.
    fn read(&mut self, path: &Path, ctx: &PathCtx, checks: &[CheckEntry]) -> Result<()> {
        let len = match fs::metadata(path) {
            Ok(m) if m.is_file() => m.len(),
            Ok(_) => {
                let e = std::io::Error::other("not a file");
                return Err(Error::io("read", path, e));
            }
            Err(e) if e.kind() == ErrorKind::NotFound => 0,
            Err(e) => return Err(Error::io("read", path, e)),
        };
        if len < self.offset {
            *self = Self::new(&self.root, checks);
        }
        if len > self.offset {
            let tail = read_from(path, self.offset)?;
            for (rec, at) in tail.records.iter().zip(&tail.offsets) {
                logged(rec, *at, ctx, &mut self.found);
                self.digest.take(rec, *at);
            }
            self.offset = tail.next_offset;
        }
        self.digest.settle();
        Ok(())
    }
}

impl TimelineTracker {
    /// At `out.entries.sort_by_key(|e| e.ts);`: Stable: at equal times the order within a Session
    /// holds.
    pub fn refresh(
        &mut self,
        index: &Index,
        dirs: &Dirs,
        checks: &[CheckEntry],
        sessions: &[SessionRecord],
    ) -> Result<Timeline> {
        if self.checks != checks {
            self.checks = checks.to_vec();
            self.logs.clear();
        }
        let cards = CardStore::new(dirs.cards_file()).load()?.cards;
        let mut out = Timeline::default();
        for s in sessions {
            let path = dirs.events_dir().join(format!("{}.jsonl", s.id));
            let ctx = context_for(index, s);
            let log = self
                .logs
                .entry(s.id.clone())
                .or_insert_with(|| Log::new(&ctx.root, checks));
            if log.root != ctx.root {
                *log = Log::new(&ctx.root, checks);
            }
            if log.read(&path, &ctx, checks).is_err() {
                out.unreadable.push(s.id.clone());
            }
            out.entries.extend(of_session(s, log, &cards));
            out.roots.insert(s.id.clone(), ctx.root);
        }
        out.entries.sort_by_key(|e| e.ts);
        if out.entries.len() > MAX_ENTRIES {
            out.entries.drain(..out.entries.len() - MAX_ENTRIES);
        }
        Ok(out)
    }
}

/// One thing that happened, before edits are folded.
#[derive(Clone)]
enum Raw {
    Edit(String),
    Other(TimelineKind),
}

/// A [`Raw`] of a log, with the offset of its line and its number among that line's.
struct Found {
    ts: OffsetDateTime,
    at: u64,
    n: usize,
    item: Raw,
}

/// The entries of one Session.
fn of_session(s: &SessionRecord, log: &Log, cards: &[Card]) -> Vec<TimelineEntry> {
    let sid = &s.id;
    let started = Raw::Other(TimelineKind::Started);
    let mut raw: Vec<(OffsetDateTime, String, Raw)> =
        vec![(s.started_at, format!("{sid}:start"), started)];
    raw.extend(log.found.iter().map(|f| {
        let id = format!("{sid}:{}:{}", f.at, f.n);
        (f.ts, id, f.item.clone())
    }));
    let mut last = None;
    let mut n = 0;
    for (at, run) in log.digest.runs() {
        n = if last == Some(at) { n + 1 } else { 0 };
        last = Some(at);
        let item = Raw::Other(TimelineKind::Check(run.clone()));
        raw.push((run.started, format!("{sid}:{at}:check{n}"), item));
    }
    let own = cards.iter().filter(|c| {
        c.session.as_ref().is_some_and(|id| id.as_str() == s.id)
            && c.meta.get("type").and_then(Value::as_str) == Some(DECISION_META)
    });
    for card in own {
        let asked = TimelineKind::Asked {
            card: card.id.clone(),
            title: card.title.clone(),
        };
        raw.push((
            card.created,
            format!("{}:asked", card.id),
            Raw::Other(asked),
        ));
        if let Some(done) = &card.resolved {
            let answered = TimelineKind::Answered {
                card: card.id.clone(),
                title: card.title.clone(),
                answer: answer_of(card, &done.option_key, done.text.as_deref()),
            };
            let id = format!("{}:answered", card.id);
            raw.push((done.at, id, Raw::Other(answered)));
        }
    }
    if s.state == SessionState::Ended {
        let at = s.ended_at.or(s.last_event_at).unwrap_or(s.started_at);
        let ended = TimelineKind::Ended {
            reason: s.end_reason.clone(),
        };
        raw.push((at, format!("{sid}:end"), Raw::Other(ended)));
    }
    raw.sort_by_key(|(ts, ..)| *ts);

    let mut out: Vec<TimelineEntry> = Vec::new();
    for (ts, id, item) in raw {
        let kind = match item {
            Raw::Edit(path) => {
                if let Some(TimelineEntry {
                    kind: TimelineKind::Edits { files },
                    ..
                }) = out.last_mut()
                {
                    if !files.contains(&path) {
                        files.push(path);
                    }
                    continue;
                }
                TimelineKind::Edits { files: vec![path] }
            }
            Raw::Other(kind) => kind,
        };
        out.push(TimelineEntry {
            id,
            ts,
            session: s.id.clone(),
            terminal: s.terminal,
            kind,
        });
    }
    out
}

fn answer_of(card: &Card, key: &str, text: Option<&str>) -> String {
    let label = match key {
        OTHER => return text.unwrap_or(OTHER).to_owned(),
        DECLINE => "declined",
        _ => card
            .options
            .iter()
            .find(|o| o.key == key)
            .map_or(key, |o| o.label.as_str()),
    };
    match text {
        Some(note) => format!("{label}: {note}"),
        None => label.to_owned(),
    }
}

/// Prompts, edits and commits of one log line.
fn logged(rec: &Record, at: u64, ctx: &PathCtx, found: &mut Vec<Found>) {
    let Entry::Hook(h) = &rec.entry else { return };
    let mut items: Vec<Raw> = Vec::new();
    match &h.kind {
        HookKind::UserPrompt { text } if !h.subagent => {
            let text = clip(text.trim(), PROMPT_CHARS);
            items.push(Raw::Other(TimelineKind::Prompt { text }));
        }
        HookKind::PostTool { tool, input, .. } => match tool.as_str() {
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
                let path = ["file_path", "notebook_path", "path"]
                    .iter()
                    .find_map(|k| input.get(*k).and_then(Value::as_str))
                    .filter(|p| !p.is_empty());
                if let Some(path) = path {
                    items.push(Raw::Edit(ctx.normalize(path)));
                }
            }
            _ => committed(h, tool, input, true, &mut items),
        },
        HookKind::ToolFailed { tool, input, .. } => {
            committed(h, tool, input, false, &mut items);
        }
        _ => {}
    }
    found.extend(items.into_iter().enumerate().map(|(n, item)| Found {
        ts: rec.ts,
        at,
        n,
        item,
    }));
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// The commits a finished shell call made.
///
/// At `if succeeded && !unfinished`: A commit that printed nothing counts when the command's
/// success proves it.
fn committed(h: &HookEvent, tool: &str, input: &Value, succeeded: bool, out: &mut Vec<Raw>) {
    let shell = match tool {
        "Bash" => Shell::Posix,
        "PowerShell" => Shell::PowerShell,
        _ => return,
    };
    let Some(command) = input.get("command").and_then(Value::as_str) else {
        return;
    };
    let parts = shellcmd::parts(command, shell);
    let commits: Vec<usize> = (0..parts.len()).filter(|i| is_commit(&parts[*i])).collect();
    if commits.is_empty() {
        return;
    }
    let response = h.raw.get("tool_response");
    let field = |k: &str| {
        response
            .and_then(|r| r.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let printed = if succeeded {
        let persisted = response
            .and_then(|r| r.get("persistedOutputPath"))
            .and_then(Value::as_str)
            .and_then(|p| tail_of(Path::new(p)))
            .map(|(tail, _)| tail);
        let inline = response.and_then(Value::as_str).unwrap_or(field("stdout"));
        format!(
            "{}\n{}",
            persisted.as_deref().unwrap_or(inline),
            field("stderr")
        )
    } else {
        h.raw
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let mut found: Vec<_> = checks::plain(&printed)
        .lines()
        .filter_map(commit_line)
        .collect();
    let unfinished = response.is_some_and(|r| {
        r.get("interrupted").and_then(Value::as_bool) == Some(true)
            || r.get("backgroundTaskId").is_some_and(|v| !v.is_null())
    });
    if succeeded && !unfinished {
        let proven = commits
            .iter()
            .filter(|i| checks::exit_of(&parts, **i, true, false) == Exit::Success)
            .count();
        while found.len() < proven {
            found.push((None, None));
        }
    }
    for (hash, subject) in found {
        out.push(Raw::Other(TimelineKind::Commit { hash, subject }));
    }
}

fn is_commit(part: &Part) -> bool {
    let mut words = part.words.iter();
    if words.next().is_none_or(|w| shellcmd::program(w) != "git") {
        return false;
    }
    while let Some(word) = words.next() {
        match word.as_str() {
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" => {
                words.next();
            }
            w if w.starts_with('-') => {}
            w => return w == "commit" && !words.any(|w| w == "--dry-run"),
        }
    }
    false
}

/// Hash and subject from git's `[branch hash] subject`, or the hash alone from the `ok hash`
/// that `rtk` prints instead.
///
/// At `let (_, last) = head.rsplit_once(' ')?;`: `branch hash`, `branch (root-commit) hash`,
/// `detached HEAD hash`.
fn commit_line(line: &str) -> Option<(Option<String>, Option<String>)> {
    let hash = |w: &str| {
        ((7..=64).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| w.to_owned())
    };
    let line = line.trim_end();
    if let Some(short) = line.strip_prefix("ok ") {
        return hash(short).map(|h| (Some(h), None));
    }
    let (head, subject) = line.strip_prefix('[')?.split_once(']')?;
    let (_, last) = head.rsplit_once(' ')?;
    let subject = subject.trim();
    Some((
        Some(hash(last)?),
        (!subject.is_empty()).then(|| subject.to_owned()),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
