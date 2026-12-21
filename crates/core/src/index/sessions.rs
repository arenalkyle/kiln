//! Sessions in the index: derived from the spool files in `<data>/events/`, tailed by byte
//! offset, rebuildable at any time.

use std::collections::HashMap;
use std::fs;

use rusqlite::{OptionalExtension, Row, params};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::Index;
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::read_from;
use crate::session::{Binding, Detector, SessionRecord, SessionState, workspace_key_of};
use crate::settings::ExternalPrefix;

/// What a Session sync did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SessionSyncReport {
    /// Sessions of this Workspace created or advanced.
    pub updated: usize,
    /// Sessions dropped because their log is gone.
    pub removed: usize,
}

impl SessionSyncReport {
    pub fn changed(&self) -> bool {
        self.updated + self.removed > 0
    }
}

const COLUMNS: &str = "id, state, binding, workspace, cwd, agent, branch, terminal, started_at, \
    last_event_at, ended_at, end_reason, exit_code, agent_session, events, subagent_events, \
    prompts, tools, skipped_lines";

fn fmt_ts(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

fn bad(what: &str, text: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        format!("bad {what} {text:?}").into(),
    )
}

fn parse_ts(text: &str) -> rusqlite::Result<OffsetDateTime> {
    OffsetDateTime::parse(text, &Rfc3339).map_err(|_| bad("time", text))
}

fn count(r: &Row<'_>, i: usize) -> rusqlite::Result<u64> {
    Ok(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0))
}

fn from_row(r: &Row<'_>) -> rusqlite::Result<SessionRecord> {
    let state: String = r.get(1)?;
    let binding: String = r.get(2)?;
    let started: String = r.get(8)?;
    let opt_ts = |i: usize| -> rusqlite::Result<Option<OffsetDateTime>> {
        r.get::<_, Option<String>>(i)?
            .as_deref()
            .map(parse_ts)
            .transpose()
    };
    Ok(SessionRecord {
        id: r.get(0)?,
        state: SessionState::parse(&state).ok_or_else(|| bad("state", &state))?,
        binding: serde_json::from_str(&binding)
            .ok()
            .and_then(|v| Binding::from_json(&v))
            .ok_or_else(|| bad("binding", &binding))?,
        workspace: r.get(3)?,
        cwd: r.get(4)?,
        agent: r.get(5)?,
        branch: r.get(6)?,
        terminal: r
            .get::<_, Option<i64>>(7)?
            .and_then(|t| u64::try_from(t).ok()),
        started_at: parse_ts(&started)?,
        last_event_at: opt_ts(9)?,
        ended_at: opt_ts(10)?,
        end_reason: r.get(11)?,
        exit_code: r
            .get::<_, Option<i64>>(12)?
            .and_then(|c| u32::try_from(c).ok()),
        agent_session: r.get(13)?,
        events: count(r, 14)?,
        subagent_events: count(r, 15)?,
        prompts: count(r, 16)?,
        tools: count(r, 17)?,
        skipped_lines: count(r, 18)?,
    })
}

fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn save(tx: &rusqlite::Transaction<'_>, s: &SessionRecord) -> Result<()> {
    tx.execute(
        &format!(
            "INSERT OR REPLACE INTO sessions ({COLUMNS}) VALUES
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)"
        ),
        params![
            s.id,
            s.state.as_str(),
            s.binding.to_json().to_string(),
            s.workspace,
            s.cwd,
            s.agent,
            s.branch,
            s.terminal.map(int),
            fmt_ts(s.started_at),
            s.last_event_at.map(fmt_ts),
            s.ended_at.map(fmt_ts),
            s.end_reason,
            s.exit_code.map(i64::from),
            s.agent_session,
            int(s.events),
            int(s.subagent_events),
            int(s.prompts),
            int(s.tools),
            int(s.skipped_lines),
        ],
    )?;
    Ok(())
}

