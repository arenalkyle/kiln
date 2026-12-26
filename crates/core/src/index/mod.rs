//! SQLite index over the Workspace's Ticket files (ADR-0002). Derived data only: deleting the
//! database loses nothing, the next `sync` rebuilds it from the markdown files.

mod externals;
mod query;
mod service;
mod sessions;
mod snapshots;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, params};

pub use externals::IndexedExternal;
pub use query::{IndexedTicket, ListQuery};
pub use service::IndexService;
pub use sessions::{SessionSyncReport, SyncOptions};
pub use snapshots::{PruneReport, SnapshotRow};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::ticket::{Renumbered, Ticket, renumber_duplicates};
use crate::workspace::Workspace;

/// Bump when the schema changes; an index with another version is emptied and rebuilt.
pub const SCHEMA_VERSION: u32 = 6;

/// Files modified this recently are always re-read: a same-size rewrite within the file system's
/// timestamp granularity would otherwise go unnoticed.
const RACY_WINDOW_NS: i64 = 2_000_000_000;

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE tickets (
    path TEXT PRIMARY KEY,
    id TEXT NOT NULL COLLATE NOCASE,
    title TEXT NOT NULL,
    state TEXT NOT NULL,
    priority TEXT,
    parent TEXT COLLATE NOCASE,
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL,
    closed INTEGER,
    mtime_ns INTEGER NOT NULL,
    size INTEGER NOT NULL
);
CREATE INDEX tickets_id ON tickets (id);
CREATE INDEX tickets_parent ON tickets (parent);
CREATE TABLE labels (
    path TEXT NOT NULL,
    label TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (path, label)
);
CREATE INDEX labels_label ON labels (label);
CREATE TABLE edges (
    owner TEXT NOT NULL,
    from_id TEXT NOT NULL COLLATE NOCASE,
    to_id TEXT NOT NULL COLLATE NOCASE,
    kind TEXT NOT NULL
);
CREATE INDEX edges_owner ON edges (owner);
CREATE INDEX edges_to ON edges (to_id, kind);
CREATE INDEX edges_from ON edges (from_id, kind);
CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    state TEXT NOT NULL,
    binding TEXT NOT NULL,
    workspace TEXT NOT NULL,
    cwd TEXT NOT NULL,
    agent TEXT NOT NULL,
    branch TEXT,
    terminal INTEGER,
    started_at TEXT NOT NULL,
    last_event_at TEXT,
    ended_at TEXT,
    end_reason TEXT,
    exit_code INTEGER,
    agent_session TEXT,
    events INTEGER NOT NULL,
    subagent_events INTEGER NOT NULL,
    prompts INTEGER NOT NULL,
    tools INTEGER NOT NULL,
    skipped_lines INTEGER NOT NULL,
    pid INTEGER,
    account TEXT
);
CREATE INDEX sessions_workspace ON sessions (workspace);
CREATE TABLE externals (
    path TEXT PRIMARY KEY,
    id TEXT NOT NULL COLLATE NOCASE,
    url TEXT NOT NULL,
    title TEXT,
    created INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    size INTEGER NOT NULL
);
CREATE INDEX externals_id ON externals (id);
CREATE TABLE snapshots (
    session TEXT NOT NULL,
    kind TEXT NOT NULL,
    repo TEXT NOT NULL,
    common TEXT NOT NULL,
    head TEXT,
    tree TEXT NOT NULL,
    commit_id TEXT NOT NULL,
    error TEXT,
    ts TEXT NOT NULL,
    PRIMARY KEY (session, kind)
);
CREATE TABLE session_files (
    id TEXT PRIMARY KEY,
    offset INTEGER NOT NULL,
    foreign_ws INTEGER NOT NULL
);
";

/// What a `sync` or `rebuild` did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// Tickets given a new ID because another file claimed the same one.
    pub renumbered: Vec<Renumbered>,
    /// Files that could not be parsed: `(file name, message)`. They are left out of the index.
    pub errors: Vec<(String, String)>,
    /// External ticket stubs added, changed or removed.
    pub externals: usize,
}

