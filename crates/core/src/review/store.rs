//! The review log: `reviews.jsonl` in local app data, append-only, one `review_started` and one
//! `review_finished` line per run (`docs/FORMATS.md`, "Review log"). Reading is tolerant like the
//! card store: bad lines are skipped, an unfinished last line is ignored.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::{Error, Result};
use crate::events::{append_line, format_ts};

pub const REVIEWS_VERSION: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Session,
    Ticket,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Ticket => "ticket",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "session" => Some(Self::Session),
            "ticket" => Some(Self::Ticket),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Valid findings (possibly none).
    Ok,
    /// The reviewer ran but its output held no valid findings.
    Invalid,
    /// The reviewer could not run, or exited non-zero without findings.
    Failed,
    Timeout,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Invalid => "invalid",
            Self::Failed => "failed",
            Self::Timeout => "timeout",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "ok" => Some(Self::Ok),
            "invalid" => Some(Self::Invalid),
            "failed" => Some(Self::Failed),
            "timeout" => Some(Self::Timeout),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub id: String,
    pub reviewer: String,
    pub prompt_version: String,
    pub scope: Scope,
    pub ticket: Option<String>,
    pub session: Option<String>,
    pub workspace: String,
    pub repo: String,
    /// The diff range: snapshot commits.
    pub from: String,
    pub to: String,
    pub files: usize,
    pub omitted: usize,
    /// Process that ran the review, and its background terminal (meaningful only there).
    pub pid: u32,
    pub terminal: Option<u64>,
    /// Folder with the prompt, schema and raw output.
    pub dir: String,
    pub at: OffsetDateTime,
}

impl Started {
    /// What "one review at a time" is keyed by: the Ticket, else the Session, else the
    /// repository.
    pub fn key(&self) -> &str {
        self.ticket
            .as_deref()
            .or(self.session.as_deref())
            .unwrap_or(&self.repo)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub status: Status,
    pub exit: Option<i32>,
    pub findings: usize,
    pub cards: usize,
    pub source: Option<String>,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub started: Started,
    pub finished: Option<Finished>,
}

impl Run {
    /// Started, not finished, its process still alive and not older than `max_age`.
    pub fn is_running(&self, now: OffsetDateTime, max_age: Duration) -> bool {
        self.finished.is_none()
            && crate::proc::is_alive(self.started.pid)
            && (now - self.started.at).whole_seconds()
                < i64::try_from(max_age.as_secs()).unwrap_or(i64::MAX)
    }
}

fn parse_ts(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &Rfc3339).ok()
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn n(v: &Value, k: &str) -> Option<u64> {
    v.get(k).and_then(Value::as_u64)
}

#[derive(Debug, Clone)]
pub struct ReviewStore {
    path: PathBuf,
}

impl ReviewStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn line(ty: &str, ts: OffsetDateTime, fields: Value) -> String {
        let mut obj = json!({"v": REVIEWS_VERSION, "ts": format_ts(ts), "type": ty});
        if let (Some(o), Some(extra)) = (obj.as_object_mut(), fields.as_object()) {
            o.extend(extra.clone());
        }
        format!("{obj}\n")
    }

    pub fn append_started(&self, r: &Started) -> Result<()> {
        let line = Self::line(
            "review_started",
            r.at,
            json!({
                "id": r.id, "reviewer": r.reviewer, "prompt_version": r.prompt_version,
                "scope": r.scope.as_str(), "ticket": r.ticket, "session": r.session,
                "workspace": r.workspace, "repo": r.repo, "from": r.from, "to": r.to,
                "files": r.files, "omitted": r.omitted, "pid": r.pid, "terminal": r.terminal,
                "dir": r.dir,
            }),
        );
        append_line(&self.path, &line)
    }

    pub fn append_finished(&self, id: &str, f: &Finished) -> Result<()> {
        let line = Self::line(
            "review_finished",
            f.at,
            json!({
                "id": id, "status": f.status.as_str(), "exit": f.exit, "findings": f.findings,
                "cards": f.cards, "source": f.source, "summary": f.summary, "error": f.error,
            }),
        );
        append_line(&self.path, &line)
    }

