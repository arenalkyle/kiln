//! Running a review: build the prompt from a diff, run the reviewer in a background terminal, read
//! its findings, raise cards and write the log lines.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use time::OffsetDateTime;

use super::cards::{cards_for, failed_card, invalid_card};
use super::command::{Placeholders, effective_template, render};
use super::exec::{ENV_JOB, EXEC_FLAG, Job, JobResult, TIMEOUT_EXIT, kill_orphan};
use super::extract::{extract, tail};
use super::prompt::{DiffFile, PROMPT_VERSION, PromptInput, build};
use super::schema::SCHEMA_JSON;
use super::store::{Finished, ReviewStore, Scope, Started, Status};
use crate::cards::{Card, CardStore};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::git::report::{RepoDiff, SessionDiff, session_diff, ticket_diff};
use crate::index::Index;
use crate::session::{SessionId, short_id};
use crate::settings::Settings;
use crate::terminal::{GridSize, SpawnSpec, TerminalId, TerminalService};
use crate::workspace::Workspace;

/// Extra time the terminal gets beyond the runner's own limit before Kiln kills it.
const GRACE: Duration = Duration::from_secs(30);
/// How much of the raw output goes into a card.
const TAIL_CHARS: usize = 1_500;

/// What to review.
#[derive(Debug, Clone)]
pub struct Request {
    pub scope: Scope,
    /// The Ticket (or External ticket) the change belongs to.
    pub ticket: Option<String>,
    /// Title and body of the Ticket, for intent.
    pub ticket_text: Option<(String, String)>,
    /// The Session, for a Session review.
    pub session: Option<String>,
    pub diff: RepoDiff,
    /// Where the reviewer runs: the Session's folder, or the repository root.
    pub cwd: PathBuf,
    /// Canonical Workspace root (as cards carry it).
    pub workspace: String,
    /// What the prompt calls the change, when the scope and IDs do not say it.
    pub label: Option<String>,
}

impl Request {
    /// What "one review at a time" is keyed by.
    pub fn key(&self) -> &str {
        self.ticket
            .as_deref()
            .or(self.session.as_deref())
            .unwrap_or(&self.diff.repo)
    }

    fn scope_label(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        match (&self.scope, &self.session, &self.ticket) {
            (Scope::Session, Some(s), _) => format!("one Session ({})", short_id(s)),
            (_, _, Some(t)) => format!("Ticket {t}, all its Sessions"),
            _ => "the change".into(),
        }
    }
}

fn ticket_text(index: &Index, id: &str) -> Option<(String, String)> {
    let found = index.resolve(id).ok()?;
    let ticket = crate::ticket::Ticket::read(&found.path).ok()?;
    Some((ticket.title.clone(), ticket.body().to_owned()))
}

fn reviewable(d: &RepoDiff) -> Result<()> {
    if d.files.is_empty() {
        return Err(Error::Review("the diff is empty: nothing to review".into()));
    }
    Ok(())
}

/// The request to review one Session's diff.
pub fn session_request(index: &Index, ws: &Workspace, session: &str) -> Result<Request> {
    let record = index.session(session)?;
    let diff = match session_diff(index, &record)? {
        SessionDiff::Diff(d) => d,
        SessionDiff::NotARepo => {
            return Err(Error::Review(
                "the Session ran outside a git repository".into(),
            ));
        }
        SessionDiff::NoSnapshot(why) => {
            return Err(Error::Review(format!("the Session has no diff: {why}")));
        }
    };
    reviewable(&diff)?;
    let ticket = record.binding.id().map(str::to_owned);
    Ok(Request {
        scope: Scope::Session,
        ticket_text: ticket.as_deref().and_then(|t| ticket_text(index, t)),
        ticket,
        session: Some(record.id.clone()),
        cwd: PathBuf::from(&record.cwd),
        diff,
        workspace: crate::session::workspace_key_of(ws),
        label: None,
    })
}

/// The request to review a repository's selected range (the diff sidebar). Findings go to
/// `session` and its Ticket when one is working there.
pub fn range_request(
    index: &Index,
    ws: &Workspace,
    diff: RepoDiff,
    label: String,
    session: Option<&str>,
) -> Result<Request> {
    reviewable(&diff)?;
    let record = session.map(|s| index.session(s)).transpose()?;
    let ticket = record
        .as_ref()
        .and_then(|r| r.binding.id())
        .map(str::to_owned);
    Ok(Request {
        scope: Scope::Session,
        ticket_text: ticket.as_deref().and_then(|t| ticket_text(index, t)),
        ticket,
        session: record.map(|r| r.id),
        cwd: PathBuf::from(&diff.repo),
        diff,
        workspace: crate::session::workspace_key_of(ws),
        label: Some(label),
    })
}