impl SyncReport {
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.removed + self.externals > 0 || !self.renumbered.is_empty()
    }
}

/// Stable 64-bit FNV-1a, used to name the per-Workspace database file.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// 16 hex digits of the hash of the canonical Workspace path: names the Workspace's index file
/// and keys its entries in `ticket_prefs.json`.
pub fn workspace_hash(ws: &Workspace) -> String {
    let root = fs::canonicalize(ws.root()).unwrap_or_else(|_| ws.root().to_path_buf());
    format!("{:016x}", fnv1a(&root.to_string_lossy()))
}

/// `<data dir>/index/<hash of canonical Workspace path>.sqlite`.
pub fn index_path(ws: &Workspace, dirs: &Dirs) -> PathBuf {
    dirs.data_dir()
        .join("index")
        .join(format!("{}.sqlite", workspace_hash(ws)))
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FileStat {
    name: String,
    mtime_ns: i64,
    size: i64,
}

pub(crate) fn scan(dir: &Path) -> Result<Vec<FileStat>> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io("read", dir, e)),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io("read", dir, e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !name.ends_with(".md") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_nanos()).ok())
            .unwrap_or(0);
        out.push(FileStat {
            name,
            mtime_ns,
            size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
        });
    }
    Ok(out)
}

fn now_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

/// Held while a database is checked, created, upgraded or reset, so that only one thread or
/// process does that at a time. The file is left in place; dropping the handle unlocks it.
pub(crate) fn lock_for_open(path: &Path) -> Result<fs::File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let name = PathBuf::from(name);
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&name)
        .map_err(|e| Error::io("open", &name, e))?;
    file.lock().map_err(|e| Error::io("lock", &name, e))?;
    Ok(file)
}

/// Opens (or creates) the database at `path`, emptying it when it is corrupt or has another
/// schema version.
///
/// The database files are never deleted or replaced: other threads and processes may have them
/// open, and on macOS and Linux a second database under the same `-shm` file truncates the memory
/// the first one has mapped (SIGBUS). A reset goes through SQLite and its locks instead.
///
/// At `Err(e) => return Err(e.into())`: Busy, disk full and the like say nothing about the content:
/// keep it.
fn open_db(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
    }
    let _lock = lock_for_open(path)?;
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    match prepare(&conn) {
        Ok(true) => {}
        Ok(false) => reset(&conn)?,
        Err(e) if is_damaged(&e) => reset(&conn)?,
        Err(e) => return Err(e.into()),
    }
    Ok(conn)
}

/// An error that only rebuilding the database gets rid of. `SQLITE_ERROR` (`Unknown`) is what a
/// missing or unexpected table or column reports.
pub(crate) fn is_damaged(error: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase, Unknown};
    let code = match error {
        rusqlite::Error::SqlInputError { error, .. } => Some(error.code),
        other => other.sqlite_error_code(),
    };
    matches!(code, Some(DatabaseCorrupt | NotADatabase | Unknown))
}

/// Empties the database in place (works on a corrupt one) and creates the schema.
fn reset(conn: &Connection) -> Result<()> {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, true)?;
    let emptied = conn.execute_batch("VACUUM");
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, false)?;
    emptied?;
    if !prepare(conn)? {
        return Err(Error::Index("could not rebuild the database".to_owned()));
    }
    Ok(())
}

