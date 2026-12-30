//! Session event log: typed events read from the spool files written by `kiln-hook` (hook
//! lines) and by Kiln itself (`kiln` lines). Format: `docs/FORMATS.md`, "Event log".
//!
//! Reading is tolerant: a malformed line is skipped and counted, an unfinished last line is
//! left for the next read. Incremental readers resume at a byte offset.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::{Error, Result};
use crate::session::Binding;

/// Spool line format version this build writes and reads.
pub const SPOOL_VERSION: u64 = 1;

/// One hook event from the agent.
#[derive(Debug, Clone, PartialEq)]
pub enum HookKind {
    SessionStart {
        source: Option<String>,
    },
    UserPrompt {
        text: String,
    },
    PreTool {
        tool: String,
        input: Value,
    },
    PostTool {
        tool: String,
        input: Value,
        /// Short text form of `tool_response` (at most [`SUMMARY_CHARS`] characters).
        response: Option<String>,
    },
    /// A tool call that ran and failed (`PostToolUseFailure`).
    ToolFailed {
        tool: String,
        input: Value,
        error: String,
        interrupted: bool,
    },
    /// The agent asks the user to allow a tool call (`PermissionRequest`).
    PermissionAsk {
        tool: String,
        input: Value,
    },
    Notification {
        message: Option<String>,
    },
    Stop,
    SubagentStop,
    SessionEnd {
        reason: Option<String>,
    },
    /// An event this build does not know, or a payload without `hook_event_name`.
    Unknown {
        name: String,
    },
}

/// Longest text kept for tool response summaries and headlines.
pub const SUMMARY_CHARS: usize = 200;

impl HookKind {
    /// Stable machine name, used in JSON output.
    pub fn name(&self) -> &'static str {
        match self {
            Self::SessionStart { .. } => "session_start",
            Self::UserPrompt { .. } => "user_prompt",
            Self::PreTool { .. } => "pre_tool",
            Self::PostTool { .. } => "post_tool",
            Self::ToolFailed { .. } => "tool_failed",
            Self::PermissionAsk { .. } => "permission_ask",
            Self::Notification { .. } => "notification",
            Self::Stop => "stop",
            Self::SubagentStop => "subagent_stop",
            Self::SessionEnd { .. } => "session_end",
            Self::Unknown { .. } => "unknown",
        }
    }

    pub fn tool(&self) -> Option<&str> {
        match self {
            Self::PreTool { tool, .. }
            | Self::PostTool { tool, .. }
            | Self::ToolFailed { tool, .. }
            | Self::PermissionAsk { tool, .. } => Some(tool),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HookEvent {
    pub kind: HookKind,
    /// True for `SubagentStop` and for events the payload marks as coming from a sub-agent.
    pub subagent: bool,
    /// The hook payload as the agent sent it.
    pub raw: Value,
}

/// Which end of a Session a snapshot belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapKind {
    Start,
    End,
}

impl SnapKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "start" => Some(Self::Start),
            "end" => Some(Self::End),
            _ => None,
        }
    }
}

