//! Sessions in the index: derived from the spool files in `<data>/events/`, tailed by byte
//! offset, rebuildable at any time.

use std::cell::LazyCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use rusqlite::{OptionalExtension, Row, params};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::Index;
use crate::cards::{self, Card, CardStore};
use crate::dirs::Dirs;
use crate::drift::{self, Drift, DriftEnv};
use crate::error::{Error, Result};
use crate::events::{Entry, HookKind, KilnEvent, append_line, kiln_line, read_from};
use crate::ghost::director::load_runs;
use crate::proc;
use crate::restore;
use crate::session::{
    Binding, Detector, SessionRecord, SessionState, current_branch, workspace_key_of,
};
use crate::settings::ExternalPrefix;
use crate::ticket::State;

/// What a Session sync did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SessionSyncReport {
    /// Sessions of this Workspace created or advanced.
    pub updated: usize,
    /// Sessions dropped because their log is gone.
    pub removed: usize,
    /// `(ID, URL)` of the External tickets that Sessions advanced by this sync are bound to.
    pub externals: Vec<(String, String)>,
    /// IDs of the Sessions this sync saw end.
    pub ended: Vec<String>,
}

impl SessionSyncReport {
    pub fn changed(&self) -> bool {
        self.updated + self.removed > 0
    }
}

const COLUMNS: &str = "id, state, binding, workspace, cwd, agent, branch, terminal, started_at, \
    last_event_at, ended_at, end_reason, exit_code, agent_session, events, subagent_events, \
    prompts, tools, skipped_lines, pid, account";

/// What a Session sync may also do besides reading logs.
#[derive(Debug, Clone)]
pub struct SyncOptions {
    /// Terminal numbers that exist in this Kiln process. `None` (the CLI) skips the terminal
    /// part of the stale rule.
    pub live_terminals: Option<HashSet<u64>>,
    /// The current time (a parameter for tests).
    pub now: OffsetDateTime,
    /// How long a log must be quiet before a missing terminal ends its Session.
    pub quiet: Duration,
    /// Is this process alive? (a parameter for tests)
    pub alive: fn(u32) -> bool,
    /// Raise drift cards for the new events.
    pub drift: bool,
    /// Take end snapshots of Sessions that ended.
    pub git: bool,
    /// Raise result Info cards for Sessions that ended (see [`crate::result`]).
    pub results: bool,
    /// Raise Script Decision cards for command paths of Sessions that ended (see
    /// [`crate::scripts::card`]).
    pub scripts: bool,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            live_terminals: None,
            now: OffsetDateTime::now_utc(),
            quiet: Duration::from_secs(600),
            alive: proc::is_alive,
            drift: true,
            git: true,
            results: true,
            scripts: true,
        }
    }
}

/// True when `s` (not ended) should be ended as `stale`: its Kiln process is gone, or this
/// process no longer has its terminal and its log has been quiet for `opts.quiet`.
pub fn is_stale(s: &SessionRecord, quiet_for: Duration, opts: &SyncOptions) -> bool {
    if s.state == SessionState::Ended {
        return false;
    }
    let own = std::process::id();
    if let Some(pid) = s.pid
        && pid != own
        && !(opts.alive)(pid)
    {
        return true;
    }
    match (&opts.live_terminals, s.terminal) {
        (Some(live), Some(t)) if s.pid.is_none_or(|p| p == own) => {
            !live.contains(&t) && quiet_for >= opts.quiet
        }
        _ => false,
    }
}

/// Events of one Session that may raise drift cards.
struct Pending {
    /// The Session as of the end of the batch.
    record: SessionRecord,
    drifts: Vec<Drift>,
    /// A `Stop` arrived: look at the branch.
    check_branch: bool,
}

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
        pid: r
            .get::<_, Option<i64>>(19)?
            .and_then(|p| u32::try_from(p).ok()),
        account: r.get(20)?,
    })
}

fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn save(tx: &rusqlite::Transaction<'_>, s: &SessionRecord) -> Result<()> {
    tx.execute(
        &format!(
            "INSERT OR REPLACE INTO sessions ({COLUMNS}) VALUES
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)"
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
            s.pid.map(i64::from),
            s.account,
        ],
    )?;
    Ok(())
}

/// What drift recognises IDs against (see [`DriftEnv`]).
struct Known {
    ids: HashMap<String, String>,
    parents: HashMap<String, String>,
}

/// Existing Workspace Tickets and which of them are sub-Tickets of another.
fn known_tickets(conn: &rusqlite::Connection) -> Result<Known> {
    let mut stmt = conn.prepare("SELECT id, parent FROM tickets")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    })?;
    let mut ids = HashMap::new();
    let mut parents = HashMap::new();
    for row in rows {
        let (id, parent) = row?;
        if let Some(parent) = parent {
            parents.insert(id.to_lowercase(), parent.to_lowercase());
        }
        ids.insert(id.to_lowercase(), id);
    }
    parents.retain(|_, parent| ids.contains_key(parent));
    Ok(Known { ids, parents })
}

impl Index {
    /// Reads new spool lines and updates the Sessions of this Workspace, raising drift cards
    /// and ending stale Sessions on the way (see [`Index::sync_sessions_and_cards`]); the cards
    /// are discarded here. Logs whose first line names another Workspace are remembered and
    /// skipped. `prefixes` are the Settings External ticket prefixes used to bind Scratch
    /// Sessions.
    pub fn sync_sessions(
        &mut self,
        dirs: &Dirs,
        prefixes: &[ExternalPrefix],
    ) -> Result<SessionSyncReport> {
        Ok(self
            .sync_sessions_and_cards(dirs, prefixes, &SyncOptions::default())?
            .0)
    }

    /// Like [`Index::sync_sessions`], also returning the cards raised for the new events
    /// (drift: a main-agent prompt, a branch seen at a `Stop`, or a `kiln update|comment|close`
    /// command naming another ticket than the Session's own) and ending Sessions that are
    /// `stale` (see [`is_stale`]).
    ///
    /// At `cards.extend`: Best effort: a suggestion must not fail a sync. A missed one comes up
    /// again the next time a Session that ran it ends.
    pub fn sync_sessions_and_cards(
        &mut self,
        dirs: &Dirs,
        prefixes: &[ExternalPrefix],
        opts: &SyncOptions,
    ) -> Result<(SessionSyncReport, Vec<Card>)> {
        let detector = Detector::new(prefixes);
        let (mut report, pending, known) = self.read_logs(dirs, &detector, opts.drift)?;
        let mut cards = match known {
            Some(known) => self.raise_cards(dirs, &detector, &known, pending)?,
            None => Vec::new(),
        };
        if self.end_stale(dirs, opts)? > 0 {
            let (again, _, _) = self.read_logs(dirs, &detector, false)?;
            report.updated += again.updated;
            report.ended.extend(again.ended);
        }
        if opts.git && self.end_snapshots(dirs)? > 0 {
            let (again, _, _) = self.read_logs(dirs, &detector, false)?;
            report.updated += again.updated;
            report.ended.extend(again.ended);
        }
        if opts.results {
            cards.extend(crate::result::raise(self, dirs, opts.now)?);
            self.pass_old_cards(dirs, opts.now)?;
        }
        if opts.scripts {
            cards.extend(
                crate::scripts::card::raise(self, dirs, &report.ended, opts.now)
                    .unwrap_or_default(),
            );
        }
        self.ensure_stubs(&report.externals);
        Ok((report, cards))
    }

