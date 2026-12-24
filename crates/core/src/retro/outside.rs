//! Claude Sessions run outside Kiln (ADR-0024): the transcripts of the accounts' config folders
//! that belong to no Kiln Session, read from the day the switch was turned on. Claude's folders
//! are only read.
//!
//! Without an event log some facts are missing; the record says which under `outside`. Everything
//! here reads files and [`Retro::run_outside`] waits for `claude`: keep it off the UI thread.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::store::{self, LIMIT_PERCENT, Of, Retro, RetroRecord, Run, due};
use super::{Facts, score};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::format_ts;
use crate::session::{Binding, SessionRecord, SessionState};
use crate::settings::{Settings, write_atomic};
use crate::workspace::Workspace;

/// The key of a record that says it is of a Session outside Kiln.
pub const KEY: &str = "outside";

/// The `v` of `retro-outside.json`.
const VERSION: u64 = 1;

/// A transcript nothing wrote to for this long is of an ended Session.
const QUIET: Duration = Duration::minutes(30);

/// What the facts cannot say without an event log.
const MISSING: [&str; 1] = ["permission prompts"];

/// Transcripts looked at and found not due, with their time of change, so that they are not read
/// again until they change.
pub type Looked = HashMap<PathBuf, SystemTime>;

fn state_file(dirs: &Dirs) -> PathBuf {
    dirs.data_dir().join("retro-outside.json")
}

/// When the switch was turned on, as this computer first saw it; `None` while it is off, which
/// also forgets the date. A file of another version is left alone and nothing is read.
pub fn since(
    dirs: &Dirs,
    settings: &Settings,
    now: OffsetDateTime,
) -> Result<Option<OffsetDateTime>> {
    let path = state_file(dirs);
    if !(settings.retro.on && settings.retro.outside) {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::io("remove", &path, e))
            }
            _ => Ok(None),
        };
    }
    if let Ok(text) = fs::read_to_string(&path)
        && let Ok(v) = serde_json::from_str::<Value>(&text)
    {
        if v["v"] != VERSION {
            return Ok(None);
        }
        if let Some(at) = v["since"]
            .as_str()
            .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
        {
            return Ok(Some(at));
        }
    }
    let dir = dirs.data_dir();
    fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
    let text = json!({"v": VERSION, "since": format_ts(now)}).to_string();
    write_atomic(&path, text.as_bytes())?;
    Ok(Some(now))
}

/// The config folders of all accounts, the first (`first`) in front.
fn folders(
    settings: &Settings,
    dirs: &Dirs,
    first: Option<&Path>,
) -> Vec<(Option<String>, PathBuf)> {
    let further = settings.accounts.iter().filter_map(|a| {
        let dir = crate::accounts::folder(dirs, a).ok()?;
        Some((Some(a.id.clone()), dir))
    });
    first
        .map(|dir| (None, dir.to_path_buf()))
        .into_iter()
        .chain(further)
        .collect()
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

fn stem(path: &Path) -> Option<&str> {
    path.file_stem().and_then(|s| s.to_str())
}

/// When a conversation started and in which folder.
fn start(path: &Path) -> Option<(OffsetDateTime, String)> {
    let file = BufReader::new(fs::File::open(path).ok()?);
    let (mut at, mut cwd) = (None, None);
    for line in file.lines().map_while(std::io::Result::ok).take(50) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        at = at.or_else(|| OffsetDateTime::parse(v["timestamp"].as_str()?, &Rfc3339).ok());
        cwd = cwd.or_else(|| v["cwd"].as_str().map(str::to_owned));
        if at.is_some() && cwd.is_some() {
            break;
        }
    }
    Some((at?, cwd.unwrap_or_default()))
}

fn used(facts: &Facts) -> u64 {
    facts
        .usage
        .iter()
        .map(|r| {
            let t = &r.tokens;
            t.input + t.cache_write + t.cache_read + t.output
        })
        .sum()
}

/// The record a Session outside Kiln left for one of `transcripts`, which a Kiln Session now has
/// (it was resumed in Kiln).
pub(super) fn read_before(ws: &Workspace, transcripts: &BTreeSet<String>) -> Option<RetroRecord> {
    transcripts
        .iter()
        .filter_map(|t| store::record(ws, stem(Path::new(t))?))
        .find(|r| r.extra.contains_key(KEY))
}

/// Removes those records, whose Sessions a Kiln Session's record now holds.
pub(super) fn forget(ws: &Workspace, transcripts: &BTreeSet<String>) -> Result<()> {
    for id in transcripts.iter().filter_map(|t| stem(Path::new(t))) {
        if store::record(ws, id).is_some_and(|r| r.extra.contains_key(KEY)) {
            let path = ws
                .root()
                .join(".kiln")
                .join("retro")
                .join(format!("{id}.json"));
            fs::remove_file(&path).map_err(|e| Error::io("remove", &path, e))?;
        }
    }
    Ok(())
}