/// Events Kiln writes itself, so a Session's record never depends on the agent's hooks alone.
#[derive(Debug, Clone, PartialEq)]
pub enum KilnEvent {
    SessionStarted {
        binding: Binding,
        /// Canonical Workspace root the Session belongs to.
        workspace: String,
        cwd: String,
        agent: String,
        branch: Option<String>,
        /// Process ID of the Kiln process that started the Session (stale detection).
        pid: Option<u32>,
        /// The agent conversation this Session resumed.
        resumed_from: Option<String>,
    },
    /// The Session runs in a further Claude account (ADR-0019); without this line, the first.
    SessionAccount {
        account: String,
    },
    /// The Session is a Ghost's (ADR-0021): an agent without a terminal and without a number.
    SessionGhost,
    /// A Ghost said that it changes code now (`kiln stage implementing`).
    GhostStage,
    /// The Session's binding changed (drift decision, or a Scratch Session found a ticket).
    SessionRebound {
        binding: Binding,
    },
    /// Kiln ended the Session without hearing from the agent or its terminal (`stale`).
    SessionEnded {
        reason: String,
    },
    TerminalAttached {
        terminal: u64,
    },
    TerminalExited {
        code: Option<u32>,
    },
    /// Kiln is stopping the Session's running terminal (closed by hand, or Kiln quit).
    TerminalClosed,
    StartFailed {
        error: String,
    },
    /// A git snapshot of the Session's working tree (docs/FORMATS.md, "Git snapshots").
    SnapshotTaken {
        kind: SnapKind,
        /// Root of the working tree the snapshot was taken in.
        repo: String,
        /// The repository's shared git dir, where the objects and refs live.
        common: String,
        /// `HEAD` at that moment; `None` in a repository without commits.
        head: Option<String>,
        tree: String,
        commit: String,
    },
    /// A snapshot could not be taken; the Session simply has no diff for that end.
    SnapshotFailed {
        kind: SnapKind,
        error: String,
    },
    /// The Session's diff lists the worktree at `root` (ADR-0032).
    WorktreeListed {
        root: String,
    },
}