impl Index {
    /// Reads new spool lines and updates the Sessions of this Workspace. Logs whose first line
    /// names another Workspace are remembered and skipped. `prefixes` are the Settings External
    /// ticket prefixes used to bind Scratch Sessions.
    pub fn sync_sessions(
        &mut self,
        dirs: &Dirs,
        prefixes: &[ExternalPrefix],
    ) -> Result<SessionSyncReport> {
        let detector = Detector::new(prefixes);
        let key = workspace_key_of(&self.ws);
        let mut files: HashMap<String, std::path::PathBuf> = HashMap::new();
        if let Ok(read) = fs::read_dir(dirs.events_dir()) {
            for entry in read.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Some(id) = name.strip_suffix(".jsonl") {
                    files.insert(id.to_owned(), entry.path());
                }
            }
        }
        let mut stored: HashMap<String, (i64, bool)> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, offset, foreign_ws FROM session_files")?;
            for row in stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (r.get::<_, i64>(1)?, r.get::<_, i64>(2)? != 0),
                ))
            })? {
                let (id, v) = row?;
                stored.insert(id, v);
            }
        }
        let mut report = SessionSyncReport::default();
        let tx = self.conn.transaction()?;
        for id in stored.keys().filter(|id| !files.contains_key(*id)) {
            report.removed +=
                usize::from(tx.execute("DELETE FROM sessions WHERE id = ?1", [id])? > 0);
            tx.execute("DELETE FROM session_files WHERE id = ?1", [id])?;
        }
        for (id, path) in &files {
            let (mut offset, foreign) = stored.get(id).copied().unwrap_or((0, false));
            if foreign {
                continue;
            }
            let len = fs::metadata(path).map_or(0, |m| m.len());
            let mut record: Option<SessionRecord> = tx
                .query_row(
                    &format!("SELECT {COLUMNS} FROM sessions WHERE id = ?1"),
                    [id],
                    from_row,
                )
                .optional()?;
            if len < u64::try_from(offset).unwrap_or(0) {
                // The log shrank: start over.
                offset = 0;
                record = None;
            }
            if len == u64::try_from(offset).unwrap_or(0) {
                continue;
            }
            let tail = read_from(path, u64::try_from(offset).unwrap_or(0))?;
            let mut is_foreign = false;
            for rec in &tail.records {
                match &mut record {
                    None => match SessionRecord::from_started(rec) {
                        Some(s) if s.workspace == key => record = Some(s),
                        _ => {
                            is_foreign = true;
                            break;
                        }
                    },
                    Some(s) => s.apply(rec, &detector),
                }
            }
            if let Some(s) = &mut record
                && !is_foreign
            {
                s.skipped_lines += tail.skipped as u64;
                save(&tx, s)?;
                report.updated += 1;
            }
            let advanced = int(tail.next_offset);
            if is_foreign || record.is_some() || tail.next_offset > 0 {
                tx.execute(
                    "INSERT OR REPLACE INTO session_files (id, offset, foreign_ws) VALUES (?1, ?2, ?3)",
                    params![id, advanced, i64::from(is_foreign)],
                )?;
            }
        }
        tx.commit()?;
        Ok(report)
    }

    /// Drops every Session and re-reads all spool files.
    pub fn rebuild_sessions(
        &mut self,
        dirs: &Dirs,
        prefixes: &[ExternalPrefix],
    ) -> Result<SessionSyncReport> {
        self.conn
            .execute_batch("DELETE FROM sessions; DELETE FROM session_files;")?;
        self.sync_sessions(dirs, prefixes)
    }

    /// Sessions of this Workspace, newest first.
    pub fn sessions(&self) -> Result<Vec<SessionRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM sessions WHERE workspace = ?1 ORDER BY id DESC"
        ))?;
        let key = workspace_key_of(&self.ws);
        let rows = stmt.query_map([key], from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The Session whose ID is `text` or its unique prefix.
    pub fn session(&self, text: &str) -> Result<SessionRecord> {
        let text = text.trim();
        let mut found: Vec<SessionRecord> = self
            .sessions()?
            .into_iter()
            .filter(|s| s.id == text)
            .collect();
        if found.is_empty() {
            found = self
                .sessions()?
                .into_iter()
                .filter(|s| !text.is_empty() && s.id.starts_with(text))
                .collect();
        }
        match found.len() {
            0 => Err(Error::SessionNotFound(text.to_owned())),
            1 => Ok(found.remove(0)),
            _ => Err(Error::AmbiguousSessionId {
                text: text.to_owned(),
                matches: found.into_iter().map(|s| s.id).collect(),
            }),
        }
    }
}