/// The requests to review a Ticket's whole diff: one per repository it changed (empty diffs are
/// left out).
pub fn ticket_requests(index: &Index, ws: &Workspace, ticket: &str) -> Result<Vec<Request>> {
    let text = ticket_text(index, ticket);
    let id = index
        .resolve(ticket)
        .map_or_else(|_| ticket.to_owned(), |t| t.id.to_string());
    let diffs = ticket_diff(index, &id)?;
    if diffs.is_empty() {
        return Err(Error::Review(format!(
            "{id} has no diff: none of its Sessions has a start snapshot"
        )));
    }
    let out: Vec<Request> = diffs
        .into_iter()
        .filter(|d| !d.files.is_empty())
        .map(|d| Request {
            scope: Scope::Ticket,
            ticket: Some(id.clone()),
            ticket_text: text.clone(),
            session: None,
            cwd: PathBuf::from(&d.repo),
            diff: d,
            workspace: crate::session::workspace_key_of(ws),
            label: None,
        })
        .collect();
    if out.is_empty() {
        return Err(Error::Review(format!(
            "{id} has an empty diff: nothing to review"
        )));
    }
    Ok(out)
}

/// What starts the runner inside the terminal: a Kiln binary that understands `--review-exec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub program: String,
    pub args: Vec<String>,
}

impl Launcher {
    /// The running executable with `--review-exec`.
    pub fn current_exe() -> Result<Self> {
        let exe = std::env::current_exe()
            .map_err(|e| Error::Review(format!("cannot find the Kiln executable: {e}")))?;
        Ok(Self {
            program: exe.to_string_lossy().into_owned(),
            args: vec![EXEC_FLAG.into()],
        })
    }
}

/// Everything a review needs besides the request.
#[derive(Clone)]
pub struct Env {
    pub dirs: Dirs,
    pub settings: Settings,
    pub service: TerminalService,
    pub launcher: Launcher,
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub id: String,
    pub status: Status,
    pub exit: Option<i32>,
    pub findings: usize,
    /// The cards raised (finding cards, or the one Info card).
    pub cards: Vec<Card>,
    pub error: Option<String>,
    pub terminal: Option<TerminalId>,
    pub dir: PathBuf,
}

fn read_text(path: &Path) -> String {
    fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

fn collect_files(diff: &RepoDiff) -> Vec<DiffFile> {
    diff.files
        .iter()
        .map(|f| DiffFile {
            path: f.path.clone(),
            patch: diff
                .patch(&f.path)
                .ok()
                .flatten()
                .unwrap_or_else(|| "(patch unavailable)".into()),
        })
        .collect()
}

/// Runs one review to the end, blocking the calling thread (keep it off the UI thread). Refuses
/// when a review of the same Ticket is already running.
///
/// At `let handle = env.service.get(terminal);`: The runner enforces the limit itself; the terminal
/// is killed only if the runner hangs.
pub fn review(env: &Env, req: &Request) -> Result<Outcome> {
    let reviewer = env.settings.reviewer_cli;
    let Some(template) = effective_template(&env.settings) else {
        return Err(Error::Review(
            "no reviewer is chosen: set Reviewer CLI to codex or copilot in Settings".into(),
        ));
    };
    reviewable(&req.diff)?;
    let timeout = env.settings.review_timeout_secs.max(1);
    let store = ReviewStore::new(env.dirs.reviews_file());
    let now = OffsetDateTime::now_utc();
    if let Some(r) = store.running_for(req.key(), now, Duration::from_secs(timeout) + GRACE * 4)? {
        return Err(Error::Review(format!(
            "a review of {} is already running (started {}); wait for it to finish",
            req.key(),
            crate::events::format_ts(r.started.at)
        )));
    }

    let id = SessionId::generate().to_string();
    let dir = env.dirs.reviews_dir().join(&id);
    fs::create_dir_all(&dir).map_err(|e| Error::io("create", &dir, e))?;
    let files = collect_files(&req.diff);
    let ticket = req
        .ticket_text
        .as_ref()
        .map(|(t, b)| (t.as_str(), b.as_str()));
    let scope = req.scope_label();
    let prompt = build(&PromptInput {
        scope: &scope,
        ticket,
        files: &files,
    });
    let (prompt_file, schema_file, output_file) = (
        dir.join("prompt.md"),
        dir.join("schema.json"),
        dir.join("output.txt"),
    );
    let write = |p: &Path, text: &str| fs::write(p, text).map_err(|e| Error::io("write", p, e));
    write(&prompt_file, &prompt.text)?;
    write(&schema_file, SCHEMA_JSON)?;
    let cmd = render(
        &template,
        &Placeholders {
            prompt_file: &prompt_file,
            schema_file: &schema_file,
            output_file: &output_file,
            cwd: &req.cwd,
        },
    )?;
    let job = Job {
        program: cmd.program,
        args: cmd.args,
        cwd: req.cwd.clone(),
        stdin_file: prompt_file,
        stdout_file: dir.join("stdout.txt"),
        stderr_file: dir.join("stderr.txt"),
        result_file: dir.join("result.json"),
        pid_file: Some(dir.join("reviewer.pid")),
        timeout_secs: timeout,
    };
    let job_file = dir.join("job.json");
    job.write(&job_file)?;

    let terminal = env.service.spawn(SpawnSpec {
        program: Some(env.launcher.program.clone()),
        args: env.launcher.args.clone(),
        cwd: Some(req.cwd.clone()),
        env: vec![(ENV_JOB.into(), job_file.to_string_lossy().into_owned())],
        env_remove: Vec::new(),
        size: GridSize {
            cols: 160,
            lines: 40,
        },
    })?;
    let started = Started {
        id: id.clone(),
        reviewer: reviewer.as_str().into(),
        prompt_version: PROMPT_VERSION.into(),
        scope: req.scope,
        ticket: req.ticket.clone(),
        session: req.session.clone(),
        workspace: req.workspace.clone(),
        repo: req.diff.repo.clone(),
        from: req.diff.from.clone(),
        to: req.diff.to.clone(),
        files: req.diff.files.len(),
        omitted: prompt.omitted.len(),
        pid: std::process::id(),
        terminal: Some(terminal.0),
        dir: dir.to_string_lossy().into_owned(),
        at: now,
    };
    store.append_started(&started)?;

    let handle = env.service.get(terminal);
    let exited = handle
        .as_ref()
        .and_then(|h| h.wait_exit(Duration::from_secs(timeout) + GRACE));
    let mut killed = false;
    if exited.is_none()
        && let Some(h) = &handle
    {
        h.kill();
        killed = true;
    }
    let result = JobResult::read(&job.result_file);
    if result.is_none() {
        // The runner never finished (cancelled, or hung): its terminal's kill does not reach
        // the reviewer, so end the reviewer's tree here.
        if let Some(f) = &job.pid_file {
            kill_orphan(f);
        }
    }
    let stdout = read_text(&job.stdout_file);
    let output = read_text(&output_file);
    finish(
        &env.dirs,
        &store,
        &started,
        &dir,
        FinishInput {
            result,
            killed,
            terminal_exit: exited,
            stdout: &stdout,
            output: &output,
        },
        Some(terminal),
    )
}

struct FinishInput<'a> {
    result: Option<JobResult>,
    killed: bool,
    terminal_exit: Option<u32>,
    stdout: &'a str,
    output: &'a str,
}

