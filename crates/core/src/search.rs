//! Full-text search over past Sessions (`docs/FORMATS.md`, "Search index"). The index is derived
//! from the event logs and the agent's transcripts and is its own file, so deleting it loses
//! nothing. It holds no tool output, file contents or thinking.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::activity::{ActivityKind, ActivityTracker, PathCtx};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{Entry, HookKind, KilnEvent, read_from};
use crate::index::{Index, is_damaged, lock_for_open, workspace_hash};
use crate::session::{Binding, SessionRecord, workspace_key_of};
use crate::workspace::Workspace;

/// Bump when the schema changes. An older index is emptied and rebuilt; a newer one is left
/// alone, so an older Kiln never wipes it.
pub const SCHEMA_VERSION: u32 = 1;

/// The most text one row holds.
const MAX_PIECE: usize = 8 * 1024;
/// How much of a transcript one transaction takes.
const BATCH_BYTES: u64 = 4 * 1024 * 1024;
/// How far a transcript line may lie outside its Session's time and still count as its own.
const SLACK_MS: i64 = 60_000;
const EXCERPTS: usize = 3;
/// Marks around a match in a snippet; control characters are never stored.
const OPEN: char = '\u{2}';
const CLOSE: char = '\u{3}';

const LOG: i64 = 0;
const TRANSCRIPT: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    ticket TEXT,
    logged_ticket TEXT,
    title TEXT,
    cwd TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    ended_at INTEGER
);
CREATE TABLE files (
    session TEXT NOT NULL,
    path TEXT NOT NULL,
    source INTEGER NOT NULL,
    offset INTEGER NOT NULL,
    foreign_ws INTEGER NOT NULL,
    PRIMARY KEY (session, path)
);
CREATE TABLE pieces (
    rowid INTEGER PRIMARY KEY,
    session TEXT NOT NULL,
    source TEXT NOT NULL,
    kind TEXT NOT NULL,
    at INTEGER NOT NULL,
    text TEXT NOT NULL
);
CREATE INDEX pieces_session ON pieces (session, kind);
CREATE VIRTUAL TABLE pieces_fts USING fts5 (
    text, content = 'pieces', content_rowid = 'rowid',
    tokenize = 'unicode61 remove_diacritics 2', prefix = '2 3'
);
INSERT INTO pieces_fts (pieces_fts, rank) VALUES ('secure-delete', 1);
CREATE TRIGGER pieces_added AFTER INSERT ON pieces BEGIN
    INSERT INTO pieces_fts (rowid, text) VALUES (new.rowid, new.text);
END;
CREATE TRIGGER pieces_removed AFTER DELETE ON pieces BEGIN
    INSERT INTO pieces_fts (pieces_fts, rowid, text) VALUES ('delete', old.rowid, old.text);
END;
";

/// What a row of the index is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceKind {
    Prompt,
    Reply,
    Command,
    File,
    /// The Session's Ticket ID and title.
    Ticket,
}

impl PieceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Reply => "reply",
            Self::Command => "command",
            Self::File => "file",
            Self::Ticket => "ticket",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Prompt,
            Self::Reply,
            Self::Command,
            Self::File,
            Self::Ticket,
        ]
        .into_iter()
        .find(|k| k.as_str() == text)
    }
}

/// Ticket bindings and titles as the ticket index knows them now.
#[derive(Debug, Clone, Default)]
pub struct TicketNames {
    /// Session ID to the ID it is bound to (`None`: Scratch).
    bound: HashMap<String, Option<String>>,
    /// Lowercase Ticket or External ticket ID to its title.
    titles: HashMap<String, String>,
}

impl TicketNames {
    pub fn from_index(index: &Index) -> Result<Self> {
        let mut names = Self::default();
        for s in index.sessions()? {
            names
                .bound
                .insert(s.id.clone(), s.binding.id().map(str::to_owned));
        }
        for e in index.externals()? {
            if let Some(title) = e.title {
                names.titles.insert(e.id.to_lowercase(), title);
            }
        }
        for t in index.list(&Default::default())? {
            names
                .titles
                .insert(t.id.to_string().to_lowercase(), t.title);
        }
        Ok(names)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    /// What the user typed: each word must occur, the last one as a beginning, quotes keep a
    /// phrase together.
    pub text: String,
    pub ticket: Option<String>,
    pub kind: Option<PieceKind>,
    /// The most Sessions returned.
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    pub kind: PieceKind,
    pub at: OffsetDateTime,
    pub text: String,
    /// Byte ranges of `text` that matched.
    pub marks: Vec<(usize, usize)>,
}

/// One Session with a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub session: String,
    pub ticket: Option<String>,
    pub title: Option<String>,
    pub cwd: String,
    pub started_at: OffsetDateTime,
    /// Best match first, at most three.
    pub excerpts: Vec<Excerpt>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub hits: Vec<Hit>,
    /// False while older Sessions are still being read.
    pub complete: bool,
}

