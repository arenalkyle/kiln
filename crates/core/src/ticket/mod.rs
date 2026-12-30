//! Tickets: one markdown file per Ticket (docs/FORMATS.md, "Ticket file").
//!
//! Round-trip rule: a Ticket keeps the file's text. `render`/`save` re-emit only the frontmatter
//! keys whose typed value changed since parse (or since `new`), and only the comment lines that
//! `add_comment` inserts. Everything else, including unknown keys, comments, quoting, line
//! endings and the body, is written back byte-for-byte.

mod agent_ready;
mod comments;
mod criteria;
mod deps;
mod external;
mod file;
mod frontmatter;
mod id;
mod renumber;
mod repo;
#[cfg(test)]
mod tests;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

pub use agent_ready::{
    AGENT_READY_LABEL, AGENT_READY_META, AGENT_READY_NO, AGENT_READY_YES, GhostState,
    allow_agent_ready, cover_moved, forget_moved, forget_unlabelled, ghost_state, hold_taken,
    is_agent_ready, is_agent_ready_label, is_agent_ready_request, is_below_a_yes, is_switched_off,
    request_agent_ready, revoke_agent_ready, switch_agent_ready,
};
pub(crate) use agent_ready::{allowed_by, answer_agent_ready, is_agent_ready_with};
pub use comments::Comment;
pub use criteria::{Criterion, criteria, set_criterion, tick_criterion};
pub use deps::{is_ready, ready};
pub use external::{
    ExternalTicket, ensure_external_stub, external_path, list_external_ids, validate_external_id,
};
pub use id::TicketId;
use id::{allocate_child, allocate_top};
pub use renumber::{Renumbered, renumber_duplicates};
pub use repo::{RepoRef, nearest_repo, repo_name, resolve_repo};

use crate::error::{Error, Result};
use crate::settings::write_atomic;
use crate::workspace::Workspace;
use file::Document;
use frontmatter::{Reader, render_list, render_scalar, render_time};

/// Ticket state. Written exactly as the variant names below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    NotStarted,
    InProgress,
    Done,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "Not Started",
            Self::InProgress => "In Progress",
            Self::Done => "Done",
        }
    }

    /// Exact match only; `state` values are written exactly as `as_str` produces.
    pub fn parse(text: &str) -> Option<Self> {
        [Self::NotStarted, Self::InProgress, Self::Done]
            .into_iter()
            .find(|s| s.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Priority {
    Urgent,
    High,
    Medium,
    Low,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Urgent => "urgent",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "urgent" => Some(Self::Urgent),
            "high" => Some(Self::High),
            "medium" => Some(Self::Medium),
            "low" => Some(Self::Low),
            _ => None,
        }
    }
}

/// Maps a legacy kyle-hub `status` to a State. Used on read only; never written back.
pub fn legacy_state(status: &str) -> State {
    match status.trim().to_ascii_lowercase().as_str() {
        "done" | "completed" | "complete" | "closed" | "canceled" | "cancelled" => State::Done,
        "in progress" | "started" | "in review" | "review" | "doing" | "active" => {
            State::InProgress
        }
        _ => State::NotStarted,
    }
}

const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// Creates a new Ticket file under the Workspace lock: allocates the next top-level ID, or the next
/// child of `parent`, writes `tickets/<id>.md` atomically and fails if that file already exists.
pub fn create_ticket(
    ws: &Workspace,
    title: impl Into<String>,
    parent: Option<&TicketId>,
) -> Result<Ticket> {
    create_ticket_with(ws, title, parent, |_| {})
}

/// Like [`create_ticket`], but `init` may fill in fields (priority, labels, links, body) before the
/// file is written, so the new Ticket appears on disk complete. `parent` sets `parent` too.
pub fn create_ticket_with(
    ws: &Workspace,
    title: impl Into<String>,
    parent: Option<&TicketId>,
    init: impl FnOnce(&mut Ticket),
) -> Result<Ticket> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let id = match parent {
        Some(parent) => allocate_child(ws, parent)?,
        None => allocate_top(ws)?,
    };
    let mut ticket = Ticket::new(id, title);
    ticket.parent = parent.cloned();
    init(&mut ticket);
    let path = ws.tickets_dir().join(format!("{}.md", ticket.id));
    create_new(&path, ticket.render()?.as_bytes())?;
    Ok(ticket)
}

/// Reads the Ticket at `path`, applies `change`, bumps `updated` and saves it, all under the
/// Workspace lock. Only the fields `change` altered (plus `updated`) differ in the written file.
pub fn edit_ticket(
    ws: &Workspace,
    path: &Path,
    change: impl FnOnce(&mut Ticket) -> Result<()>,
) -> Result<Ticket> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let mut ticket = Ticket::read(path)?;
    change(&mut ticket)?;
    ticket.updated = now_utc();
    ticket.save(path)?;
    Ok(ticket)
}

/// The current time in UTC, truncated to whole seconds.
pub fn now_utc() -> OffsetDateTime {
    let now = OffsetDateTime::now_utc();
    now.replace_nanosecond(0).unwrap_or(now)
}