impl KilnEvent {
    /// Stable machine name, as in the log's `kiln.type`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::SessionStarted { .. } => "session_started",
            Self::SessionAccount { .. } => "session_account",
            Self::SessionGhost => "session_ghost",
            Self::GhostStage => "ghost_stage",
            Self::SessionRebound { .. } => "session_rebound",
            Self::SessionEnded { .. } => "session_ended",
            Self::TerminalAttached { .. } => "terminal_attached",
            Self::TerminalExited { .. } => "terminal_exited",
            Self::TerminalClosed => "terminal_closed",
            Self::StartFailed { .. } => "start_failed",
            Self::SnapshotTaken { .. } => "snapshot_taken",
            Self::SnapshotFailed { .. } => "snapshot_failed",
            Self::WorktreeListed { .. } => "worktree_listed",
        }
    }

    /// One line for humans.
    pub fn headline(&self) -> String {
        match self {
            Self::SessionStarted {
                binding,
                cwd,
                agent,
                ..
            } => format!("started {} in {cwd}: {agent}", binding.label()),
            Self::SessionRebound { binding } => format!("rebound to {}", binding.label()),
            Self::SessionAccount { account } => format!("account {account}"),
            Self::SessionGhost => "ghost".into(),
            Self::GhostStage => "implementing".into(),
            Self::SessionEnded { reason } => format!("ended: {reason}"),
            Self::TerminalAttached { terminal } => format!("terminal {terminal}"),
            Self::TerminalExited { code } => match code {
                Some(c) => format!("terminal exited with {c}"),
                None => "terminal exited".into(),
            },
            Self::TerminalClosed => "terminal closed".into(),
            Self::StartFailed { error } => format!("start failed: {error}"),
            Self::SnapshotTaken {
                kind, commit, repo, ..
            } => format!(
                "{} snapshot {} of {repo}",
                kind.as_str(),
                commit.get(..12).unwrap_or(commit)
            ),
            Self::SnapshotFailed { kind, error } => {
                format!("{} snapshot failed: {error}", kind.as_str())
            }
            Self::WorktreeListed { root } => format!("diff lists {root}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Hook(HookEvent),
    Kiln(KilnEvent),
}

/// One parsed spool line.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub ts: OffsetDateTime,
    pub session: String,
    pub entry: Entry,
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

/// Short text for a `tool_response`: a string as is, else the first of the usual text fields,
/// else compact JSON.
fn response_summary(v: &Value) -> Option<String> {
    let text = match v {
        Value::Null => return None,
        Value::String(s) => s.clone(),
        Value::Object(o) => ["stdout", "content", "output", "text", "error", "message"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str))
            .map_or_else(|| v.to_string(), str::to_owned),
        other => other.to_string(),
    };
    Some(truncate(&text, SUMMARY_CHARS))
}

fn is_subagent(payload: &Value) -> bool {
    ["agent_id", "subagent_id", "parent_tool_use_id"]
        .iter()
        .any(|k| payload.get(*k).is_some_and(|v| !v.is_null()))
        || payload
            .get("is_sidechain")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

fn parse_hook(payload: Value) -> HookEvent {
    let name = str_of(&payload, "hook_event_name").unwrap_or_default();
    let tool = || str_of(&payload, "tool_name").unwrap_or_default();
    let input = || payload.get("tool_input").cloned().unwrap_or(Value::Null);
    let kind = match name.as_str() {
        "SessionStart" => HookKind::SessionStart {
            source: str_of(&payload, "source"),
        },
        "UserPromptSubmit" => HookKind::UserPrompt {
            text: str_of(&payload, "prompt").unwrap_or_default(),
        },
        "PreToolUse" => HookKind::PreTool {
            tool: tool(),
            input: input(),
        },
        "PostToolUse" => HookKind::PostTool {
            tool: tool(),
            input: input(),
            response: payload.get("tool_response").and_then(response_summary),
        },
        "PostToolUseFailure" => HookKind::ToolFailed {
            tool: tool(),
            input: input(),
            error: str_of(&payload, "error").unwrap_or_default(),
            interrupted: payload
                .get("is_interrupt")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        "PermissionRequest" => HookKind::PermissionAsk {
            tool: tool(),
            input: input(),
        },
        "Notification" => HookKind::Notification {
            message: str_of(&payload, "message"),
        },
        "Stop" => HookKind::Stop,
        "SubagentStop" => HookKind::SubagentStop,
        "SessionEnd" => HookKind::SessionEnd {
            reason: str_of(&payload, "reason"),
        },
        _ => HookKind::Unknown { name },
    };
    let subagent = matches!(kind, HookKind::SubagentStop) || is_subagent(&payload);
    HookEvent {
        kind,
        subagent,
        raw: payload,
    }
}

fn parse_kiln(v: &Value) -> std::result::Result<KilnEvent, String> {
    let ty = v.get("type").and_then(Value::as_str).unwrap_or_default();
    let text = |k: &str| str_of(v, k).ok_or_else(|| format!("kiln event {ty:?} lacks {k:?}"));
    match ty {
        "session_started" => Ok(KilnEvent::SessionStarted {
            binding: Binding::from_json(v.get("binding").unwrap_or(&Value::Null))
                .ok_or("bad binding")?,
            workspace: text("workspace")?,
            cwd: text("cwd")?,
            agent: text("agent")?,
            branch: str_of(v, "branch"),
            pid: v
                .get("pid")
                .and_then(Value::as_u64)
                .and_then(|p| u32::try_from(p).ok()),
            resumed_from: str_of(v, "resumed_from"),
        }),
        "session_account" => Ok(KilnEvent::SessionAccount {
            account: text("account")?,
        }),
        "session_ghost" => Ok(KilnEvent::SessionGhost),
        "ghost_stage" => Ok(KilnEvent::GhostStage),
        "session_rebound" => Ok(KilnEvent::SessionRebound {
            binding: Binding::from_json(v.get("binding").unwrap_or(&Value::Null))
                .ok_or("bad binding")?,
        }),
        "session_ended" => Ok(KilnEvent::SessionEnded {
            reason: text("reason")?,
        }),
        "terminal_attached" => Ok(KilnEvent::TerminalAttached {
            terminal: v
                .get("terminal")
                .and_then(Value::as_u64)
                .ok_or("bad terminal")?,
        }),
        "terminal_exited" => Ok(KilnEvent::TerminalExited {
            code: v
                .get("code")
                .and_then(Value::as_u64)
                .and_then(|c| u32::try_from(c).ok()),
        }),
        "terminal_closed" => Ok(KilnEvent::TerminalClosed),
        "start_failed" => Ok(KilnEvent::StartFailed {
            error: text("error")?,
        }),
        "snapshot_taken" => Ok(KilnEvent::SnapshotTaken {
            kind: SnapKind::parse(&text("kind")?).ok_or("bad snapshot kind")?,
            repo: text("repo")?,
            common: text("common")?,
            head: str_of(v, "head"),
            tree: text("tree")?,
            commit: text("commit")?,
        }),
        "snapshot_failed" => Ok(KilnEvent::SnapshotFailed {
            kind: SnapKind::parse(&text("kind")?).ok_or("bad snapshot kind")?,
            error: text("error")?,
        }),
        "worktree_listed" => Ok(KilnEvent::WorktreeListed {
            root: text("root")?,
        }),
        other => Err(format!("unknown kiln event {other:?}")),
    }
}

/// Parses one spool line (without its newline).
pub fn parse_line(line: &str) -> std::result::Result<Record, String> {
    let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let version = v.get("v").and_then(Value::as_u64).unwrap_or(0);
    if version != SPOOL_VERSION {
        return Err(format!("unsupported spool version {version}"));
    }
    let ts = v
        .get("ts")
        .and_then(Value::as_str)
        .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
        .ok_or("missing or bad ts")?;
    let session = str_of(&v, "session").ok_or("missing session")?;
    let entry = if let Some(k) = v.get("kiln") {
        Entry::Kiln(parse_kiln(k)?)
    } else if let Some(p) = v.get("payload") {
        let payload = match p {
            Value::Object(_) => p.clone(),
            other => json!({ "text": other }),
        };
        Entry::Hook(parse_hook(payload))
    } else {
        return Err("neither payload nor kiln".into());
    };
    Ok(Record { ts, session, entry })
}

/// RFC 3339 UTC, millisecond precision, as the hook writes it.
pub fn format_ts(ts: OffsetDateTime) -> String {
    let utc = ts.to_offset(time::UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        utc.year(),
        u8::from(utc.month()),
        utc.day(),
        utc.hour(),
        utc.minute(),
        utc.second(),
        utc.millisecond()
    )
}

/// The spool line Kiln writes for `event` (with trailing newline).
pub fn kiln_line(session: &str, ts: OffsetDateTime, event: &KilnEvent) -> String {
    let kiln = match event {
        KilnEvent::SessionStarted {
            binding,
            workspace,
            cwd,
            agent,
            branch,
            pid,
            resumed_from,
        } => {
            let mut v = json!({
                "type": "session_started", "binding": binding.to_json(),
                "workspace": workspace, "cwd": cwd, "agent": agent, "branch": branch, "pid": pid,
            });
            if let Some(id) = resumed_from {
                v["resumed_from"] = json!(id);
            }
            v
        }
        KilnEvent::SessionRebound { binding } => {
            json!({"type": "session_rebound", "binding": binding.to_json()})
        }
        KilnEvent::SessionEnded { reason } => {
            json!({"type": "session_ended", "reason": reason})
        }
        KilnEvent::TerminalAttached { terminal } => {
            json!({"type": "terminal_attached", "terminal": terminal})
        }
        KilnEvent::TerminalExited { code } => json!({"type": "terminal_exited", "code": code}),
        KilnEvent::TerminalClosed => json!({"type": "terminal_closed"}),
        KilnEvent::StartFailed { error } => json!({"type": "start_failed", "error": error}),
        KilnEvent::SnapshotTaken {
            kind,
            repo,
            common,
            head,
            tree,
            commit,
        } => json!({
            "type": "snapshot_taken", "kind": kind.as_str(), "repo": repo, "common": common,
            "head": head, "tree": tree, "commit": commit,
        }),
        KilnEvent::SessionGhost => json!({"type": "session_ghost"}),
        KilnEvent::GhostStage => json!({"type": "ghost_stage", "stage": "implementing"}),
        KilnEvent::SessionAccount { account } => {
            json!({"type": "session_account", "account": account})
        }
        KilnEvent::SnapshotFailed { kind, error } => {
            json!({"type": "snapshot_failed", "kind": kind.as_str(), "error": error})
        }
        KilnEvent::WorktreeListed { root } => json!({"type": "worktree_listed", "root": root}),
    };
    let line = json!({"v": SPOOL_VERSION, "ts": format_ts(ts), "session": session, "kiln": kiln});
    format!("{line}\n")
}

/// Appends one whole line to a spool file, creating it (and its folder) if needed.
pub fn append_line(path: &Path, line: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| Error::io("open", path, e))?;
    file.write_all(line.as_bytes())
        .map_err(|e| Error::io("write", path, e))
}

/// Records parsed from a spool file starting at a byte offset.
#[derive(Debug, Default)]
pub struct Tail {
    pub records: Vec<Record>,
    /// Where each record's line starts in the file, in the order of `records`.
    pub offsets: Vec<u64>,
    /// Complete lines that were not valid events.
    pub skipped: usize,
    /// Where the next read starts: after the last consumed line.
    pub next_offset: u64,
    /// True when the file ends in an unfinished line that was left unconsumed.
    pub partial: bool,
}

/// Reads the spool file from `offset`. A missing file is empty.
pub fn read_from(path: &Path, offset: u64) -> Result<Tail> {
    let mut tail = Tail {
        next_offset: offset,
        ..Tail::default()
    };
    let mut file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(tail),
        Err(e) => return Err(Error::io("open", path, e)),
    };
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| Error::io("seek", path, e))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| Error::io("read", path, e))?;
    let mut pos = 0usize;
    while pos < bytes.len() {
        let (line_end, next, complete) = match bytes[pos..].iter().position(|b| *b == b'\n') {
            Some(i) => (pos + i, pos + i + 1, true),
            None => (bytes.len(), bytes.len(), false),
        };
        let text = String::from_utf8_lossy(&bytes[pos..line_end]);
        let text = text.trim_end_matches('\r');
        if text.trim().is_empty() {
            if complete {
                pos = next;
                tail.next_offset = offset + next as u64;
                continue;
            }
            tail.partial = false;
            break;
        }
        match parse_line(text) {
            Ok(rec) => {
                tail.records.push(rec);
                tail.offsets.push(offset + pos as u64);
            }
            Err(_) if complete => tail.skipped += 1,
            Err(_) => {
                tail.partial = true;
                break;
            }
        }
        pos = next;
        tail.next_offset = offset + next as u64;
    }
    Ok(tail)
}