/// `<data dir>/search/<workspace hash>.sqlite`.
pub fn search_path(ws: &Workspace, dirs: &Dirs) -> PathBuf {
    dirs.search_dir()
        .join(format!("{}.sqlite", workspace_hash(ws)))
}

/// `(session, path, source, offset, foreign)`.
type FileRow = (String, String, i64, u64, bool);

pub struct SearchIndex {
    conn: Connection,
    /// The Workspace key Sessions are matched on.
    key: String,
}

fn ms(t: OffsetDateTime) -> i64 {
    i64::try_from(t.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

fn from_ms(v: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(v) * 1_000_000)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// Cuts to [`MAX_PIECE`] bytes and blanks control characters.
fn clean(text: &str) -> String {
    let mut end = text.len().min(MAX_PIECE);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end]
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn add(
    tx: &Transaction<'_>,
    session: &str,
    source: &str,
    kind: PieceKind,
    at: i64,
    text: &str,
) -> Result<()> {
    let text = clean(text);
    if !text.is_empty() {
        tx.prepare_cached(
            "INSERT INTO pieces (session, source, kind, at, text) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![session, source, kind.as_str(), at, text])?;
    }
    Ok(())
}

/// Removes the rows one file gave and starts it over.
fn forget_file(tx: &Transaction<'_>, session: &str, path: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM pieces WHERE session = ?1 AND source = ?2",
        [session, path],
    )?;
    tx.execute(
        "UPDATE files SET offset = 0 WHERE session = ?1 AND path = ?2",
        [session, path],
    )?;
    Ok(())
}

fn stored_offset(tx: &Transaction<'_>, session: &str, path: &str) -> Result<u64> {
    let offset: Option<i64> = tx
        .query_row(
            "SELECT offset FROM files WHERE session = ?1 AND path = ?2",
            [session, path],
            |r| r.get(0),
        )
        .optional()?;
    Ok(offset.and_then(|o| u64::try_from(o).ok()).unwrap_or(0))
}

fn set_offset(
    tx: &Transaction<'_>,
    session: &str,
    path: &str,
    source: i64,
    offset: u64,
    foreign: bool,
) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO files (session, path, source, offset, foreign_ws)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            session,
            path,
            source,
            i64::try_from(offset).unwrap_or(i64::MAX),
            foreign
        ],
    )?;
    Ok(())
}

