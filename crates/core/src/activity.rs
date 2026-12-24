//! File activity log (7.2): what a Session read, edited, created, searched and ran, derived from
//! the `PreToolUse` / `PostToolUse` lines of its event log. Pure: the log is the source of truth
//! and nothing here is stored. A [`ActivityTracker`] keeps a byte offset into the append-only log,
//! so a refresh only parses the new lines.
//!
//! Shell commands (`Bash`, `PowerShell`) are not parsed for files: they are recorded as [`ActivityKind::Command`] with
//! their first 80 characters.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde_json::Value;
use time::OffsetDateTime;

use crate::error::Result;
use crate::events::{Entry, HookKind, Record, read_from};
use crate::git::diff::FileChange;
use crate::index::Index;
use crate::session::SessionRecord;

/// Longest command text kept for a [`ActivityKind::Command`] entry.
pub const COMMAND_CHARS: usize = 80;

/// Pre-tool entries waiting for their `PostToolUse`; older ones are forgotten.
const MAX_PENDING: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActivityKind {
    Read,
    Edited,
    Created,
    Deleted,
    Searched,
    /// A shell command ("ran command").
    Command,
}

impl ActivityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edited => "edited",
            Self::Created => "created",
            Self::Deleted => "deleted",
            Self::Searched => "searched",
            Self::Command => "command",
        }
    }

    /// True for the kinds that change a file.
    pub fn is_change(self) -> bool {
        matches!(self, Self::Edited | Self::Created | Self::Deleted)
    }
}

/// One step of a Session: consecutive identical steps are merged into one with a `count`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityEntry {
    /// First time of the merged run.
    pub ts: OffsetDateTime,
    /// Last time of the merged run.
    pub last_ts: OffsetDateTime,
    pub kind: ActivityKind,
    /// The file (relative to the repository root, or absolute outside it); `None` for a search
    /// or a command.
    pub path: Option<String>,
    /// The search pattern (with its folder) or the first 80 characters of a command.
    pub detail: Option<String>,
    pub tool: String,
    /// Done by a sub-agent (shown dimmed, never a card).
    pub subagent: bool,
    pub count: u32,
}

impl ActivityEntry {
    fn same_step(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.path == other.path
            && self.detail == other.detail
            && self.tool == other.tool
            && self.subagent == other.subagent
    }
}

/// How agent paths are made relative.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathCtx {
    /// The repository root (or the Session folder outside git).
    pub root: String,
    /// The Session's working folder; relative agent paths are taken from here.
    pub cwd: String,
    /// `(path as the agent sees it, the same place as git reports it)`: a folder reached through
    /// a symlink or a short Windows name.
    pub aliases: Vec<(String, String)>,
}

impl PathCtx {
    pub fn new(root: &str, cwd: &str) -> Self {
        Self {
            root: clean(&slashes(root)),
            cwd: clean(&slashes(cwd)),
            aliases: Vec::new(),
        }
    }

    /// Paths under `from` are the same as paths under `to`.
    pub fn with_alias(mut self, from: &str, to: &str) -> Self {
        let (from, to) = (clean(&slashes(from)), clean(&slashes(to)));
        if from != to {
            self.aliases.push((from, to));
        }
        self
    }

    pub fn normalize(&self, raw: &str) -> String {
        let mut p = slashes(raw.trim());
        if !is_absolute(&p) && !self.cwd.is_empty() {
            p = format!("{}/{p}", self.cwd.trim_end_matches('/'));
        }
        let mut p = clean(&p);
        for (from, to) in &self.aliases {
            if let Some(rest) = relative_to(&p, from) {
                p = if rest == "." {
                    to.clone()
                } else {
                    format!("{}/{rest}", to.trim_end_matches('/'))
                };
                break;
            }
        }
        normalize_path(&p, &self.root, &self.cwd)
    }
}

fn slashes(p: &str) -> String {
    let p = p.replace('\\', "/");
    p.strip_prefix("//?/").map_or(p.clone(), str::to_owned)
}

