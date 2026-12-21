//! External ticket stubs in the index (`external/<ID>.md`): derived, rebuildable.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use rusqlite::{OptionalExtension, params};
use time::OffsetDateTime;

use super::{Index, RACY_WINDOW_NS, now_ns, scan};
use crate::error::Result;
use crate::session::{Binding, SessionRecord};
use crate::ticket::ExternalTicket;

/// One indexed External ticket stub.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexedExternal {
    pub id: String,
    pub url: String,
    pub title: Option<String>,
    pub created: OffsetDateTime,
    /// Absolute path of the stub file.
    pub path: PathBuf,
}

impl Index {
    /// Re-reads stub files whose size or modification time changed and drops rows of removed
    /// files. Returns how many rows changed. Files that do not parse are left out.
    pub(super) fn sync_externals(&mut self) -> Result<usize> {
        let dir = self.ws.external_dir();
        let files = scan(&dir)?;
        let mut stored: HashMap<String, (i64, i64)> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT path, mtime_ns, size FROM externals")?;
            for row in stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))? {
                let (path, stat) = row?;
                stored.insert(path, stat);
            }
        }
        let now = now_ns();
        let present: HashSet<&str> = files.iter().map(|f| f.name.as_str()).collect();
        let mut changed = 0;
        let mut parsed = Vec::new();
        let mut gone: Vec<&str> = Vec::new();
        for file in &files {
            let known = stored.get(&file.name);
            if known == Some(&(file.mtime_ns, file.size))
                && now.saturating_sub(file.mtime_ns) > RACY_WINDOW_NS
            {
                continue;
            }
            match ExternalTicket::read(&dir.join(&file.name)) {
                Ok(stub) => parsed.push((file, stub)),
                Err(_) if known.is_some() => gone.push(&file.name),
                Err(_) => {}
            }
        }
        gone.extend(
            stored
                .keys()
                .map(String::as_str)
                .filter(|p| !present.contains(p)),
        );
        let tx = self.conn.transaction()?;
        for path in &gone {
            changed += tx.execute("DELETE FROM externals WHERE path = ?1", [path])?;
        }
        for (file, stub) in &parsed {
            let same = stored.contains_key(&file.name)
                && tx
                    .query_row(
                        "SELECT id, url, title, created FROM externals WHERE path = ?1",
                        [&file.name],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, Option<String>>(2)?,
                                r.get::<_, i64>(3)?,
                            ))
                        },
                    )
                    .optional()?
                    == Some((
                        stub.id.clone(),
                        stub.url.clone(),
                        stub.title.clone(),
                        stub.created.unix_timestamp(),
                    ));
            tx.execute(
                "INSERT OR REPLACE INTO externals (path, id, url, title, created, mtime_ns, size)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    file.name,
                    stub.id,
                    stub.url,
                    stub.title,
                    stub.created.unix_timestamp(),
                    file.mtime_ns,
                    file.size
                ],
            )?;
            if !same {
                changed += 1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Every External ticket stub, sorted by ID.
    pub fn externals(&self) -> Result<Vec<IndexedExternal>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, id, url, title, created FROM externals ORDER BY id COLLATE NOCASE",
        )?;
        let dir = self.ws.external_dir();
        let rows = stmt.query_map([], |r| {
            let created: i64 = r.get(4)?;
            Ok(IndexedExternal {
                path: dir.join(r.get::<_, String>(0)?),
                id: r.get(1)?,
                url: r.get(2)?,
                title: r.get(3)?,
                created: OffsetDateTime::from_unix_timestamp(created)
                    .unwrap_or(OffsetDateTime::UNIX_EPOCH),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The stub for `id` (case-insensitive), when it exists.
    pub fn external(&self, id: &str) -> Result<Option<IndexedExternal>> {
        Ok(self
            .externals()?
            .into_iter()
            .find(|e| e.id.eq_ignore_ascii_case(id)))
    }

    /// Sessions of this Workspace bound to the External ticket `id`, newest first. The stub
    /// itself never stores them.
    pub fn sessions_for_external(&self, id: &str) -> Result<Vec<SessionRecord>> {
        Ok(self
            .sessions()?
            .into_iter()
            .filter(|s| matches!(&s.binding, Binding::External { id: b, .. } if b.eq_ignore_ascii_case(id)))
            .collect())
    }
}
