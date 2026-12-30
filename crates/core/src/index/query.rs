//! Index queries. Results are sorted by Ticket ID (prefix, then numbers).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use rusqlite::{Row, params_from_iter};
use time::OffsetDateTime;

use super::{Index, scan};
use crate::error::{Error, Result};
use crate::ticket::{Priority, State, TicketId, nearest_repo};

/// One indexed Ticket (frontmatter summary; the body and comments stay in the file).
#[derive(Debug, Clone, PartialEq)]
pub struct IndexedTicket {
    pub id: TicketId,
    pub title: String,
    pub state: State,
    pub priority: Option<Priority>,
    pub labels: Vec<String>,
    pub parent: Option<TicketId>,
    pub created: OffsetDateTime,
    pub updated: OffsetDateTime,
    pub closed: Option<OffsetDateTime>,
    /// Absolute path of the Ticket file.
    pub path: PathBuf,
}

/// Filters for [`Index::list`].
#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    pub state: Option<State>,
    pub label: Option<String>,
    /// Done Tickets are listed only when closed (else updated) within this many days of `now`.
    /// `None` lists every Done Ticket.
    pub done_within_days: Option<u32>,
    /// Reference time for the retention window; the current time when `None`.
    pub now: Option<OffsetDateTime>,
}

const COLUMNS: &str =
    "t.path, t.id, t.title, t.state, t.priority, t.parent, t.created, t.updated, t.closed";

fn time_of(secs: i64) -> rusqlite::Result<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(secs).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Integer, Box::new(e))
    })
}

fn bad(what: &str, text: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        format!("bad {what} {text:?}").into(),
    )
}

impl Index {
    fn row(&self, r: &Row<'_>) -> rusqlite::Result<IndexedTicket> {
        let path: String = r.get(0)?;
        let id: String = r.get(1)?;
        let state: String = r.get(3)?;
        let priority: Option<String> = r.get(4)?;
        let parent: Option<String> = r.get(5)?;
        let closed: Option<i64> = r.get(8)?;
        Ok(IndexedTicket {
            id: TicketId::parse(&id).map_err(|_| bad("ID", &id))?,
            title: r.get(2)?,
            state: State::parse(&state).ok_or_else(|| bad("state", &state))?,
            priority: priority.as_deref().and_then(Priority::parse),
            labels: Vec::new(),
            parent: parent.and_then(|p| TicketId::parse(&p).ok()),
            created: time_of(r.get(6)?)?,
            updated: time_of(r.get(7)?)?,
            closed: closed.map(time_of).transpose()?,
            path: self.ws.tickets_dir().join(path),
        })
    }