/// Takes what is new in one event log.
fn read_log_batch(tx: &Transaction<'_>, key: &str, id: &str, path: &Path) -> Result<()> {
    let name = path.to_string_lossy().into_owned();
    let len = fs::metadata(path).map_or(0, |m| m.len());
    let mut offset = stored_offset(tx, id, &name)?;
    if len < offset {
        forget_file(tx, id, &name)?;
        tx.execute("DELETE FROM sessions WHERE id = ?1", [id])?;
        offset = 0;
    }
    let tail = read_from(path, offset)?;
    let mut cwd: Option<String> = tx
        .query_row("SELECT cwd FROM sessions WHERE id = ?1", [id], |r| r.get(0))
        .optional()?;
    if cwd.is_none() {
        let Some(start) = tail.records.first().and_then(SessionRecord::from_started) else {
            return Ok(());
        };
        if start.workspace != key {
            return set_offset(tx, id, &name, LOG, tail.next_offset, true);
        }
        tx.execute(
            "INSERT INTO sessions (id, ticket, logged_ticket, cwd, started_at)
             VALUES (?1, ?2, ?2, ?3, ?4)",
            params![id, start.binding.id(), start.cwd, ms(start.started_at)],
        )?;
        cwd = Some(start.cwd);
    }
    let cwd = cwd.unwrap_or_default();
    let mut activity = ActivityTracker::new(PathCtx::new(&cwd, &cwd));
    for rec in &tail.records {
        let at = ms(rec.ts);
        match &rec.entry {
            Entry::Kiln(KilnEvent::SessionRebound { binding }) => {
                tx.execute(
                    "UPDATE sessions SET logged_ticket = ?2 WHERE id = ?1",
                    params![id, Binding::id(binding)],
                )?;
            }
            Entry::Kiln(
                KilnEvent::SessionEnded { .. }
                | KilnEvent::TerminalExited { .. }
                | KilnEvent::TerminalClosed
                | KilnEvent::StartFailed { .. },
            ) => {
                tx.execute(
                    "UPDATE sessions SET ended_at = coalesce(ended_at, ?2) WHERE id = ?1",
                    params![id, at],
                )?;
            }
            Entry::Kiln(_) => {}
            Entry::Hook(h) => {
                activity.push(rec);
                if !h.subagent
                    && let Some(t) = h.raw.get("transcript_path").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    tx.execute(
                        "INSERT OR IGNORE INTO files (session, path, source, offset, foreign_ws)
                         VALUES (?1, ?2, ?3, 0, 0)",
                        params![id, t, TRANSCRIPT],
                    )?;
                }
                match &h.kind {
                    HookKind::UserPrompt { text } if !h.subagent => {
                        add(tx, id, &name, PieceKind::Prompt, at, text)?;
                    }
                    HookKind::PreTool { input, .. } => {
                        if let Some(command) = input.get("command").and_then(Value::as_str) {
                            add(tx, id, &name, PieceKind::Command, at, command)?;
                        }
                    }
                    HookKind::Stop if !h.subagent => {
                        if let Some(text) =
                            h.raw.get("last_assistant_message").and_then(Value::as_str)
                        {
                            add(tx, id, &name, PieceKind::Reply, at, text)?;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    for e in activity.entries() {
        let Some(file) = e.path.as_deref() else {
            continue;
        };
        if e.kind == ActivityKind::Searched {
            continue;
        }
        let known = tx
            .prepare_cached(
                "SELECT 1 FROM pieces WHERE session = ?1 AND kind = 'file' AND text = ?2",
            )?
            .exists(params![id, clean(file)])?;
        if !known {
            add(tx, id, &name, PieceKind::File, ms(e.ts), file)?;
        }
    }
    set_offset(tx, id, &name, LOG, tail.next_offset, false)
}

/// The text a main-agent transcript line says, with its time. Thinking and tool blocks are left
/// out.
fn reply_of(line: &[u8]) -> Option<(Option<i64>, Vec<String>)> {
    let has = |needle: &[u8]| line.windows(needle.len()).any(|w| w == needle);
    if !has(b"\"assistant\"") || !has(b"\"text\"") {
        return None;
    }
    let v: Value = serde_json::from_slice(line.trim_ascii()).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("assistant")
        || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let at = v
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
        .map(ms);
    let texts = v
        .get("message")?
        .get("content")?
        .as_array()?
        .iter()
        .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    Some((at, texts))
}

/// Takes up to [`BATCH_BYTES`] of a transcript. True when whole lines remain.
///
/// At `Err(e) if e.kind() == ErrorKind::NotFound =>`: Claude Code removed it: its rows go too.
///
/// At `let own = at`: A resumed conversation shares its file with the Sessions before it.
fn read_transcript_batch(tx: &Transaction<'_>, id: &str, path: &str) -> Result<bool> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            forget_file(tx, id, path)?;
            return Ok(false);
        }
        Err(_) => return Ok(false),
    };
    let Ok(meta) = file.metadata() else {
        return Ok(false);
    };
    if !meta.is_file() {
        return Ok(false);
    }
    let mut offset = stored_offset(tx, id, path)?;
    if meta.len() < offset {
        forget_file(tx, id, path)?;
        offset = 0;
    }
    if meta.len() == offset {
        return Ok(false);
    }
    let Some((from, to)) = tx
        .query_row(
            "SELECT started_at, ended_at FROM sessions WHERE id = ?1",
            [id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
        )
        .optional()?
    else {
        return Ok(false);
    };
    let io = |e| Error::io("read", Path::new(path), e);
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(offset)).map_err(io)?;
    let start = offset;
    let mut line = Vec::new();
    let more = loop {
        line.clear();
        reader.read_until(b'\n', &mut line).map_err(io)?;
        if line.last() != Some(&b'\n') {
            break false;
        }
        offset += line.len() as u64;
        if let Some((at, texts)) = reply_of(&line) {
            let own = at
                .is_none_or(|at| at >= from - SLACK_MS && to.is_none_or(|to| at <= to + SLACK_MS));
            if own {
                for text in texts {
                    add(tx, id, path, PieceKind::Reply, at.unwrap_or(from), &text)?;
                }
            }
        }
        if offset - start >= BATCH_BYTES {
            break true;
        }
    };
    set_offset(tx, id, path, TRANSCRIPT, offset, false)?;
    Ok(more)
}

fn prepare(conn: &Connection) -> rusqlite::Result<Option<u32>> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "secure_delete", true)?;
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table'",
        [],
        |r| r.get(0),
    )?;
    if tables == 0 {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)",
            [SCHEMA_VERSION.to_string()],
        )?;
        tx.commit()?;
        return Ok(Some(SCHEMA_VERSION));
    }
    let version: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(version.and_then(|v| v.parse().ok()))
}