fn drive_of(p: &str) -> Option<&str> {
    let b = p.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':').then(|| &p[..2])
}

fn is_absolute(p: &str) -> bool {
    p.starts_with('/') || drive_of(p).is_some()
}

/// Resolves `.` and `..` lexically in a forward-slash path. A relative path stays relative.
fn clean(p: &str) -> String {
    let (prefix, rest) = match drive_of(p) {
        Some(d) => (d.to_owned(), &p[2..]),
        None => (String::new(), p),
    };
    let absolute = !prefix.is_empty() || rest.starts_with('/');
    let mut segs: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if segs.last().is_some_and(|s| *s != "..") {
                    segs.pop();
                } else if !absolute {
                    segs.push("..");
                }
            }
            s => segs.push(s),
        }
    }
    let body = segs.join("/");
    if absolute {
        format!("{prefix}/{body}")
    } else {
        body
    }
}

/// `path` made relative to `root` (both cleaned, forward slashes); `None` when outside.
/// Windows drive paths compare case-insensitively.
pub(crate) fn relative_to(path: &str, root: &str) -> Option<String> {
    let insensitive = drive_of(root).is_some();
    let eq = |a: &str, b: &str| {
        if insensitive {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let root = root.trim_end_matches('/');
    if eq(path.trim_end_matches('/'), root) {
        return Some(".".to_owned());
    }
    let head_len = root.len() + 1;
    if path.len() > head_len
        && path.is_char_boundary(head_len)
        && path.as_bytes()[root.len()] == b'/'
        && eq(&path[..root.len()], root)
    {
        return Some(path[head_len..].to_owned());
    }
    None
}

/// Makes an agent's path relative to the repository `root`: either separator style works,
/// relative paths are taken from `cwd`, and paths outside `root` stay absolute (forward slashes).
pub fn normalize_path(raw: &str, root: &str, cwd: &str) -> String {
    let mut p = slashes(raw.trim());
    if !is_absolute(&p) && !cwd.is_empty() {
        p = format!("{}/{p}", slashes(cwd).trim_end_matches('/'));
    }
    let p = clean(&p);
    let root = clean(&slashes(root));
    if root.is_empty() || !is_absolute(&p) {
        return p;
    }
    relative_to(&p, &root).unwrap_or(p)
}

fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(max).collect()
}

fn str_field<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .filter(|s| !s.is_empty())
}

/// What one tool call did, before merging.
struct Step {
    kind: ActivityKind,
    path: Option<String>,
    detail: Option<String>,
    /// `Pre`/`Post` matching key.
    key: String,
}

fn step_of(tool: &str, input: &Value, ctx: &PathCtx) -> Option<Step> {
    let file = |kind: ActivityKind, keys: &[&str]| {
        let raw = str_field(input, keys)?;
        Some(Step {
            kind,
            path: Some(ctx.normalize(raw)),
            detail: None,
            key: format!("{tool}\0{raw}"),
        })
    };
    match tool {
        "Read" => file(ActivityKind::Read, &["file_path", "path"]),
        "Edit" | "MultiEdit" | "Write" => file(ActivityKind::Edited, &["file_path", "path"]),
        "NotebookEdit" => file(ActivityKind::Edited, &["notebook_path", "file_path"]),
        "Glob" | "Grep" => {
            let pattern = str_field(input, &["pattern"])?;
            let place = str_field(input, &["path"]).map(|p| ctx.normalize(p));
            let detail = match place {
                Some(p) => format!("{pattern} in {p}"),
                None => pattern.to_owned(),
            };
            Some(Step {
                kind: ActivityKind::Searched,
                path: None,
                key: format!("{tool}\0{pattern}"),
                detail: Some(detail),
            })
        }
        "Bash" | "PowerShell" => {
            let command = str_field(input, &["command"])?;
            Some(Step {
                kind: ActivityKind::Command,
                path: None,
                detail: Some(one_line(command, COMMAND_CHARS)),
                key: format!("{tool}\0{command}"),
            })
        }
        _ => None,
    }
}