    fn select(&self, sql: &str, args: &[String]) -> Result<Vec<IndexedTicket>> {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params_from_iter(args), |r| self.row(r))?;
        let mut out = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        self.attach_labels(&mut out)?;
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    fn attach_labels(&self, tickets: &mut [IndexedTicket]) -> Result<()> {
        let mut by_path: HashMap<String, Vec<String>> = HashMap::new();
        let mut stmt = self
            .conn
            .prepare("SELECT path, label FROM labels ORDER BY rowid")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (path, label) = row?;
            by_path.entry(path).or_default().push(label);
        }
        for t in tickets {
            let name = t
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let Some(labels) = by_path.remove(&name) {
                t.labels = labels;
            }
        }
        Ok(())
    }

    /// Tickets matching `query`, sorted by ID.
    pub fn list(&self, query: &ListQuery) -> Result<Vec<IndexedTicket>> {
        let mut sql = format!("SELECT {COLUMNS} FROM tickets t WHERE 1 = 1");
        let mut args: Vec<String> = Vec::new();
        if let Some(state) = query.state {
            args.push(state.as_str().to_owned());
            sql.push_str(&format!(" AND t.state = ?{}", args.len()));
        }
        if let Some(label) = &query.label {
            args.push(label.clone());
            sql.push_str(&format!(
                " AND EXISTS (SELECT 1 FROM labels l WHERE l.path = t.path AND l.label = ?{})",
                args.len()
            ));
        }
        if let Some(days) = query.done_within_days {
            let now = query.now.unwrap_or_else(OffsetDateTime::now_utc);
            let cutoff = now.unix_timestamp() - i64::from(days) * 86_400;
            args.push(cutoff.to_string());
            sql.push_str(&format!(
                " AND (t.state != 'Done' OR COALESCE(t.closed, t.updated) >= CAST(?{} AS INTEGER))",
                args.len()
            ));
        }
        self.select(&sql, &args)
    }

    /// Ready Tickets: Not Started with no unfinished blocker. Agrees with [`crate::ticket::ready`].
    pub fn ready(&self) -> Result<Vec<IndexedTicket>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM tickets t WHERE t.state = 'Not Started' AND NOT EXISTS (
                SELECT 1 FROM edges e JOIN tickets b ON b.id = e.from_id
                WHERE e.kind = 'blocks' AND e.to_id = t.id AND b.state != 'Done')"
        );
        self.select(&sql, &[])
    }

    /// Tickets whose ID equals `text` (case-insensitive), or else start with it.
    pub fn find(&self, text: &str) -> Result<Vec<IndexedTicket>> {
        let exact = self.select(
            &format!("SELECT {COLUMNS} FROM tickets t WHERE t.id = ?1"),
            &[text.to_owned()],
        )?;
        if !exact.is_empty() {
            return Ok(exact);
        }
        let escaped = text
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        self.select(
            &format!("SELECT {COLUMNS} FROM tickets t WHERE t.id LIKE ?1 || '%' ESCAPE '\\'"),
            &[escaped],
        )
    }

    /// The one Ticket for `text` (exact ID, else unique prefix, case-insensitive).
    pub fn resolve(&self, text: &str) -> Result<IndexedTicket> {
        let mut found = self.find(text.trim())?;
        match found.len() {
            0 => Err(Error::TicketNotFound(text.to_owned())),
            1 => Ok(found.remove(0)),
            _ => Err(Error::AmbiguousTicketId {
                text: text.to_owned(),
                matches: found.iter().map(|t| t.id.to_string()).collect(),
            }),
        }
    }

    /// The `repo` of the Ticket `id`, or else of its nearest parent that has one, and the Ticket
    /// that names it (ADR-0020).
    pub fn repo_of(&self, id: &TicketId) -> Result<Option<(String, TicketId)>> {
        nearest_repo(id, |id| match self.resolve(&id.to_string()) {
            Ok(t) if t.id == *id => Ok(Some(t)),
            Ok(_) | Err(Error::TicketNotFound(_)) => Ok(None),
            Err(e) => Err(e),
        })
    }

    /// Direct children (Tickets whose `parent` is `id`).
    pub fn children(&self, id: &TicketId) -> Result<Vec<IndexedTicket>> {
        self.select(
            &format!("SELECT {COLUMNS} FROM tickets t WHERE t.parent = ?1"),
            &[id.to_string()],
        )
    }

    /// Ticket files with no rows: `sync` leaves out a file it cannot read or parse.
    pub(crate) fn unindexed(&self) -> Result<Vec<PathBuf>> {
        let mut stmt = self.conn.prepare("SELECT path FROM tickets")?;
        let stored = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<HashSet<String>>>()?;
        let dir = self.ws.tickets_dir();
        Ok(scan(&dir)?
            .into_iter()
            .filter(|f| !stored.contains(&f.name))
            .map(|f| dir.join(f.name))
            .collect())
    }

    /// Tickets that block `id` (any state), including legacy `blockedBy` entries.
    pub fn blockers(&self, id: &TicketId) -> Result<Vec<IndexedTicket>> {
        self.select(
            &format!(
                "SELECT {COLUMNS} FROM tickets t WHERE t.id IN
                 (SELECT from_id FROM edges WHERE kind = 'blocks' AND to_id = ?1)"
            ),
            &[id.to_string()],
        )
    }

    /// Tickets that `id` blocks.
    pub fn blocked_by(&self, id: &TicketId) -> Result<Vec<IndexedTicket>> {
        self.select(
            &format!(
                "SELECT {COLUMNS} FROM tickets t WHERE t.id IN
                 (SELECT to_id FROM edges WHERE kind = 'blocks' AND from_id = ?1)"
            ),
            &[id.to_string()],
        )
    }

    /// Every blocking edge as `(blocker, blocked)`, legacy `blockedBy` entries included. One query
    /// for views that need the whole graph (the ticket sidebar).
    pub fn blocking_edges(&self) -> Result<Vec<(TicketId, TicketId)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT from_id, to_id FROM edges WHERE kind = 'blocks'")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (from, to) = row?;
            if let (Ok(from), Ok(to)) = (TicketId::parse(&from), TicketId::parse(&to)) {
                out.push((from, to));
            }
        }
        Ok(out)
    }
}