    fn pass_old_cards(&self, dirs: &Dirs, now: OffsetDateTime) -> Result<()> {
        let sessions = self.sessions()?;
        let Ok(runs) = load_runs(dirs) else {
            return Ok(());
        };
        let store = CardStore::new(dirs.cards_file());
        let stepping: HashSet<&str> = runs
            .iter()
            .filter(|r| r.running)
            .filter_map(|r| r.session.as_deref())
            .collect();
        let mut waiting_sessions: HashSet<String> =
            stepping.iter().map(|&s| s.to_owned()).collect();
        let mut waiting_tickets = HashSet::new();
        let waited: Vec<&String> = runs.iter().flat_map(|r| &r.cards).collect();
        if !waited.is_empty() || !stepping.is_empty() {
            let log = store.load()?;
            let asked = log.cards.iter().filter(|c| {
                c.session
                    .as_ref()
                    .is_some_and(|s| stepping.contains(s.as_str()))
            });
            let waited = waited.into_iter().filter_map(|id| log.find(id).ok());
            for card in waited.chain(asked) {
                waiting_sessions.extend(card.session.as_ref().map(|s| s.as_str().to_owned()));
                waiting_tickets.extend(card.ticket.clone());
            }
        }
        let kept = LazyCell::new(|| restore::restorable(dirs, now));
        cards::pass_old(
            &store,
            &sessions,
            &|ticket| {
                !waiting_tickets.contains(ticket)
                    && self
                        .resolve(ticket)
                        .is_ok_and(|t| t.id.to_string() == ticket && t.state == State::Done)
            },
            &|session| waiting_sessions.contains(session) || kept.contains(session),
            now,
        )?;
        Ok(())
    }