/// A Session's activity, grown incrementally from its event log.
#[derive(Debug, Clone, Default)]
pub struct ActivityTracker {
    ctx: PathCtx,
    offset: u64,
    entries: Vec<ActivityEntry>,
    pending: Vec<(String, usize)>,
}

impl ActivityTracker {
    pub fn new(ctx: PathCtx) -> Self {
        Self {
            ctx,
            ..Self::default()
        }
    }

    pub fn entries(&self) -> &[ActivityEntry] {
        &self.entries
    }

    pub fn context(&self) -> &PathCtx {
        &self.ctx
    }

    /// Byte offset in the log up to which lines were consumed.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Parses the lines appended to `log` since the last refresh. A log that got shorter starts
    /// over. Returns how many events were consumed.
    pub fn refresh(&mut self, log: &Path) -> Result<usize> {
        let len = fs::metadata(log).map_or(0, |m| m.len());
        if len < self.offset {
            self.reset();
        }
        if len == self.offset {
            return Ok(0);
        }
        let tail = read_from(log, self.offset)?;
        for rec in &tail.records {
            self.push(rec);
        }
        self.offset = tail.next_offset;
        Ok(tail.records.len())
    }

    fn reset(&mut self) {
        self.offset = 0;
        self.entries.clear();
        self.pending.clear();
    }

    /// Takes one event of the log.
    pub fn push(&mut self, rec: &Record) {
        let Entry::Hook(h) = &rec.entry else { return };
        match &h.kind {
            HookKind::PreTool { tool, input } => {
                let Some(step) = step_of(tool, input, &self.ctx) else {
                    return;
                };
                let index = self.add(&step, tool, h.subagent, rec.ts);
                self.pending.push((step.key, index));
                if self.pending.len() > MAX_PENDING {
                    self.pending.remove(0);
                }
            }
            HookKind::PostTool { tool, input, .. } => {
                let Some(step) = step_of(tool, input, &self.ctx) else {
                    return;
                };
                let created = tool == "Write"
                    && h.raw
                        .get("tool_response")
                        .and_then(|r| r.get("type"))
                        .and_then(Value::as_str)
                        == Some("create");
                let matched = self.pending.iter().rposition(|(k, _)| *k == step.key);
                let index = match matched {
                    Some(i) => self.pending.remove(i).1,
                    None => self.add(&step, tool, h.subagent, rec.ts),
                };
                if created && let Some(e) = self.entries.get_mut(index) {
                    e.kind = ActivityKind::Created;
                }
            }
            HookKind::ToolFailed { tool, input, .. } => {
                let Some(step) = step_of(tool, input, &self.ctx) else {
                    return;
                };
                if let Some(i) = self.pending.iter().rposition(|(k, _)| *k == step.key) {
                    self.pending.remove(i);
                }
            }
            _ => {}
        }
    }

    /// Appends `step` (or bumps the last entry when it is the same step); returns its index.
    fn add(&mut self, step: &Step, tool: &str, subagent: bool, ts: OffsetDateTime) -> usize {
        let entry = ActivityEntry {
            ts,
            last_ts: ts,
            kind: step.kind,
            path: step.path.clone(),
            detail: step.detail.clone(),
            tool: tool.to_owned(),
            subagent,
            count: 1,
        };
        if let Some(last) = self.entries.last_mut()
            && last.same_step(&entry)
        {
            last.count += 1;
            last.last_ts = ts;
            return self.entries.len() - 1;
        }
        self.entries.push(entry);
        self.entries.len() - 1
    }
}

/// The activity of every Session this process looked at, kept between refreshes.
#[derive(Debug, Default)]
pub struct ActivityCache {
    sessions: HashMap<String, ActivityTracker>,
}