fn finish(
    dirs: &Dirs,
    store: &ReviewStore,
    started: &Started,
    dir: &Path,
    input: FinishInput<'_>,
    terminal: Option<TerminalId>,
) -> Result<Outcome> {
    let cards = CardStore::new(dirs.cards_file());
    let exit = input.result.as_ref().and_then(|r| r.exit).or_else(|| {
        input
            .terminal_exit
            .filter(|_| input.result.is_none())
            .and_then(|c| i32::try_from(c).ok())
    });
    let timed_out = input.killed || input.result.as_ref().is_some_and(|r| r.timed_out);
    let runner_error = input.result.as_ref().and_then(|r| r.error.clone());
    let raw = if input.stdout.trim().is_empty() {
        read_text(&dir.join("stderr.txt"))
    } else {
        input.stdout.to_owned()
    };
    let raw_tail = tail(&raw, TAIL_CHARS);

    let (status, findings, source, summary, error, new_cards): (_, usize, _, _, _, Vec<Card>) =
        if timed_out {
            let why = runner_error.unwrap_or_else(|| "it did not answer in time".into());
            let card = failed_card(started, "timed out", &why, &raw_tail);
            (Status::Timeout, 0, None, None, Some(why), vec![card])
        } else {
            let output = (!input.output.trim().is_empty()).then_some(input.output);
            match extract(output, input.stdout) {
                Ok((f, src)) => {
                    let log = cards.load()?;
                    let created = cards_for(started, &f, &log.cards);
                    (
                        Status::Ok,
                        f.findings.len(),
                        Some(src.as_str().to_owned()),
                        Some(f.summary.clone()),
                        None,
                        created,
                    )
                }
                Err(no) => {
                    let cancelled = input.result.is_none();
                    let failed =
                        cancelled || runner_error.is_some() || exit.is_some_and(|c| c != 0);
                    if failed {
                        let why = runner_error.unwrap_or_else(|| {
                            if cancelled {
                                "cancelled: the review's terminal was closed before the reviewer finished".to_owned()
                            } else {
                                format!("it exited with code {}", exit.unwrap_or(-1))
                            }
                        });
                        let card = failed_card(started, "failed", &why, &raw_tail);
                        (Status::Failed, 0, None, None, Some(why), vec![card])
                    } else {
                        let card = invalid_card(started, &no.reason, &raw_tail);
                        (Status::Invalid, 0, None, None, Some(no.reason), vec![card])
                    }
                }
            }
        };
    for c in &new_cards {
        cards.append_created(c)?;
    }
    let shown = if status == Status::Ok {
        new_cards
            .iter()
            .filter(|c| super::cards::is_finding(c))
            .count()
    } else {
        0
    };
    let finished = Finished {
        status,
        exit: exit.or(timed_out.then_some(TIMEOUT_EXIT)),
        findings,
        cards: shown,
        source,
        summary,
        error: error.clone(),
        at: OffsetDateTime::now_utc(),
    };
    store.append_finished(&started.id, &finished)?;
    Ok(Outcome {
        id: started.id.clone(),
        status,
        exit: finished.exit,
        findings,
        cards: new_cards,
        error,
        terminal,
        dir: dir.to_path_buf(),
    })
}