/// Empties the database in place (other connections may have it open) and creates the schema.
fn reset(conn: &Connection) -> Result<()> {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, true)?;
    let emptied = conn.execute_batch("VACUUM");
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, false)?;
    emptied?;
    prepare(conn)?;
    Ok(())
}

impl SearchIndex {
    /// Opens or creates the Workspace's search index. A corrupt or older one is emptied; one made
    /// by a newer Kiln is refused and left as it is.
    pub fn open(ws: &Workspace, dirs: &Dirs) -> Result<Self> {
        let path = search_path(ws, dirs);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
        }
        let _lock = lock_for_open(&path)?;
        let conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(10))?;
        match prepare(&conn) {
            Ok(Some(SCHEMA_VERSION)) => {}
            Ok(Some(v)) if v > SCHEMA_VERSION => {
                return Err(Error::Index(format!(
                    "{} was made by a newer Kiln; update Kiln to search",
                    path.display()
                )));
            }
            Ok(_) => reset(&conn)?,
            Err(e) if is_damaged(&e) => reset(&conn)?,
            Err(e) => return Err(e.into()),
        }
        Ok(Self {
            conn,
            key: workspace_key_of(ws),
        })
    }

    /// Empties the index; the next [`SearchIndex::sync`] reads everything again.
    pub fn clear(&mut self) -> Result<()> {
        reset(&self.conn)
    }

    fn set_complete(&self, complete: bool) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('complete', ?1)",
            [if complete { "1" } else { "0" }],
        )?;
        Ok(())
    }

    fn complete(&self) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'complete'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .as_deref()
            == Some("1"))
    }

    fn write(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    /// Every file read so far.
    fn files(&self) -> Result<Vec<FileRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT session, path, source, offset, foreign_ws FROM files")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                u64::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                r.get(4)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Reads what is new, one batch per transaction, newest files first. Blocks, so call it off
    /// the UI thread; `stop` is asked between batches. What is in can be searched meanwhile
    /// through another [`SearchIndex`].
    ///
    /// At `if let Ok(meta) = fs::metadata(entry.path())`: Read through the path: a directory
    /// entry's size is stale on Windows.
    ///
    /// At `if read_log_batch(&tx, &key, id, path).is_ok()`: A log that cannot be read is left for
    /// the next time.
    ///
    /// At `Err(_) if offset == 0 => None`: Gone: only worth a write when something of it was read.
    pub fn sync(
        &mut self,
        dirs: &Dirs,
        names: &TicketNames,
        stop: &dyn Fn() -> bool,
    ) -> Result<()> {
        let mut logs: Vec<(SystemTime, String, PathBuf, u64)> = Vec::new();
        match fs::read_dir(dirs.events_dir()) {
            Ok(read) => {
                for entry in read.flatten() {
                    let file = entry.file_name().to_string_lossy().into_owned();
                    let Some(id) = file.strip_suffix(".jsonl") else {
                        continue;
                    };
                    if let Ok(meta) = fs::metadata(entry.path()) {
                        let at = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                        logs.push((at, id.to_owned(), entry.path(), meta.len()));
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io("read", dirs.events_dir(), e)),
        }
        logs.sort_by_key(|l| Reverse(l.0));
        let known = self.files()?;
        let present: HashSet<&str> = logs.iter().map(|l| l.1.as_str()).collect();
        let gone: HashSet<&str> = known
            .iter()
            .filter(|f| f.2 == LOG && !present.contains(f.0.as_str()))
            .map(|f| f.0.as_str())
            .collect();
        if !gone.is_empty() {
            let tx = self.write()?;
            for id in &gone {
                for table in ["pieces", "files"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE session = ?1"), [id])?;
                }
                tx.execute("DELETE FROM sessions WHERE id = ?1", [id])?;
            }
            tx.commit()?;
        }

        let offsets: HashMap<(&str, i64), (u64, bool)> = known
            .iter()
            .filter(|f| f.2 == LOG)
            .map(|f| ((f.0.as_str(), f.2), (f.3, f.4)))
            .collect();
        logs.retain(|l| {
            offsets
                .get(&(l.1.as_str(), LOG))
                .is_none_or(|&(offset, foreign)| !foreign && offset != l.3)
        });
        if !logs.is_empty() {
            self.set_complete(false)?;
        }
        let key = self.key.clone();
        for (_, id, path, _) in &logs {
            if stop() {
                return Ok(());
            }
            let tx = self.write()?;
            if read_log_batch(&tx, &key, id, path).is_ok() {
                tx.commit()?;
            }
        }
        self.name_sessions(names)?;

        let mut transcripts: Vec<(Option<SystemTime>, String, String, u64)> = self
            .files()?
            .into_iter()
            .filter(|f| f.2 == TRANSCRIPT)
            .filter_map(|(id, path, _, offset, _)| match fs::metadata(&path) {
                Ok(m) if m.len() == offset => None,
                Ok(m) => Some((m.modified().ok(), id, path, offset)),
                Err(_) if offset == 0 => None,
                Err(_) => Some((None, id, path, offset)),
            })
            .collect();
        transcripts.sort_by_key(|t| Reverse(t.0));
        if !transcripts.is_empty() {
            self.set_complete(false)?;
        }
        for (_, id, path, _) in &transcripts {
            loop {
                if stop() {
                    return Ok(());
                }
                let tx = self.write()?;
                match read_transcript_batch(&tx, id, path) {
                    Ok(more) => {
                        tx.commit()?;
                        if !more {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        self.set_complete(true)
    }

    /// Brings every Session's Ticket row up to what the ticket index says now.
    fn name_sessions(&mut self, names: &TicketNames) -> Result<()> {
        type Row = (String, Option<String>, Option<String>, Option<String>, i64);
        let tx = self.write()?;
        let rows: Vec<Row> = tx
            .prepare("SELECT id, ticket, title, logged_ticket, started_at FROM sessions")?
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        for (id, ticket, title, logged, started) in rows {
            let now = names.bound.get(&id).cloned().unwrap_or(logged);
            let name = now
                .as_ref()
                .and_then(|t| names.titles.get(&t.to_lowercase()))
                .cloned();
            let has_row = tx
                .prepare_cached("SELECT 1 FROM pieces WHERE session = ?1 AND kind = 'ticket'")?
                .exists([&id])?;
            if now == ticket && name == title && has_row == now.is_some() {
                continue;
            }
            tx.execute(
                "UPDATE sessions SET ticket = ?2, title = ?3 WHERE id = ?1",
                params![id, now, name],
            )?;
            tx.execute(
                "DELETE FROM pieces WHERE session = ?1 AND kind = 'ticket'",
                [&id],
            )?;
            if let Some(ticket) = now {
                let text = format!("{ticket} {}", name.unwrap_or_default());
                add(&tx, &id, "", PieceKind::Ticket, started, &text)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// At `let mut found: Vec<(f64, i64, String, Vec<i64>)> …`: (score, started_at, session, its
    /// best rows)
    ///
    /// At `if found[i].3.len() < EXCERPTS * 3`: A few spare rows: the same text can be in the log
    /// and in the transcript.
    pub fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let mut out = SearchResults {
            hits: Vec::new(),
            complete: self.complete()?,
        };
        let Some(expr) = match_expr(&query.text) else {
            return Ok(out);
        };
        let mut found: Vec<(f64, i64, String, Vec<i64>)> = Vec::new();
        let mut at_of: HashMap<String, usize> = HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT p.rowid, p.session, bm25(pieces_fts), s.started_at
             FROM pieces_fts
             JOIN pieces p ON p.rowid = pieces_fts.rowid
             JOIN sessions s ON s.id = p.session
             WHERE pieces_fts MATCH ?1
               AND (?2 IS NULL OR p.kind = ?2)
               AND (?3 IS NULL OR s.ticket = ?3 COLLATE NOCASE)
             ORDER BY bm25(pieces_fts), p.at DESC",
        )?;
        let mut rows = stmt.query(params![
            expr,
            query.kind.map(PieceKind::as_str),
            query.ticket
        ])?;
        while let Some(r) = rows.next()? {
            let (row, session): (i64, String) = (r.get(0)?, r.get(1)?);
            let i = match at_of.get(&session) {
                Some(&i) => i,
                None => {
                    at_of.insert(session.clone(), found.len());
                    found.push((r.get(2)?, r.get(3)?, session, Vec::new()));
                    found.len() - 1
                }
            };
            if found[i].3.len() < EXCERPTS * 3 {
                found[i].3.push(row);
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        found.truncate(query.limit);

        let mut excerpt = self.conn.prepare(
            "SELECT p.kind, p.at, snippet(pieces_fts, 0, ?3, ?4, '…', 16)
             FROM pieces_fts JOIN pieces p ON p.rowid = pieces_fts.rowid
             WHERE pieces_fts MATCH ?1 AND pieces_fts.rowid = ?2",
        )?;
        for (_, started, session, matched) in found {
            let mut excerpts: Vec<Excerpt> = Vec::new();
            for row in matched {
                if excerpts.len() == EXCERPTS {
                    break;
                }
                let one = excerpt
                    .query_row(
                        params![expr, row, OPEN.to_string(), CLOSE.to_string()],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, i64>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((kind, at, snippet)) = one else {
                    continue;
                };
                let Some(kind) = PieceKind::parse(&kind) else {
                    continue;
                };
                let (text, marks) = unmark(&snippet);
                if excerpts.iter().all(|e| e.text != text) {
                    excerpts.push(Excerpt {
                        kind,
                        at: from_ms(at),
                        text,
                        marks,
                    });
                }
            }
            let (ticket, title, cwd) = self.conn.query_row(
                "SELECT ticket, title, cwd FROM sessions WHERE id = ?1",
                [&session],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            out.hits.push(Hit {
                session,
                ticket,
                title,
                cwd,
                started_at: from_ms(started),
                excerpts,
            });
        }
        Ok(out)
    }
}

/// Takes the marks out of a snippet and puts it on one line.
fn unmark(snippet: &str) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(snippet.len());
    let mut marks = Vec::new();
    let mut open = 0;
    for c in snippet.chars() {
        match c {
            OPEN => open = text.len(),
            CLOSE => marks.push((open, text.len())),
            '\n' | '\t' => text.push(' '),
            c => text.push(c),
        }
    }
    (text, marks)
}

/// The FTS5 expression for what the user typed, with every word quoted so that none of their
/// syntax reaches SQLite. `None` when there is nothing to look for.
///
/// At `let mut terms: Vec<(&str, bool)> = Vec::new();`: (words, was a closed quoted phrase)
fn match_expr(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut terms: Vec<(&str, bool)> = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        if let Some(quoted) = rest.strip_prefix('"') {
            let (term, after, closed) = match quoted.split_once('"') {
                Some((term, after)) => (term, after, true),
                None => (quoted, "", false),
            };
            terms.push((term, closed));
            rest = after.trim_start();
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '"')
                .unwrap_or(rest.len());
            terms.push((&rest[..end], false));
            rest = rest[end..].trim_start();
        }
    }
    terms.retain(|(term, _)| term.chars().any(char::is_alphanumeric));
    let last = terms.len().checked_sub(1)?;
    Some(
        terms
            .iter()
            .enumerate()
            .map(|(i, (term, closed))| {
                let star = if i == last && !closed { "*" } else { "" };
                format!("\"{term}\"{star}")
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[cfg(test)]
mod tests;