/// The Sessions outside Kiln that have a record, as far as counting and raising patterns need
/// them: folder, account and end.
pub fn sessions(ws: &Workspace) -> Vec<SessionRecord> {
    store::records(ws)
        .into_iter()
        .filter_map(|r| {
            let o = r.extra.get(KEY)?;
            let ended = OffsetDateTime::parse(o["ended"].as_str()?, &Rfc3339).ok()?;
            Some(SessionRecord {
                id: r.session.clone(),
                state: SessionState::Ended,
                binding: Binding::Scratch,
                workspace: String::new(),
                cwd: o["cwd"].as_str().unwrap_or_default().to_owned(),
                agent: "claude".to_owned(),
                branch: None,
                terminal: None,
                pid: None,
                started_at: ended,
                last_event_at: None,
                ended_at: Some(ended),
                end_reason: None,
                exit_code: None,
                agent_session: None,
                events: 0,
                subagent_events: 0,
                prompts: 0,
                tools: 0,
                skipped_lines: 0,
                account: o["account"].as_str().map(str::to_owned),
            })
        })
        .collect()
}

impl Retro<'_> {
    /// The conversations that are a Kiln Session's, of any Workspace of this computer.
    fn of_kiln(&mut self) -> HashSet<String> {
        let mut ids: HashSet<String> = self
            .sessions
            .iter()
            .filter_map(|s| s.agent_session.clone())
            .collect();
        for log in entries(&self.dirs.events_dir()) {
            let Some(id) = stem(&log) else { continue };
            let transcripts = &self.log(id).transcripts;
            ids.extend(
                transcripts
                    .iter()
                    .filter_map(|t| stem(Path::new(t)))
                    .map(str::to_owned),
            );
        }
        ids
    }

    /// Reads the Sessions run outside Kiln that are due, like [`Retro::run`]. `first` is the
    /// first account's config folder; `on` is asked before each, so that switching off stops at
    /// once. Does nothing while the switch is off.
    pub fn run_outside(
        &mut self,
        first: Option<&Path>,
        looked: &mut Looked,
        now: impl Fn() -> OffsetDateTime,
        full: impl Fn() -> Option<u32>,
        on: impl Fn() -> bool,
    ) -> Result<Run> {
        let mut run = Run::default();
        if !self.settings.retro.on {
            since(self.dirs, self.settings, now())?;
            return Ok(run);
        }
        let Some(since) = since(self.dirs, self.settings, now())? else {
            return Ok(run);
        };
        let _lock = self.lock()?;
        let mut seen = self.of_kiln();
        for (account, folder) in folders(self.settings, self.dirs, first) {
            for project in entries(&folder.join("projects")) {
                for path in entries(&project) {
                    if !on() {
                        return Ok(run);
                    }
                    if path.extension().is_none_or(|x| x != "jsonl") {
                        continue;
                    }
                    let Some(id) = stem(&path).map(str::to_owned) else {
                        continue;
                    };
                    if !seen.insert(id.clone()) {
                        continue;
                    }
                    let Ok(changed) = fs::metadata(&path).and_then(|m| m.modified()) else {
                        continue;
                    };
                    let ended = OffsetDateTime::from(changed);
                    if ended < since || now() - ended < QUIET || looked.get(&path) == Some(&changed)
                    {
                        continue;
                    }
                    let before = match store::stored(self.ws, &id) {
                        store::Stored::Broken => continue,
                        store::Stored::Absent => None,
                        store::Stored::Found(r) => Some(*r),
                    };
                    let read_since = before.as_ref().is_some_and(|r| {
                        OffsetDateTime::parse(&r.read, &Rfc3339).is_ok_and(|at| at >= ended)
                    });
                    let started = start(&path).filter(|(at, cwd)| {
                        at.date() >= since.date()
                            && !Path::new(cwd).starts_with(self.dirs.data_dir())
                    });
                    let transcript = BTreeSet::from([path.to_string_lossy().into_owned()]);
                    let input = started.filter(|_| !read_since).and_then(|(_, cwd)| {
                        Some((score::gather(&transcript, &HashMap::new(), &[])?, cwd))
                    });
                    let Some((input, cwd)) = input else {
                        looked.insert(path, changed);
                        continue;
                    };
                    let used = used(&input.facts);
                    let min = self.settings.retro.min_tokens;
                    if !due(true, false, used, min, before.as_ref().map(|r| r.used)) {
                        looked.insert(path, changed);
                        continue;
                    }
                    if let Some(percent) = full().filter(|p| *p > LIMIT_PERCENT) {
                        run.stopped = Some(format!("the 5-hour limit is at {percent}%"));
                        return Ok(run);
                    }
                    let of = Of {
                        id,
                        ticket: None,
                        ghost: false,
                        account: account.clone(),
                        used,
                    };
                    let mut record = self.keep(of, &input, before, now())?;
                    record.extra.insert(
                        KEY.to_owned(),
                        json!({"cwd": cwd, "account": account, "ended": format_ts(ended),
                            "missing": MISSING}),
                    );
                    store::save(self.ws, &record)?;
                    run.read.push(record);
                }
            }
        }
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;
    use crate::retro::score_tests::fake_claude;

    const ID: &str = "0b7c2f4e-1111-2222-3333-444455556666";

    struct World {
        tmp: tempfile::TempDir,
        ws: Workspace,
        dirs: Dirs,
        settings: Settings,
    }

    impl World {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
            let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
            fs::create_dir_all(dirs.events_dir()).unwrap();
            let mut settings = Settings {
                agent_command: format!("\"{}\"", fake_claude(tmp.path()).display()),
                ..Settings::default()
            };
            settings.retro.on = true;
            settings.retro.outside = true;
            settings.retro.min_tokens = 100;
            let reply = json!({"is_error": false, "total_cost_usd": 0.001,
                "result": r#"{"difficulty": 2, "usage": "tests", "findings": []}"#,
                "usage": {"input_tokens": 5, "output_tokens": 5}});
            fs::write(tmp.path().join("reply.json"), reply.to_string()).unwrap();
            Self {
                tmp,
                ws,
                dirs,
                settings,
            }
        }

        fn folder(&self) -> PathBuf {
            self.tmp.path().join("claude-home")
        }

        /// A conversation started now that used `tokens`, quiet for an hour by `later`.
        fn transcript(&self, tokens: u64) -> PathBuf {
            let dir = self.folder().join("projects").join("p");
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("{ID}.jsonl"));
            let line = json!({"type": "assistant", "cwd": "work",
                "timestamp": format_ts(OffsetDateTime::now_utc()), "uuid": "a", "requestId": "r",
                "message": {"id": "m", "model": "claude-haiku-5-5", "role": "assistant",
                    "usage": {"input_tokens": 1, "output_tokens": tokens},
                    "content": [{"type": "text", "text": "done"}]}});
            fs::write(&path, format!("{line}\n")).unwrap();
            path
        }

        fn run(&self, sessions: &[SessionRecord], on: bool) -> usize {
            let folder = self.folder();
            let later = || OffsetDateTime::now_utc() + Duration::hours(1);
            Retro::new(&self.ws, &self.dirs, &self.settings, sessions)
                .run_outside(Some(&folder), &mut Looked::new(), later, || None, || on)
                .unwrap()
                .read
                .len()
        }
    }

    #[test]
    fn an_outside_session_is_read_once_and_says_what_is_missing() {
        let w = World::new();
        since(&w.dirs, &w.settings, OffsetDateTime::now_utc()).unwrap();
        w.transcript(500);
        assert_eq!(w.run(&[], true), 1);
        assert_eq!(w.run(&[], true), 0);
        let record = store::record(&w.ws, ID).unwrap();
        assert_eq!(record.extra[KEY]["missing"][0], "permission prompts");
        assert_eq!(sessions(&w.ws)[0].cwd, "work");
    }

    #[test]
    fn a_session_resumed_in_kiln_is_not_read_again() {
        let w = World::new();
        since(&w.dirs, &w.settings, OffsetDateTime::now_utc()).unwrap();
        let path = w.transcript(500);
        assert_eq!(w.run(&[], true), 1);
        let payload = json!({"hook_event_name": "UserPromptSubmit", "prompt": "hi",
            "transcript_path": path.to_string_lossy()});
        let line = format!(
            "{{\"v\":1,\"ts\":\"{}\",\"session\":\"k\",\"payload\":{payload}}}\n",
            format_ts(OffsetDateTime::now_utc())
        );
        fs::write(w.dirs.events_dir().join("k.jsonl"), line).unwrap();
        fs::remove_file(w.ws.root().join(".kiln/retro").join(format!("{ID}.json"))).unwrap();
        assert_eq!(w.run(&[], true), 0);
    }

    #[test]
    fn switched_off_it_stops_at_once_and_forgets_the_day() {
        let mut w = World::new();
        let now = OffsetDateTime::now_utc();
        since(&w.dirs, &w.settings, now).unwrap();
        w.transcript(500);
        assert_eq!(w.run(&[], false), 0);
        w.settings.retro.outside = false;
        assert_eq!(w.run(&[], true), 0);
        assert!(!state_file(&w.dirs).exists());
    }

    #[test]
    fn what_is_older_than_the_switch_is_not_read() {
        let w = World::new();
        let path = w.transcript(500);
        let old = SystemTime::now() - std::time::Duration::from_secs(10 * 86_400);
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();
        drop(file);
        since(&w.dirs, &w.settings, OffsetDateTime::now_utc()).unwrap();
        assert_eq!(w.run(&[], true), 0);
    }
}