/// Writes `path` only if it does not exist: temp file, then hard link (fails when the target
/// exists), then the temp name is removed.
fn create_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&tmp);
        return Err(Error::io("write", &tmp, e));
    }
    let linked = fs::hard_link(&tmp, path);
    let _ = fs::remove_file(&tmp);
    linked.map_err(|e| Error::io("create", path, e))
}

/// Number of editable frontmatter fields, in file order (see `Ticket::field_values`).
const FIELD_COUNT: usize = 14;

#[derive(Debug, Clone, PartialEq)]
pub struct Ticket {
    pub id: TicketId,
    pub title: String,
    pub state: State,
    pub priority: Option<Priority>,
    pub labels: Vec<String>,
    /// Tickets this Ticket blocks (`A.blocks = [B]` means A blocks B).
    pub blocks: Vec<TicketId>,
    pub parent: Option<TicketId>,
    pub discovered_from: Vec<TicketId>,
    pub created: OffsetDateTime,
    pub updated: OffsetDateTime,
    pub closed: Option<OffsetDateTime>,
    pub close_reason: Option<String>,
    /// `working_doc`: a URL, or a path relative to the Workspace root, overriding the default
    /// Working Doc location (`tickets/<id>/doc.md|html`).
    pub working_doc: Option<String>,
    /// `repo` (ADR-0020): the name of a repository in Settings, or a path. `None` also when the
    /// file holds something that is not one line of text, which is then left as it is.
    pub repo: Option<String>,
    /// Legacy `blockedBy`: these Tickets block this one. Read-only; never written.
    pub legacy_blocked_by: Vec<TicketId>,
    pub comments: Vec<Comment>,
    doc: Document,
    /// Rendered field values as of the last parse or save, aligned with `field_values`.
    baseline: Vec<Option<String>>,
}

impl Ticket {
    /// A new Not Started Ticket with no body. Timestamps are truncated to whole seconds.
    pub fn new(id: TicketId, title: impl Into<String>) -> Self {
        let now = now_utc();
        Self {
            id,
            title: title.into(),
            state: State::NotStarted,
            priority: None,
            labels: Vec::new(),
            blocks: Vec::new(),
            parent: None,
            discovered_from: Vec::new(),
            created: now,
            updated: now,
            closed: None,
            close_reason: None,
            working_doc: None,
            repo: None,
            legacy_blocked_by: Vec::new(),
            comments: Vec::new(),
            doc: Document::empty(),
            baseline: Vec::new(),
        }
    }

    /// The text value of a frontmatter key this build does not model,
    /// without surrounding quotes; `None` when absent or empty.
    pub fn frontmatter_value(&self, key: &str) -> Option<String> {
        let entry = self
            .doc
            .entries
            .iter()
            .find(|e| e.key.as_deref() == Some(key))?;
        let line = entry.raw.lines().next()?;
        let value = line
            .split_once(':')?
            .1
            .trim()
            .trim_matches(['"', '\''])
            .trim();
        (!value.is_empty()).then(|| value.to_owned())
    }

    /// The body text after the frontmatter, including the `## Comments` section.
    pub fn body(&self) -> &str {
        &self.doc.body
    }

    /// Replaces the whole body (comments included). Meant for new Tickets; a trailing line break
    /// is added when missing.
    pub fn set_body(&mut self, text: &str) {
        self.doc.ensure_close_eol();
        let mut body = text.to_owned();
        if !body.is_empty() && !body.ends_with('\n') {
            body.push_str(self.doc.eol);
        }
        self.doc.body = body;
    }