impl ActivityCache {
    /// The tracker of `session`, brought up to date from `log`.
    pub fn refreshed(
        &mut self,
        session: &str,
        log: &Path,
        ctx: &PathCtx,
    ) -> Result<&ActivityTracker> {
        let t = self
            .sessions
            .entry(session.to_owned())
            .or_insert_with(|| ActivityTracker::new(ctx.clone()));
        if t.ctx != *ctx {
            *t = ActivityTracker::new(ctx.clone());
        }
        t.refresh(log)?;
        Ok(t)
    }

    pub fn forget(&mut self, session: &str) {
        self.sessions.remove(session);
    }
}

/// A folder as the file system names it (symlinks resolved), without the Windows verbatim prefix.
fn canonical(path: &str) -> Option<String> {
    let c = fs::canonicalize(path).ok()?;
    let text = c.to_string_lossy().into_owned();
    Some(
        text.strip_prefix(r"\\?\")
            .map_or(text.clone(), str::to_owned),
    )
}

/// The path context of a Session: its repository root (from the start snapshot) or its folder.
///
/// At `match real`: The agent names paths the way the Session's folder was given; git names them
/// canonically.
pub fn context_for(index: &Index, session: &SessionRecord) -> PathCtx {
    let real = canonical(&session.cwd);
    let root = index
        .snapshots(&session.id)
        .ok()
        .and_then(|rows| {
            rows.into_iter()
                .find(|r| r.is_ok() && !r.repo.is_empty())
                .map(|r| r.repo)
        })
        .or_else(|| real.clone())
        .unwrap_or_else(|| session.cwd.clone());
    let ctx = PathCtx::new(&root, &session.cwd);
    match real {
        Some(real) => ctx.with_alias(&session.cwd, &real),
        None => ctx,
    }
}

/// Refines entries with what the diff shows: a `Write` to a file the diff adds becomes Created,
/// and edits to a file the diff deletes become Deleted.
pub fn apply_diff(entries: &mut [ActivityEntry], files: &[FileChange]) {
    let status: HashMap<&str, char> = files.iter().map(|f| (f.path.as_str(), f.status)).collect();
    for e in entries.iter_mut() {
        let Some(path) = e.path.as_deref() else {
            continue;
        };
        match (e.kind, status.get(path)) {
            (ActivityKind::Edited, Some('A')) if e.tool == "Write" => {
                e.kind = ActivityKind::Created;
            }
            (ActivityKind::Edited | ActivityKind::Created, Some('D')) => {
                e.kind = ActivityKind::Deleted;
            }
            _ => {}
        }
    }
}

/// One file's reads and changes, for the grouped list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileActivity {
    pub path: String,
    pub reads: u32,
    /// Edits, creations and deletions.
    pub edits: u32,
    pub last_ts: OffsetDateTime,
    pub last_kind: ActivityKind,
    /// Every step was done by a sub-agent.
    pub subagent_only: bool,
}

/// Entries grouped by file (searches and commands have none), most recently touched first.
pub fn by_file(entries: &[ActivityEntry]) -> Vec<FileActivity> {
    let mut slots: HashMap<&str, usize> = HashMap::new();
    let mut out: Vec<FileActivity> = Vec::new();
    for e in entries {
        let Some(path) = e.path.as_deref() else {
            continue;
        };
        let i = *slots.entry(path).or_insert_with(|| {
            out.push(FileActivity {
                path: path.to_owned(),
                reads: 0,
                edits: 0,
                last_ts: e.last_ts,
                last_kind: e.kind,
                subagent_only: true,
            });
            out.len() - 1
        });
        let f = &mut out[i];
        if e.kind.is_change() {
            f.edits += e.count;
        } else {
            f.reads += e.count;
        }
        if e.last_ts >= f.last_ts {
            f.last_ts = e.last_ts;
            f.last_kind = e.kind;
        }
        f.subagent_only &= e.subagent;
    }
    out.sort_by(|a, b| b.last_ts.cmp(&a.last_ts).then_with(|| a.path.cmp(&b.path)));
    out
}

#[cfg(test)]
mod tests;