    /// Replays the file, oldest run first. A missing file is empty.
    pub fn load(&self) -> Result<Vec<Run>> {
        let bytes = match fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Error::io("read", &self.path, e)),
        };
        let text = String::from_utf8_lossy(&bytes);
        let complete = text.ends_with('\n');
        let lines: Vec<&str> = text.split('\n').collect();
        let mut runs: Vec<Run> = Vec::new();
        for (i, raw) in lines.iter().enumerate() {
            if raw.trim().is_empty() || (i + 1 == lines.len() && !complete) {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(raw.trim_end_matches('\r')) else {
                continue;
            };
            if n(&v, "v") != Some(REVIEWS_VERSION) {
                continue;
            }
            let at = s(&v, "ts").and_then(|t| parse_ts(&t));
            match (v.get("type").and_then(Value::as_str), at) {
                (Some("review_started"), Some(at)) => {
                    if let Some(started) = started_from(&v, at)
                        && !runs.iter().any(|r| r.started.id == started.id)
                    {
                        runs.push(Run {
                            started,
                            finished: None,
                        });
                    }
                }
                (Some("review_finished"), Some(at)) => {
                    let id = s(&v, "id");
                    let status = s(&v, "status").and_then(|t| Status::parse(&t));
                    if let (Some(id), Some(status)) = (id, status)
                        && let Some(run) = runs.iter_mut().find(|r| r.started.id == id)
                        && run.finished.is_none()
                    {
                        run.finished = Some(Finished {
                            status,
                            exit: v
                                .get("exit")
                                .and_then(Value::as_i64)
                                .and_then(|c| i32::try_from(c).ok()),
                            findings: n(&v, "findings").unwrap_or(0) as usize,
                            cards: n(&v, "cards").unwrap_or(0) as usize,
                            source: s(&v, "source"),
                            summary: s(&v, "summary"),
                            error: s(&v, "error"),
                            at,
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(runs)
    }

    /// The runs of one Ticket (or Session, for a Scratch review), newest first.
    pub fn runs_for(&self, key: &str) -> Result<Vec<Run>> {
        let mut runs: Vec<Run> = self
            .load()?
            .into_iter()
            .filter(|r| r.started.key().eq_ignore_ascii_case(key))
            .collect();
        runs.reverse();
        Ok(runs)
    }

    /// A review of `key` that is still running.
    pub fn running_for(
        &self,
        key: &str,
        now: OffsetDateTime,
        max_age: Duration,
    ) -> Result<Option<Run>> {
        Ok(self
            .runs_for(key)?
            .into_iter()
            .find(|r| r.is_running(now, max_age)))
    }
}

fn started_from(v: &Value, at: OffsetDateTime) -> Option<Started> {
    Some(Started {
        id: s(v, "id").filter(|i| !i.is_empty())?,
        reviewer: s(v, "reviewer")?,
        prompt_version: s(v, "prompt_version").unwrap_or_default(),
        scope: Scope::parse(&s(v, "scope")?)?,
        ticket: s(v, "ticket"),
        session: s(v, "session"),
        workspace: s(v, "workspace").unwrap_or_default(),
        repo: s(v, "repo").unwrap_or_default(),
        from: s(v, "from").unwrap_or_default(),
        to: s(v, "to").unwrap_or_default(),
        files: n(v, "files").unwrap_or(0) as usize,
        omitted: n(v, "omitted").unwrap_or(0) as usize,
        pid: u32::try_from(n(v, "pid")?).ok()?,
        terminal: n(v, "terminal"),
        dir: s(v, "dir").unwrap_or_default(),
        at,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    pub(crate) fn started(id: &str, ticket: Option<&str>, pid: u32) -> Started {
        Started {
            id: id.into(),
            reviewer: "codex".into(),
            prompt_version: "v1".into(),
            scope: Scope::Ticket,
            ticket: ticket.map(str::to_owned),
            session: Some("s1".into()),
            workspace: "/w".into(),
            repo: "/r".into(),
            from: "aaa".into(),
            to: "bbb".into(),
            files: 3,
            omitted: 1,
            pid,
            terminal: Some(4),
            dir: "/d".into(),
            at: OffsetDateTime::now_utc(),
        }
    }

    fn finished(status: Status) -> Finished {
        Finished {
            status,
            exit: Some(0),
            findings: 2,
            cards: 2,
            source: Some("jsonl".into()),
            summary: Some("sum".into()),
            error: None,
            at: OffsetDateTime::now_utc(),
        }
    }

    /// At `assert!`: Too old, or its process gone: no longer running.
    #[test]
    fn started_and_finished_lines_replay_into_runs() {
        let d = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(d.path().join("reviews.jsonl"));
        assert!(store.load().unwrap().is_empty());
        let a = started("r1", Some("kiln-1"), std::process::id());
        let b = started("r2", Some("kiln-2"), std::process::id());
        store.append_started(&a).unwrap();
        store.append_started(&b).unwrap();
        store.append_finished("r1", &finished(Status::Ok)).unwrap();
        store
            .append_finished("r1", &finished(Status::Failed))
            .unwrap();
        let runs = store.load().unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].started.files, 3);
        assert_eq!(runs[0].finished.as_ref().unwrap().status, Status::Ok);
        assert!(runs[1].finished.is_none());
        let now = OffsetDateTime::now_utc();
        let age = Duration::from_secs(600);
        assert!(store.running_for("kiln-1", now, age).unwrap().is_none());
        assert!(store.running_for("KILN-2", now, age).unwrap().is_some());
        assert!(
            store
                .running_for("kiln-2", now + time::Duration::seconds(700), age)
                .unwrap()
                .is_none()
        );
    }

    /// At `store`: PID 0x7fff_fff0 does not exist on any of our platforms.
    #[test]
    fn a_dead_process_does_not_block_and_bad_lines_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(d.path().join("r.jsonl"));
        store
            .append_started(&started("r1", Some("kiln-1"), 0x7fff_fff0))
            .unwrap();
        let mut text = fs::read_to_string(store.path()).unwrap();
        text.push_str(
            "junk\n{\"v\":9,\"type\":\"review_started\"}\n{\"v\":1,\"type\":\"review_fin",
        );
        fs::write(store.path(), text).unwrap();
        assert_eq!(store.load().unwrap().len(), 1);
        assert!(
            store
                .running_for(
                    "kiln-1",
                    OffsetDateTime::now_utc(),
                    Duration::from_secs(600)
                )
                .unwrap()
                .is_none()
        );
    }
}