/// Sets the database up for use, creating or upgrading the schema. False when it holds something
/// that has to be thrown away.
///
/// At `let tx = conn.unchecked_transaction()?;`: One transaction, so that a crash never leaves half
/// a schema.
///
/// At `let from = version.as_deref().unwrap_or("4");`: Older indexes are upgraded in place, keeping
/// the stored session offsets so old logs are not re-read: 5.2 added `sessions.pid` (3), 6.2 added
/// `externals` (4), 7.1 added `snapshots` (5), 51.1 added `sessions.account` (6).
fn prepare(conn: &Connection) -> rusqlite::Result<bool> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table'",
        [],
        |r| r.get(0),
    )?;
    let tx = conn.unchecked_transaction()?;
    if tables == 0 {
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('schema_version', ?1)",
            [SCHEMA_VERSION.to_string()],
        )?;
        tx.commit()?;
        return Ok(true);
    }
    let version: Option<String> = tx
        .query_row(
            "SELECT value FROM meta WHERE key = 'schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if matches!(version.as_deref(), Some("2" | "3" | "4" | "5")) {
        let from = version.as_deref().unwrap_or("5");
        tx.execute_batch("ALTER TABLE sessions ADD COLUMN account TEXT;")?;
        if from == "2" {
            tx.execute_batch("ALTER TABLE sessions ADD COLUMN pid INTEGER;")?;
        }
        if matches!(from, "2" | "3") {
            tx.execute_batch(
                "CREATE TABLE externals (
                    path TEXT PRIMARY KEY,
                    id TEXT NOT NULL COLLATE NOCASE,
                    url TEXT NOT NULL,
                    title TEXT,
                    created INTEGER NOT NULL,
                    mtime_ns INTEGER NOT NULL,
                    size INTEGER NOT NULL
                );
                CREATE INDEX externals_id ON externals (id);",
            )?;
        }
        if from != "5" {
            tx.execute_batch(
                "CREATE TABLE snapshots (
                    session TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    repo TEXT NOT NULL,
                    common TEXT NOT NULL,
                    head TEXT,
                    tree TEXT NOT NULL,
                    commit_id TEXT NOT NULL,
                    error TEXT,
                    ts TEXT NOT NULL,
                    PRIMARY KEY (session, kind)
                );",
            )?;
        }
        tx.execute(
            "UPDATE meta SET value = ?1 WHERE key = 'schema_version'",
            [SCHEMA_VERSION.to_string()],
        )?;
        tx.commit()?;
        return Ok(true);
    }
    if version.as_deref() != Some(&SCHEMA_VERSION.to_string()) {
        return Ok(false);
    }
    let check: String = tx.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    Ok(check == "ok")
}

pub struct Index {
    ws: Workspace,
    conn: Connection,
}

impl Index {
    /// Opens the index for `ws` in local app data. Call `sync` to bring it up to date.
    pub fn open(ws: &Workspace, dirs: &Dirs) -> Result<Self> {
        Self::open_at(ws, &index_path(ws, dirs))
    }

    pub fn open_at(ws: &Workspace, db_path: &Path) -> Result<Self> {
        Ok(Self {
            ws: ws.clone(),
            conn: open_db(db_path)?,
        })
    }

    pub fn workspace(&self) -> &Workspace {
        &self.ws
    }

    /// Drops everything and re-reads every Ticket file.
    pub fn rebuild(&mut self) -> Result<SyncReport> {
        self.conn.execute_batch(
            "DELETE FROM tickets; DELETE FROM labels; DELETE FROM edges; DELETE FROM externals;",
        )?;
        self.sync()
    }

    /// Re-reads only files whose size or modification time changed, drops rows of removed files,
    /// and renumbers duplicate IDs (rewriting the affected files) before returning.
    pub fn sync(&mut self) -> Result<SyncReport> {
        let mut total = SyncReport::default();
        for _ in 0..3 {
            let pass = self.apply_scan()?;
            total.added += pass.added;
            total.updated += pass.updated;
            total.removed += pass.removed;
            total.errors = pass.errors;
            if !self.has_duplicates()? {
                break;
            }
            let renumbered = renumber_duplicates(&self.ws)?;
            if renumbered.is_empty() {
                break;
            }
            total.renumbered.extend(renumbered);
        }
        total.externals = self.sync_externals()?;
        Ok(total)
    }