/// Reads a whole spool file; an unfinished last line counts as skipped.
pub fn read_log(path: &Path) -> Result<Tail> {
    let mut tail = read_from(path, 0)?;
    if tail.partial {
        tail.skipped += 1;
    }
    Ok(tail)
}

impl HookEvent {
    /// One line for humans: what happened.
    pub fn headline(&self) -> String {
        let one = |s: &str| truncate(&s.split_whitespace().collect::<Vec<_>>().join(" "), 100);
        let target = |input: &Value| {
            [
                "command",
                "file_path",
                "path",
                "pattern",
                "url",
                "description",
            ]
            .iter()
            .find_map(|k| input.get(*k).and_then(Value::as_str))
            .map(one)
            .unwrap_or_default()
        };
        match &self.kind {
            HookKind::SessionStart { source } => {
                format!("session start {}", source.as_deref().unwrap_or(""))
            }
            HookKind::UserPrompt { text } => format!("prompt: {}", one(text)),
            HookKind::PreTool { tool, input } => format!("{tool} {}", target(input)),
            HookKind::PostTool { tool, input, .. } => format!("{tool} done {}", target(input)),
            HookKind::ToolFailed { tool, input, .. } => format!("{tool} failed {}", target(input)),
            HookKind::PermissionAsk { tool, input } => {
                format!("permission asked: {tool} {}", target(input))
            }
            HookKind::Notification { message } => {
                format!(
                    "notification: {}",
                    message.as_deref().map_or_else(String::new, one)
                )
            }
            HookKind::Stop => "stop".into(),
            HookKind::SubagentStop => "sub-agent stop".into(),
            HookKind::SessionEnd { reason } => {
                format!("session end {}", reason.as_deref().unwrap_or(""))
            }
            HookKind::Unknown { name } => format!("unknown event {name:?}"),
        }
        .trim()
        .to_owned()
    }
}

#[cfg(test)]
mod tests;