    /// At `let tx = self`: The write lock is taken first, so two processes syncing at once (app and
    /// CLI) never both apply the same new lines.
    ///
    /// At `let grew = files.iter().any(|(id, path)|`: Tickets are looked up only when some log has
    /// grown.
    ///
    /// At `offset = 0;`: The log shrank: start over.
    #[allow(clippy::type_complexity)]
    fn read_logs(
        &mut self,
        dirs: &Dirs,
        detector: &Detector,
        with_drift: bool,
    ) -> Result<(SessionSyncReport, Vec<Pending>, Option<Known>)> {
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
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut stored: HashMap<String, (i64, bool)> = HashMap::new();
        {
            let mut stmt = tx.prepare("SELECT id, offset, foreign_ws FROM session_files")?;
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
        let grew = files.iter().any(|(id, path)| {
            let (offset, foreign) = stored.get(id).copied().unwrap_or((0, false));
            !foreign
                && fs::metadata(path).map_or(0, |m| m.len()) != u64::try_from(offset).unwrap_or(0)
        });
        let known = if with_drift && grew {
            Some(known_tickets(&tx)?)
        } else {
            None
        };
        let prefix = self.ws.prefix().to_owned();
        let mut pending: Vec<Pending> = Vec::new();
        let mut report = SessionSyncReport::default();
        for id in stored.keys().filter(|id| !files.contains_key(*id)) {
            report.removed +=
                usize::from(tx.execute("DELETE FROM sessions WHERE id = ?1", [id])? > 0);
            tx.execute("DELETE FROM session_files WHERE id = ?1", [id])?;
            tx.execute("DELETE FROM snapshots WHERE session = ?1", [id])?;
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
                offset = 0;
                record = None;
            }
            if len == u64::try_from(offset).unwrap_or(0) {
                continue;
            }
            let tail = read_from(path, u64::try_from(offset).unwrap_or(0))?;
            let was_ended = record
                .as_ref()
                .is_some_and(|s| s.state == SessionState::Ended);
            let mut is_foreign = false;
            let mut drifts: Vec<Drift> = Vec::new();
            let mut check_branch = false;
            let mut snapshots: Vec<(OffsetDateTime, &KilnEvent)> = Vec::new();
            for rec in &tail.records {
                match &mut record {
                    None => match SessionRecord::from_started(rec) {
                        Some(s) if s.workspace == key => record = Some(s),
                        _ => {
                            is_foreign = true;
                            break;
                        }
                    },
                    Some(s) => {
                        if let Entry::Kiln(
                            event @ (KilnEvent::SnapshotTaken { .. }
                            | KilnEvent::SnapshotFailed { .. }),
                        ) = &rec.entry
                        {
                            snapshots.push((rec.ts, event));
                        }
                        if let (Some(known), Entry::Hook(h)) = (&known, &rec.entry)
                            && !h.subagent
                            && s.state != SessionState::Ended
                        {
                            let env = DriftEnv {
                                prefix: &prefix,
                                known: &known.ids,
                                parents: &known.parents,
                                detector,
                            };
                            let found = match &h.kind {
                                HookKind::UserPrompt { text } => {
                                    drift::prompt_drift(&s.binding, text, &env)
                                }
                                HookKind::PreTool { tool, input } if tool == "Bash" => input
                                    .get("command")
                                    .and_then(serde_json::Value::as_str)
                                    .and_then(|c| drift::command_drift(&s.binding, c, &env)),
                                _ => None,
                            };
                            drifts.extend(found);
                            check_branch |= matches!(h.kind, HookKind::Stop);
                        }
                        s.apply(rec, detector);
                    }
                }
            }
            if let Some(s) = &mut record
                && !is_foreign
            {
                s.skipped_lines += tail.skipped as u64;
                save(&tx, s)?;
                for (at, event) in &snapshots {
                    super::snapshots::save(&tx, &s.id, *at, event)?;
                }
                report.updated += 1;
                if !was_ended && s.state == SessionState::Ended {
                    report.ended.push(s.id.clone());
                }
                if let Binding::External { id, url } = &s.binding {
                    let pair = (id.clone(), url.clone());
                    if !report.externals.contains(&pair) {
                        report.externals.push(pair);
                    }
                }
                if !drifts.is_empty() || check_branch {
                    pending.push(Pending {
                        record: s.clone(),
                        drifts,
                        check_branch,
                    });
                }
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
        pending.sort_by(|a, b| a.record.id.cmp(&b.record.id));
        Ok((report, pending, known))
    }

    /// Creates the stub of every External ticket a Session was bound to in this sync (best
    /// effort; an existing stub is left alone, so the call is idempotent).
    fn ensure_stubs(&mut self, externals: &[(String, String)]) {
        let mut any = false;
        for (id, url) in externals {
            if let Ok((_, true)) = crate::ticket::ensure_external_stub(&self.ws, id, url) {
                any = true;
            }
        }
        if any {
            let _ = self.sync_externals();
        }
    }

    /// Appends the drift cards for `pending` that are not already raised or kept.
    fn raise_cards(
        &self,
        dirs: &Dirs,
        detector: &Detector,
        known: &Known,
        pending: Vec<Pending>,
    ) -> Result<Vec<Card>> {
        let store = CardStore::new(dirs.cards_file());
        let mut log = store.load()?;
        let mut created = Vec::new();
        for mut p in pending {
            if p.check_branch
                && p.record.state != SessionState::Ended
                && p.record.binding != Binding::Scratch
                && let Some(branch) = current_branch(Path::new(&p.record.cwd))
                && p.record.branch.as_deref() != Some(branch.as_str())
            {
                let env = DriftEnv {
                    prefix: self.ws.prefix(),
                    known: &known.ids,
                    parents: &known.parents,
                    detector,
                };
                p.drifts
                    .extend(drift::branch_drift(&p.record.binding, &branch, &env));
            }
            for d in p.drifts {
                if drift::suppressed(&log, &p.record.id, &d.other) {
                    continue;
                }
                let card = drift::drift_card(&p.record, &d);
                store.append_created(&card)?;
                log.cards.push(card.clone());
                created.push(card);
            }
        }
        Ok(created)
    }

    /// Writes a `session_ended` (`stale`) line for each Session that [`is_stale`]; the next
    /// read picks it up. Returns how many.
    fn end_stale(&self, dirs: &Dirs, opts: &SyncOptions) -> Result<usize> {
        let mut ended = 0;
        for s in self.sessions()? {
            if s.state == SessionState::Ended {
                continue;
            }
            let path = dirs.events_dir().join(format!("{}.jsonl", s.id));
            let quiet_for = fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .map(OffsetDateTime::from)
                .map_or(Duration::ZERO, |t| {
                    Duration::try_from(opts.now - t).unwrap_or(Duration::ZERO)
                });
            if is_stale(&s, quiet_for, opts) {
                append_line(
                    &path,
                    &kiln_line(
                        &s.id,
                        opts.now,
                        &KilnEvent::SessionEnded {
                            reason: "stale".into(),
                        },
                    ),
                )?;
                ended += 1;
            }
        }
        Ok(ended)
    }

    /// Drops every Session and re-reads all spool files. History raises no cards and ends
    /// no Sessions as stale.
    pub fn rebuild_sessions(
        &mut self,
        dirs: &Dirs,
        prefixes: &[ExternalPrefix],
    ) -> Result<SessionSyncReport> {
        self.conn.execute_batch(
            "DELETE FROM sessions; DELETE FROM session_files; DELETE FROM snapshots;",
        )?;
        Ok(self.read_logs(dirs, &Detector::new(prefixes), false)?.0)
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cards::{CardKind, DECISION_META, PASSED};
    use crate::session::SessionId;
    use crate::workspace::Workspace;

    #[test]
    fn a_sync_passes_an_ended_sessions_question_unless_a_ghost_waits_on_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        let ws = Workspace::init(&root, "kiln").unwrap();
        let dirs = Dirs::new(dir.path().join("cfg"), dir.path().join("app"));
        let mut index = Index::open(&ws, &dirs).unwrap();
        fs::create_dir_all(dirs.events_dir()).unwrap();
        let store = CardStore::new(dirs.cards_file());
        let now = OffsetDateTime::now_utc();
        let ask = || {
            let id = SessionId::generate();
            let log = dirs.events_dir().join(format!("{id}.jsonl"));
            let started = KilnEvent::SessionStarted {
                binding: Binding::Scratch,
                workspace: workspace_key_of(&ws),
                cwd: root.to_string_lossy().into_owned(),
                agent: "claude".into(),
                branch: None,
                pid: None,
                resumed_from: None,
            };
            let ended = KilnEvent::SessionEnded {
                reason: "exit".into(),
            };
            append_line(&log, &kiln_line(id.as_str(), now, &started)).unwrap();
            append_line(&log, &kiln_line(id.as_str(), now, &ended)).unwrap();
            let mut card = Card::new(CardKind::Decision, "Go on?", workspace_key_of(&ws));
            card.session = Some(id);
            card.meta = json!({"type": DECISION_META});
            store.append_created(&card).unwrap();
            card.id
        };
        let left = ask();
        let waited = ask();
        let mut run = crate::ghost::stage::Run::new("kiln-1");
        run.cards = vec![waited.clone()];
        let state = json!({"v": 2, "runs": [run]});
        let file = dirs.usage_file().with_file_name("ghosts.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, state.to_string()).unwrap();

        let mut sync = || {
            index
                .sync_sessions_and_cards(&dirs, &[], &SyncOptions::default())
                .unwrap()
        };
        sync();
        let log = store.load().unwrap();
        let passed = log.find(&left).unwrap().resolved.as_ref();
        assert_eq!(passed.map(|r| r.option_key.as_str()), Some(PASSED));
        assert!(log.find(&waited).unwrap().is_open());

        let length = fs::metadata(store.path()).unwrap().len();
        sync();
        assert_eq!(fs::metadata(store.path()).unwrap().len(), length);
    }

    struct Bench {
        _dir: tempfile::TempDir,
        ws: Workspace,
        dirs: Dirs,
        index: Index,
    }

    impl Bench {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("ws");
            fs::create_dir_all(&root).unwrap();
            let ws = Workspace::init(&root, "kiln").unwrap();
            let dirs = Dirs::new(dir.path().join("cfg"), dir.path().join("app"));
            let index = Index::open(&ws, &dirs).unwrap();
            fs::create_dir_all(dirs.events_dir()).unwrap();
            fs::create_dir_all(dirs.usage_file().parent().unwrap()).unwrap();
            Self {
                _dir: dir,
                ws,
                dirs,
                index,
            }
        }

        fn ask(&self, ticket: Option<&str>, ended: bool) -> (SessionId, String) {
            let id = SessionId::generate();
            let log = self.dirs.events_dir().join(format!("{id}.jsonl"));
            let now = OffsetDateTime::now_utc();
            let started = KilnEvent::SessionStarted {
                binding: Binding::Scratch,
                workspace: workspace_key_of(&self.ws),
                cwd: "/w".into(),
                agent: "claude".into(),
                branch: None,
                pid: None,
                resumed_from: None,
            };
            append_line(&log, &kiln_line(id.as_str(), now, &started)).unwrap();
            if ended {
                let event = KilnEvent::SessionEnded {
                    reason: "exit".into(),
                };
                append_line(&log, &kiln_line(id.as_str(), now, &event)).unwrap();
            }
            let key = workspace_key_of(&self.ws);
            let mut card = Card::new(CardKind::Decision, "Go on?", key);
            card.session = Some(id.clone());
            card.ticket = ticket.map(str::to_owned);
            card.meta = json!({"type": DECISION_META});
            CardStore::new(self.dirs.cards_file())
                .append_created(&card)
                .unwrap();
            (id, card.id)
        }

        fn saved(&self, text: &str) {
            let file = self.dirs.usage_file().with_file_name("ghosts.json");
            fs::write(file, text).unwrap();
        }

        fn open_after_sync(&mut self, card: &str) -> bool {
            self.index
                .sync_sessions_and_cards(&self.dirs, &[], &SyncOptions::default())
                .unwrap();
            let log = CardStore::new(self.dirs.cards_file()).load().unwrap();
            log.find(card).unwrap().is_open()
        }
    }

    #[test]
    fn a_step_not_yet_recorded_keeps_its_question_until_the_run_is_over() {
        let mut bench = Bench::new();
        let (session, card) = bench.ask(None, true);
        let mut run = crate::ghost::stage::Run::new("kiln-1");
        run.running = true;
        run.session = Some(session.to_string());
        bench.saved(&json!({"v": 2, "runs": [run]}).to_string());
        assert!(bench.open_after_sync(&card));

        run.running = false;
        bench.saved(&json!({"v": 2, "runs": [run]}).to_string());
        assert!(!bench.open_after_sync(&card));
    }

    #[test]
    fn an_unreadable_runs_file_passes_nothing() {
        let mut bench = Bench::new();
        let (_, card) = bench.ask(None, true);
        bench.saved("not json");
        assert!(bench.open_after_sync(&card));
        bench.saved(r#"{"v": 99, "runs": []}"#);
        assert!(bench.open_after_sync(&card));
    }

    #[test]
    fn a_prefix_of_a_closed_tickets_id_is_not_closed() {
        let mut bench = Bench::new();
        let made = crate::ticket::create_ticket(&bench.ws, "One", None).unwrap();
        let path = bench.ws.tickets_dir().join(format!("{}.md", made.id));
        let mut ticket = crate::ticket::Ticket::read(&path).unwrap();
        ticket.state = State::Done;
        ticket.save(&path).unwrap();
        bench.index.sync().unwrap();
        let id = made.id.to_string();
        let (_, prefix) = bench.ask(Some(&id[..id.len() - 1]), false);
        let (_, exact) = bench.ask(Some(&id), false);
        assert!(bench.open_after_sync(&prefix));
        assert!(!bench.open_after_sync(&exact));
    }
}