    fn has_duplicates(&self) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM tickets GROUP BY id HAVING COUNT(*) > 1 LIMIT 1",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    fn apply_scan(&mut self) -> Result<SyncReport> {
        let dir = self.ws.tickets_dir();
        let files = scan(&dir)?;
        let mut stored: HashMap<String, (i64, i64)> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT path, mtime_ns, size FROM tickets")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
            for row in rows {
                let (path, stat) = row?;
                stored.insert(path, stat);
            }
        }
        let now = now_ns();
        let present: HashSet<&str> = files.iter().map(|f| f.name.as_str()).collect();
        let mut report = SyncReport::default();
        let mut parsed: Vec<(&FileStat, Ticket)> = Vec::new();
        let mut stale: Vec<&str> = Vec::new();
        for file in &files {
            let known = stored.get(&file.name);
            let fresh = known == Some(&(file.mtime_ns, file.size))
                && now.saturating_sub(file.mtime_ns) > RACY_WINDOW_NS;
            if fresh {
                continue;
            }
            match Ticket::read(&dir.join(&file.name)) {
                Ok(ticket) => {
                    if known.is_some() {
                        report.updated += 1;
                    } else {
                        report.added += 1;
                    }
                    parsed.push((file, ticket));
                }
                Err(e) => {
                    report.errors.push((file.name.clone(), e.to_string()));
                    if known.is_some() {
                        stale.push(&file.name);
                    }
                }
            }
        }
        let removed: Vec<&str> = stored
            .keys()
            .map(String::as_str)
            .filter(|p| !present.contains(p))
            .collect();
        report.removed = removed.len();

        let tx = self.conn.transaction()?;
        for path in removed.iter().chain(stale.iter()) {
            delete_rows(&tx, path)?;
        }
        for (file, ticket) in &parsed {
            delete_rows(&tx, &file.name)?;
            insert_rows(&tx, file, ticket)?;
        }
        tx.commit()?;
        Ok(report)
    }
}

fn delete_rows(tx: &rusqlite::Transaction<'_>, path: &str) -> Result<()> {
    tx.execute("DELETE FROM tickets WHERE path = ?1", [path])?;
    tx.execute("DELETE FROM labels WHERE path = ?1", [path])?;
    tx.execute("DELETE FROM edges WHERE owner = ?1", [path])?;
    Ok(())
}

fn insert_rows(tx: &rusqlite::Transaction<'_>, file: &FileStat, t: &Ticket) -> Result<()> {
    let id = t.id.to_string();
    tx.execute(
        "INSERT INTO tickets (path, id, title, state, priority, parent, created, updated, closed, mtime_ns, size)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            file.name,
            id,
            t.title,
            t.state.as_str(),
            t.priority.map(|p| p.as_str()),
            t.parent.as_ref().map(ToString::to_string),
            t.created.unix_timestamp(),
            t.updated.unix_timestamp(),
            t.closed.map(|c| c.unix_timestamp()),
            file.mtime_ns,
            file.size,
        ],
    )?;
    for label in &t.labels {
        tx.execute(
            "INSERT OR IGNORE INTO labels (path, label) VALUES (?1, ?2)",
            params![file.name, label],
        )?;
    }
    let edge = |from: &str, to: &str, kind: &str| -> Result<()> {
        tx.execute(
            "INSERT INTO edges (owner, from_id, to_id, kind) VALUES (?1, ?2, ?3, ?4)",
            params![file.name, from, to, kind],
        )?;
        Ok(())
    };
    for blocked in &t.blocks {
        edge(&id, &blocked.to_string(), "blocks")?;
    }
    for blocker in &t.legacy_blocked_by {
        edge(&blocker.to_string(), &id, "blocks")?;
    }
    if let Some(parent) = &t.parent {
        edge(&id, &parent.to_string(), "parent")?;
    }
    for source in &t.discovered_from {
        edge(&id, &source.to_string(), "discovered_from")?;
    }
    Ok(())
}