    /// Reads and parses a Ticket file.
    pub fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|e| Error::io("read", path, e))?;
        Self::parse(&text, path)
    }

    /// Parses Ticket file text. `path` is used only in error messages.
    pub fn parse(text: &str, path: &Path) -> Result<Self> {
        let doc = Document::parse(text, path)?;
        let r = Reader::load(&doc.frontmatter_text(), path)?;
        let mut ticket = Self {
            id: match r.id("id")? {
                Some(id) => id,
                None => stem_id(path).ok_or_else(|| {
                    r.error(
                        "id",
                        "is missing and the file name is not a valid Ticket ID",
                    )
                })?,
            },
            title: r.required_text("title")?,
            state: state_of(&r)?,
            priority: r
                .text("priority")?
                .map(|s| {
                    Priority::parse(&s)
                        .ok_or_else(|| r.error("priority", "expected urgent, high, medium or low"))
                })
                .transpose()?,
            labels: if r.has("labels") {
                r.texts("labels")?
            } else {
                r.texts("tags")?
            },
            blocks: r.ids("blocks")?,
            parent: r.id("parent")?,
            discovered_from: r.ids("discovered_from")?,
            created: r
                .time("created")?
                .ok_or_else(|| r.error("created", "is required"))?,
            updated: r
                .time("updated")?
                .ok_or_else(|| r.error("updated", "is required"))?,
            closed: r.time("closed")?,
            close_reason: r.text("close_reason")?,
            working_doc: r.text("working_doc")?,
            repo: r
                .text("repo")
                .ok()
                .flatten()
                .filter(|v| !v.trim().is_empty()),
            legacy_blocked_by: r.ids("blockedBy")?,
            comments: comments::parse(&doc.body),
            doc,
            baseline: Vec::new(),
        };
        ticket.baseline = ticket.field_values()?.into_iter().map(|(_, v)| v).collect();
        Ok(ticket)
    }

    /// Full file text with pending field changes applied. Does not change `self`.
    pub fn render(&self) -> Result<String> {
        Ok(self.planned()?.0.to_text())
    }

    /// Writes the file atomically and makes the written state the new baseline.
    pub fn save(&mut self, path: &Path) -> Result<()> {
        let (doc, baseline) = self.planned()?;
        write_atomic(path, doc.to_text().as_bytes())?;
        self.doc = doc;
        self.baseline = baseline;
        Ok(())
    }

    /// Appends a comment to the `## Comments` section (created at the end of the body when
    /// missing). Comments go into the body immediately; field changes wait for `render`/`save`.
    pub fn add_comment(&mut self, at: OffsetDateTime, author: &str, text: &str) -> Result<()> {
        let author = author.trim();
        if author.is_empty() || author.contains([':', '\n', '\r']) {
            return Err(Error::Serialize {
                what: "comment author",
                message: "must be non-empty and contain no ':' or line breaks".to_owned(),
            });
        }
        if text.contains(['\n', '\r']) {
            return Err(Error::Serialize {
                what: "comment text",
                message: "must be a single line".to_owned(),
            });
        }
        let at = at.to_offset(UtcOffset::UTC);
        let stamp = at.format(&Rfc3339).map_err(|e| Error::Serialize {
            what: "timestamp",
            message: e.to_string(),
        })?;
        let sep = if text.is_empty() { "" } else { " " };
        let line = format!("- {stamp} {author}:{sep}{text}");
        self.doc.ensure_close_eol();
        let eol = self.doc.eol;
        comments::insert(&mut self.doc.body, eol, &line);
        self.comments.push(Comment {
            at,
            author: author.to_owned(),
            text: text.to_owned(),
        });
        Ok(())
    }

    /// Rendered `(key, value)` pairs in file order. `None` means the key is absent.
    fn field_values(&self) -> Result<Vec<(&'static str, Option<String>)>> {
        let ids =
            |list: &[TicketId]| -> Vec<String> { list.iter().map(ToString::to_string).collect() };
        let values: Vec<(&'static str, Option<String>)> = vec![
            ("id", Some(render_scalar(&self.id.to_string())?)),
            ("title", Some(render_scalar(&self.title)?)),
            ("state", Some(render_scalar(self.state.as_str())?)),
            (
                "priority",
                self.priority
                    .map(|p| render_scalar(p.as_str()))
                    .transpose()?,
            ),
            ("labels", Some(render_list(&self.labels)?)),
            ("blocks", Some(render_list(&ids(&self.blocks))?)),
            (
                "parent",
                Some(match &self.parent {
                    Some(p) => render_scalar(&p.to_string())?,
                    None => "null".to_owned(),
                }),
            ),
            (
                "discovered_from",
                Some(render_list(&ids(&self.discovered_from))?),
            ),
            ("created", Some(render_time(self.created)?)),
            ("updated", Some(render_time(self.updated)?)),
            ("closed", self.closed.map(render_time).transpose()?),
            (
                "close_reason",
                self.close_reason
                    .as_deref()
                    .map(render_scalar)
                    .transpose()?,
            ),
            (
                "working_doc",
                self.working_doc.as_deref().map(render_scalar).transpose()?,
            ),
            ("repo", self.repo.as_deref().map(render_scalar).transpose()?),
        ];
        debug_assert_eq!(values.len(), FIELD_COUNT);
        Ok(values)
    }

    /// The document with changed fields applied, plus the baseline it corresponds to.
    fn planned(&self) -> Result<(Document, Vec<Option<String>>)> {
        let fields = self.field_values()?;
        let mut doc = self.doc.clone();
        let eol = doc.eol;
        for (i, (key, value)) in fields.iter().enumerate() {
            let old = self.baseline.get(i).cloned().flatten();
            if old == *value {
                continue;
            }
            let line = value.as_ref().map(|v| format!("{key}: {v}{eol}"));
            doc.set_field(key, line);
        }
        let baseline = fields.into_iter().map(|(_, v)| v).collect();
        Ok((doc, baseline))
    }
}

/// Legacy fallback: the file name without `.md` as the ID, when it is a valid Ticket ID.
fn stem_id(path: &Path) -> Option<TicketId> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| TicketId::parse(stem).ok())
}

fn state_of(r: &Reader<'_>) -> Result<State> {
    if let Some(s) = r.text("state")? {
        return State::parse(&s)
            .ok_or_else(|| r.error("state", "expected `Not Started`, `In Progress` or `Done`"));
    }
    Ok(r.text("status")?
        .as_deref()
        .map_or(State::NotStarted, legacy_state))
}
