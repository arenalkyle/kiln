//! The Ghosts' director in the app (59.1). It runs on its own thread, since a step's start
//! fetches and a pull request asks GitHub, and it goes on without a window, as the terminals do.
//! The thread publishes a [`Snapshot`] that the area takes in on a timer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use gpui::Context;
use kiln_core::Workspace;
use kiln_core::digest::DigestCache;
use kiln_core::dirs::Dirs;
use kiln_core::ghost::director::{
    Director, Programs, Windowless, directed, load_state_of, log_file, read_ghost_log,
    request_stop, stop_requests, take_back_stop, take_start_requests,
};
use kiln_core::ghost::queue;
use kiln_core::ghost::stage::{Run, Todo};
use kiln_core::ghost::take;
use kiln_core::git::worktree::Worktrees;
use kiln_core::github::GhCli;
use kiln_core::index::Index;
use kiln_core::session::{Binding, SessionId, StartOptions, default_hook_path, is_ghost};
use kiln_core::settings::{MergeRule, Settings};
use kiln_core::terminal::TerminalId;
use kiln_core::ticket::{State, Ticket, is_agent_ready, resolve_repo};
use kiln_core::ticket_usage::UsageCounter;
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::{Tokens, UsageStore};
use kiln_core::windows::WindowId;
use serde_json::Value;

use super::TerminalArea;
use crate::ghosts_model::{self, Facts, QueuedFacts, RunFacts, Snapshot};

const TICK: Duration = Duration::from_secs(1);
const BETWEEN_STEPS: Duration = Duration::from_secs(10);
/// How often the area looks for a new snapshot.
const TAKE_EVERY: Duration = Duration::from_millis(500);
/// How long quitting waits for the running steps to end.
pub(crate) const QUIT_WAIT: Duration = Duration::from_secs(15);

/// How a start went, sent back by the thread.
pub(crate) type Started = flume::Receiver<Result<(), String>>;

enum Command {
    Start(String, flume::Sender<Result<(), String>>),
    Stop(String),
    Dismiss,
    Quit,
}

#[derive(Default)]
struct LogCache {
    stamp: Option<(u64, SystemTime)>,
    lines: Vec<Value>,
}

impl LogCache {
    fn read(&mut self, dirs: &Dirs) -> (&[Value], bool) {
        let stamp = std::fs::metadata(log_file(dirs))
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        let changed = stamp != self.stamp;
        if changed {
            self.stamp = stamp;
            self.lines = read_ghost_log(dirs);
        }
        (&self.lines, changed)
    }
}

/// The snapshot the thread published last, until the area takes it.
type Published = Arc<Mutex<Option<Snapshot>>>;

fn lock(published: &Published) -> MutexGuard<'_, Option<Snapshot>> {
    published.lock().unwrap_or_else(|e| e.into_inner())
}

/// The thread that directs. Dropping it asks it to end.
struct Host {
    /// The root of the Workspace it directs.
    root: PathBuf,
    send: mpsc::Sender<Command>,
    published: Published,
    ended: mpsc::Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl Host {
    fn spawn(
        ws: Workspace,
        dirs: Dirs,
        make: impl Fn() -> Result<Director, String> + Send + 'static,
    ) -> Option<Self> {
        let (send, receive) = mpsc::channel();
        let (done, ended) = mpsc::channel();
        let published = Published::default();
        let out = Arc::clone(&published);
        let root = ws.root().to_path_buf();
        let thread = std::thread::Builder::new()
            .name("kiln-ghosts".into())
            .spawn(move || {
                Worker::new(ws, dirs).work(&receive, &out, make);
                let _ = done.send(());
            })
            .map_err(|e| eprintln!("kiln: cannot direct Ghosts: {e}"))
            .ok()?;
        Some(Self {
            root,
            send,
            published,
            ended,
            thread: Some(thread),
        })
    }

    fn begin_shutdown(&mut self) {
        let _ = self.send.send(Command::Quit);
    }

    fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Ends the running steps and waits for that, as far as [`QUIT_WAIT`].
    fn shutdown(&mut self) {
        self.begin_shutdown();
        if self.ended.recv_timeout(QUIT_WAIT).is_ok()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.send.send(Command::Quit);
    }
}

/// What the thread keeps between ticks.
struct Worker {
    ws: Workspace,
    dirs: Dirs,
    digests: DigestCache,
    counter: UsageCounter,
    /// When the director last had a step running, how many, and on which Tickets.
    busy: Option<(Instant, usize, BTreeSet<String>)>,
    last: Snapshot,
    log: LogCache,
    error: Option<String>,
    dismissed: Option<String>,
}

impl Worker {
    fn new(ws: Workspace, dirs: Dirs) -> Self {
        Self {
            ws,
            dirs,
            digests: DigestCache::default(),
            counter: UsageCounter::default(),
            busy: None,
            last: Snapshot::default(),
            log: LogCache::default(),
            error: None,
            dismissed: None,
        }
    }

    fn work(
        mut self,
        commands: &mpsc::Receiver<Command>,
        out: &Published,
        make: impl Fn() -> Result<Director, String>,
    ) {
        let mut director: Option<Director> = None;
        let mut settings = Settings::default();
        loop {
            let command = match commands.recv_timeout(TICK) {
                Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(command) => Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
            };
            if let Some(snapshot) = self.tick(command, &mut director, &mut settings, &make) {
                *lock(out) = Some(snapshot);
            }
        }
        if let Some(mut d) = director
            && let Err(e) = d.shutdown()
        {
            eprintln!("kiln: the Ghosts did not end cleanly: {e}");
        }
    }

    fn tick(
        &mut self,
        command: Option<Command>,
        director: &mut Option<Director>,
        settings: &mut Settings,
        make: &impl Fn() -> Result<Director, String>,
    ) -> Option<Snapshot> {
        let mut error = None;
        let mut acted = false;
        match Settings::load_from(&self.dirs) {
            Ok(read) => *settings = read,
            Err(e) => error = Some(e.to_string()),
        }
        let left_working = || {
            load_state_of(&self.dirs, &self.ws)
                .is_ok_and(|(s, _)| s.runs.values().any(|r| r.running))
        };
        if director.is_none() && (settings.ghosts.on || left_working()) {
            match make() {
                Ok(made) => *director = Some(made),
                Err(e) if settings.ghosts.on || directed(&self.dirs).is_none() => error = Some(e),
                Err(_) => {}
            }
        }
        match command {
            Some(Command::Start(ticket, reply)) => {
                let started = match director.as_mut() {
                    Some(d) => self.start(d, settings, Some(&ticket)),
                    None if !settings.ghosts.on => Err("Ghosts are off".to_owned()),
                    None => Err(error
                        .clone()
                        .unwrap_or_else(|| "Ghosts are not being directed".to_owned())),
                };
                match &started {
                    Ok(()) => acted = true,
                    Err(e) => error = Some(e.clone()),
                }
                // Nobody waits any more once the caller has given up.
                let _ = reply.send(started);
            }
            Some(Command::Stop(ticket)) => {
                match request_stop(&self.dirs, Some(&self.ws), &ticket) {
                    Ok(()) => acted = true,
                    Err(e) => error = Some(e.to_string()),
                }
            }
            Some(Command::Dismiss) => self.dismissed = self.error.take(),
            _ => {}
        }
        if let Some(d) = director.as_mut() {
            match take_start_requests(&self.dirs, &self.ws) {
                Ok(wishes) => {
                    for wish in wishes {
                        match self.start(d, settings, wish.as_deref()) {
                            Ok(()) => acted = true,
                            Err(e) => error = Some(e),
                        }
                    }
                }
                Err(e) => error = Some(e.to_string()),
            }
            match d.tick(settings) {
                Ok(actions) => acted |= !actions.is_empty(),
                Err(e) => error = Some(e.to_string()),
            }
        }
        // Off with nothing running: let `kiln ghost` have the lock.
        if !settings.ghosts.on && director.as_ref().is_some_and(|d| !d.busy()) {
            *director = None;
        }
        let mut snapshot = self.read(settings, director.as_ref()).unwrap_or_else(|e| {
            error = Some(e.to_string());
            self.last.clone()
        });
        self.keep_error(error, acted);
        snapshot.error.clone_from(&self.error);
        (snapshot != self.last).then(|| {
            self.last = snapshot.clone();
            snapshot
        })
    }

    fn keep_error(&mut self, new: Option<String>, acted: bool) {
        if self.dismissed != new {
            self.dismissed = None;
        }
        match new {
            Some(e) if self.dismissed.is_none() => self.error = Some(e),
            None if acted => self.error = None,
            _ => {}
        }
    }

    fn start(
        &self,
        director: &mut Director,
        settings: &Settings,
        ticket: Option<&str>,
    ) -> Result<(), String> {
        if let Some(ticket) = ticket {
            self.allowed(ticket)?;
        }
        take_back_stop(&self.ws, &self.dirs, settings, ticket)
            .and_then(|()| director.restart(ticket))
            .map_err(|e| e.to_string())
    }

    fn allowed(&self, ticket: &str) -> Result<(), String> {
        let ready = || -> kiln_core::Result<bool> {
            let mut index = Index::open(&self.ws, &self.dirs)?;
            index.sync()?;
            let file = Ticket::read(&index.resolve(ticket)?.path)?;
            Ok(is_agent_ready(&self.dirs, &self.ws, &file))
        };
        match ready() {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("{ticket} is not allowed for Ghosts")),
            Err(e) => Err(e.to_string()),
        }
    }

    /// The snapshot as of now.
    fn read(
        &mut self,
        settings: &Settings,
        director: Option<&Director>,
    ) -> kiln_core::Result<Snapshot> {
        let (own, _) = load_state_of(&self.dirs, &self.ws)?;
        let state = director.map_or(own, |d| d.state().clone());
        let running = state.runs.values().filter(|r| r.running).count();
        if director.is_some_and(Director::busy) {
            let on = state.runs.values().filter(|r| r.running);
            let on = on.map(|r| r.ticket.clone()).collect();
            self.busy = Some((Instant::now(), running.max(1), on));
        }
        // Between a step and the next, the Ghost still counts: Kiln must not quit in the gap.
        let own = self.busy.as_ref();
        let own = own.filter(|(at, ..)| at.elapsed() < BETWEEN_STEPS);
        let mut merging = BTreeSet::new();
        if director.is_some() && settings.ghosts.on {
            merging = to_be_merged(settings, &state.runs, &stop_requests(&self.dirs, &self.ws));
        }
        if let Some((.., on)) = own {
            merging.retain(|t| !on.contains(t));
        }
        let mut snapshot = Snapshot {
            running,
            own: own.map_or(0, |(_, n, _)| *n),
            merging: merging.len(),
            allowed: settings.ghosts.max_running,
            failed: Some(
                state
                    .runs
                    .values()
                    .filter(|r| r.failed)
                    .map(|r| r.ticket.clone())
                    .collect(),
            ),
            ..Snapshot::default()
        };
        // Nothing to read for someone who never used Ghosts.
        if !settings.ghosts.on && state.runs.is_empty() {
            return Ok(snapshot);
        }
        let now = OffsetDateTime::now_utc();
        let mut index = Index::open(&self.ws, &self.dirs)?;
        index.sync()?;
        let sessions = index.sessions()?;
        let repo_name = |path: &std::path::Path| {
            let value = path.to_string_lossy();
            resolve_repo(&settings.repos, &value).map_or_else(
                |_| {
                    let name = path.file_name().unwrap_or_default();
                    name.to_string_lossy().into_owned()
                },
                |r| r.name,
            )
        };
        let mut used = |id: &str| -> u64 {
            let models = self
                .counter
                .session_total(&self.ws, &self.dirs, &sessions, id);
            models.map_or(0, |m| m.values().map(Tokens::total).sum())
        };
        let worktrees = Worktrees::new(&self.dirs).list()?;
        let mut runs = Vec::new();
        for run in state.runs.values() {
            let found = index.resolve(&run.ticket).ok();
            let blocked_by = match &found {
                Some(t) if !run.running => index
                    .blockers(&t.id)?
                    .into_iter()
                    .find(|b| b.state != State::Done && !below(&state.runs, run, &b.id.to_string()))
                    .map(|b| b.id.to_string()),
                _ => None,
            };
            let session = run.session.as_deref().filter(|_| run.running);
            runs.push(RunFacts {
                title: found.map(|t| t.title).unwrap_or_default(),
                repo: repo_name(&run.repo),
                branch: worktrees
                    .iter()
                    .find(|w| w.path == run.worktree)
                    .map(|w| w.branch.clone()),
                doing: session.and_then(|id| doing(&mut self.digests, &self.dirs, id, run)),
                unbooked: session.map_or(0, &mut used),
                blocked_by,
                run: run.clone(),
            });
        }
        let mut queued = Vec::new();
        if settings.ghosts.on {
            let found = queue::read(&self.ws, &self.dirs, settings, &state.runs)?;
            let ready = found.ready.iter().map(|c| (c.ticket.clone(), None));
            let held = found.held.iter().map(|(t, b)| (t.clone(), Some(b.clone())));
            for (ticket, blocked_by) in ready.chain(held) {
                let account = found
                    .ready
                    .iter()
                    .find(|c| c.ticket == ticket)
                    .and_then(|c| c.account.clone());
                let of = index.resolve(&ticket)?;
                let repo = match index.repo_of(&of.id)? {
                    Some((value, _)) => {
                        resolve_repo(&settings.repos, &value).map_or(value, |r| r.name)
                    }
                    None => String::new(),
                };
                queued.push(QueuedFacts {
                    title: of.title,
                    ticket,
                    repo,
                    account,
                    blocked_by,
                });
            }
        }
        let today = now.date();
        for s in sessions.iter().filter(|s| s.started_at.date() == today) {
            if SessionId::parse(&s.id).is_ok_and(|id| is_ghost(&self.dirs, &id)) {
                snapshot.tokens_today += used(&s.id);
            }
        }
        let five = UsageStore::load(&self.dirs.usage_file())
            .report(now)
            .limits
            .five_hour;
        let facts = Facts {
            on: settings.ghosts.on,
            allowed: settings.ghosts.max_running,
            stop_at_percent: settings.ghosts.stop_at_percent,
            used: five
                .map(|l| BTreeMap::from([(None, l.used_percentage)]))
                .unwrap_or_default(),
            runs,
            queued,
            stop: stop_requests(&self.dirs, &self.ws),
            taken: take::taken(&self.dirs, &self.ws)?,
            log: self.log.read(&self.dirs).0.to_vec(),
            // In steps of 10 s, so that a waiting Ghost does not repaint the window each second.
            now: now.unix_timestamp() / 10 * 10,
        };
        snapshot.rows = ghosts_model::rows(&facts);
        Ok(snapshot)
    }
}

/// The Tickets whose pull request Kiln will merge once the checks pass, with nothing asked of
/// the user first.
fn to_be_merged(
    settings: &Settings,
    runs: &BTreeMap<String, Run>,
    stop: &BTreeSet<String>,
) -> BTreeSet<String> {
    let when_green = |run: &Run| {
        let mut repos = settings.repos.iter();
        repos.any(|r| r.path == run.repo && r.merge == MergeRule::WhenGreen)
    };
    runs.values()
        .filter(|r| r.todo == Todo::Watch && !r.merged && !r.failed && !r.stopped && !r.taken)
        .filter(|r| r.cards.is_empty() && r.pr_card.is_none() && when_green(r))
        .filter(|r| !stop.contains("*") && !stop.contains(&r.ticket))
        .filter(|r| {
            let mut followers = runs.values().filter(|f| f.with.as_ref() == Some(&r.ticket));
            !followers.any(|f| f.stopped || stop.contains(&f.ticket))
        })
        .map(|r| r.ticket.clone())
        .collect()
}

/// The latest open call of the step's Session, from its hook events.
fn doing(digests: &mut DigestCache, dirs: &Dirs, session: &str, run: &Run) -> Option<String> {
    let log = dirs.events_dir().join(format!("{session}.jsonl"));
    let root = run.worktree.to_string_lossy();
    let tracker = digests.refreshed(session, &log, &root, &[]).ok()?;
    tracker.digest().live.doing?.text
}

/// Whether `blocker` is one the run's branch already starts from.
fn below(runs: &BTreeMap<String, Run>, run: &Run, blocker: &str) -> bool {
    run.below.as_deref() == Some(blocker) || runs.get(blocker).is_some_and(|b| b.merged)
}

/// The director for real: Claude, the check commands and GitHub.
fn director(ws: Workspace, dirs: Dirs) -> Result<Director, String> {
    let programs = Programs {
        ws: ws.clone(),
        dirs: dirs.clone(),
        hook: default_hook_path().map_err(|e| e.to_string())?,
    };
    let made = Director::new(ws, dirs, Arc::new(Windowless(programs)));
    let made = made.map_err(|e| e.to_string())?;
    Ok(made.with_github(Arc::new(GhCli::default())))
}

/// The Ghosts as the area knows them.
#[derive(Default)]
pub(crate) struct Ghosts {
    host: Option<Host>,
    /// Asked to end after a Workspace switch, and perhaps still ending their steps.
    retiring: Vec<Host>,
    looked: Option<PathBuf>,
    view: Snapshot,
    /// Tickets being taken over, waiting for their step to end.
    opening: BTreeSet<String>,
    links: Links,
    ending: bool,
}

/// The Sessions that hold a Ticket taken over, as this process knows them.
#[derive(Default)]
struct Links {
    /// The Workspace whose saved links are loaded.
    root: Option<PathBuf>,
    /// Ticket by Session: the saved link, and a pane it moved on from that is still open.
    open: BTreeMap<String, String>,
    /// The Sessions this process has had a pane, or a starting one, for.
    live: BTreeSet<String>,
    /// What `open` held for the Workspaces switched away from, by root.
    kept: BTreeMap<PathBuf, BTreeMap<String, String>>,
}

impl Links {
    /// Takes in the saved links of the Workspace at `root`, Session by Ticket.
    fn load(&mut self, root: &Path, stored: BTreeMap<String, String>) {
        if let Some(old) = self.root.replace(root.to_owned()) {
            self.kept.insert(old, std::mem::take(&mut self.open));
        }
        self.open = self.kept.remove(root).unwrap_or_default();
        self.open.extend(stored.into_iter().map(|(t, s)| (s, t)));
    }

    fn start(&mut self, session: &str, ticket: &str) {
        self.open.retain(|_, t| t != ticket);
        self.open.insert(session.to_owned(), ticket.to_owned());
        self.live.insert(session.to_owned());
    }

    /// Moves the link of `old` to `new`; the Ticket, if `old` held one. A pane of `old` that is
    /// there goes on holding it too.
    fn relink(&mut self, old: &str, new: &str) -> Option<String> {
        let ticket = self.open.get(old)?.clone();
        if !self.live.contains(old) {
            self.open.remove(old);
        }
        self.open.insert(new.to_owned(), ticket.clone());
        self.live.insert(new.to_owned());
        Some(ticket)
    }

    /// Drops the Sessions whose pane is gone; the Tickets no Session holds any more. A link
    /// this process never had a pane for stays.
    fn gone(&mut self, present: &BTreeSet<&str>) -> Vec<String> {
        let here = self.open.keys().filter(|s| present.contains(s.as_str()));
        self.live.extend(here.cloned());
        let closed: Vec<String> = self
            .open
            .keys()
            .filter(|s| self.live.contains(*s) && !present.contains(s.as_str()))
            .cloned()
            .collect();
        let mut tickets: Vec<String> = closed.iter().filter_map(|s| self.open.remove(s)).collect();
        tickets.retain(|t| !self.open.values().any(|held| held == t));
        tickets.dedup();
        tickets
    }

    /// Why a Ticket with no pane can be neither opened nor given back yet.
    fn waits(
        &self,
        ticket: &str,
        starting: bool,
        restorable: impl Fn(&str) -> bool,
    ) -> Option<&'static str> {
        let mut sessions = self.open.iter().filter(|(_, t)| *t == ticket);
        sessions.find_map(|(s, _)| match self.live.contains(s) {
            true => starting.then_some("its Session is still starting"),
            false => restorable(s)
                .then_some("its Session waits to be restored: restore or dismiss that first"),
        })
    }
}

impl Ghosts {
    pub(super) fn shutdown(&mut self) {
        let hosts = self.host.take().into_iter();
        for mut host in hosts.chain(std::mem::take(&mut self.retiring)) {
            host.shutdown();
        }
    }
}

impl TerminalArea {
    pub(crate) fn begin_ghost_shutdown(&mut self, cx: &mut Context<Self>) -> bool {
        let ghosts = &mut self.ghosts;
        for host in ghosts.host.iter_mut().chain(&mut ghosts.retiring) {
            host.begin_shutdown();
        }
        self.ghosts.ending = !self.ghosts_ended();
        cx.notify();
        self.ghosts.ending
    }

    pub(crate) fn ghosts_ended(&self) -> bool {
        let mut hosts = self.ghosts.host.iter().chain(&self.ghosts.retiring);
        hosts.all(Host::ended)
    }

    pub(crate) fn ghosts_ending(&self) -> bool {
        self.ghosts.ending
    }

    pub(crate) fn abandon_ghosts(&mut self) {
        self.ghosts.host = None;
        self.ghosts.retiring.clear();
    }

    pub(crate) fn dismiss_ghost_error(&mut self, cx: &mut Context<Self>) {
        if self.tell_ghosts(Command::Dismiss).is_err() {
            self.ghosts.view.error = None;
            cx.notify();
        }
    }

    /// Watches for Ghosts to direct: now if Ghosts have run before, else once they are on.
    pub(super) fn start_ghosts(&mut self, cx: &mut Context<Self>) {
        self.direct_saved_ghosts();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TAKE_EVERY).await;
                if this.update(cx, |a, cx| a.take_ghosts(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn direct_saved_ghosts(&mut self) {
        self.ghosts.looked = self.workspace().map(|ws| ws.root().to_path_buf());
        let saved = |ws| load_state_of(&self.dirs, ws).is_ok_and(|(s, _)| !s.runs.is_empty());
        if self.workspace().is_some_and(saved) {
            self.direct_ghosts();
        }
    }

    fn direct_ghosts(&mut self) {
        let Some((ws, _)) = self.context.clone() else {
            return;
        };
        let dirs = self.dirs.clone();
        let make = {
            let (ws, dirs) = (ws.clone(), dirs.clone());
            move || director(ws.clone(), dirs.clone())
        };
        self.ghosts.host = Host::spawn(ws, dirs, make);
    }

    /// Ends the director of a Workspace that is no longer open and starts one for the new one,
    /// without waiting: the new one gets the lock once the old one let go.
    fn follow_workspace(&mut self, cx: &mut Context<Self>) {
        let root = self.workspace().map(Workspace::root);
        let host = self.ghosts.host.as_ref();
        if host.is_none() {
            if root != self.ghosts.looked.as_deref() {
                self.direct_saved_ghosts();
            }
            return;
        }
        if !host.is_some_and(|h| root.is_some_and(|r| r != h.root)) {
            return;
        }
        if let Some(host) = self.ghosts.host.take() {
            let _ = host.send.send(Command::Quit);
            let running = |h: &Host| h.thread.as_ref().is_some_and(|t| !t.is_finished());
            self.ghosts.retiring.retain(running);
            self.ghosts.retiring.push(host);
        }
        self.ghosts.view = Snapshot::default();
        // Their holds stay, in the other Workspace.
        self.ghosts.opening.clear();
        self.direct_ghosts();
        cx.notify();
    }

    fn take_ghosts(&mut self, cx: &mut Context<Self>) {
        if self.ghosts.ending {
            return;
        }
        self.follow_workspace(cx);
        self.link_ghosts(cx);
        self.give_back_closed(cx);
        if self.ghosts.host.is_none() && self.settings().is_some_and(|s| s.ghosts.on) {
            self.direct_ghosts();
        }
        let new = self
            .ghosts
            .host
            .as_ref()
            .and_then(|h| lock(&h.published).take());
        if let Some(view) = new {
            self.ghosts.view = view;
            cx.notify();
        }
    }

    /// Ghosts this Kiln directs that are at work: what quitting would end.
    pub(crate) fn ghost_work(&self) -> usize {
        self.ghosts.view.own
    }

    /// What quitting would leave undone: those at work and those waiting to be merged.
    pub(crate) fn ghost_quit_work(&self) -> usize {
        self.ghosts.view.own + self.ghosts.view.merging
    }

    /// Tests only: the Workspace the director thread was started for.
    #[cfg(test)]
    pub(crate) fn directed_root(&self) -> Option<&std::path::Path> {
        self.ghosts.host.as_ref().map(|h| h.root.as_path())
    }

    /// Tests only: directs with `runner`, so that no built hook or agent is needed.
    #[cfg(test)]
    pub(crate) fn direct_ghosts_with(
        &mut self,
        runner: Arc<dyn kiln_core::ghost::director::Runner>,
    ) {
        let Some((ws, _)) = self.context.clone() else {
            return;
        };
        let dirs = self.dirs.clone();
        let make = {
            let (ws, dirs) = (ws.clone(), dirs.clone());
            move || {
                Director::new(ws.clone(), dirs.clone(), Arc::clone(&runner))
                    .map_err(|e| e.to_string())
            }
        };
        self.ghosts.shutdown();
        self.ghosts.host = Host::spawn(ws, dirs, make);
    }

    /// Tests only: ends the director and its steps.
    #[cfg(test)]
    pub(crate) fn end_ghosts(&mut self) {
        self.ghosts.shutdown();
    }

    /// What the Ghosts panel and its button show.
    pub fn ghosts(&self) -> &Snapshot {
        &self.ghosts.view
    }

    /// Lets the director work on `ticket` again or anew: takes back a stop and starts a failed
    /// run over. It then starts by the queue's rules, so the Ticket must be allowed. The phone
    /// (63.2) calls this too. The director says on the returned channel how it went.
    pub(crate) fn start_ghost(&mut self, ticket: &str) -> Result<Started, String> {
        if !self.settings().is_some_and(|s| s.ghosts.on) {
            return Err("Ghosts are off".to_owned());
        }
        let (reply, started) = flume::bounded(1);
        self.tell_ghosts(Command::Start(ticket.to_owned(), reply))?;
        Ok(started)
    }

    /// [`Self::start_ghost`] for the panel: why it did not start becomes a notice.
    pub(crate) fn start_ghost_noting(&mut self, ticket: String, cx: &mut Context<Self>) {
        let started = self.start_ghost(&ticket);
        cx.spawn(async move |this, cx| {
            let done = match started {
                Ok(started) => started
                    .recv_async()
                    .await
                    .unwrap_or_else(|_| Err("Ghosts are not being directed".to_owned())),
                Err(e) => Err(e),
            };
            if let Err(e) = done {
                let why = format!("Cannot start the Ghost on {ticket}: {e}");
                let _ = this.update(cx, |a, cx| a.set_notice(why, cx));
            }
        })
        .detach();
    }

    /// Ends the Ghost on `ticket`; its worktree stays.
    pub fn stop_ghost(&mut self, ticket: &str) -> Result<(), String> {
        if self.ghosts.host.is_some() {
            return self.tell_ghosts(Command::Stop(ticket.to_owned()));
        }
        let ws = self.workspace().ok_or("no Workspace is open")?;
        request_stop(&self.dirs, Some(ws), ticket).map_err(|e| e.to_string())
    }

    /// Takes `ticket` over (59.2): its step ends after the tool call it is in, and its
    /// conversation is resumed in a new tab of `window`, in the Ghost's worktree.
    pub fn open_ghost(&mut self, window: WindowId, ticket: &str, cx: &mut Context<Self>) {
        self.link_ghosts(cx);
        if let Some(terminal) = self.ghost_terminal(ticket) {
            self.show_numbered(window, terminal, cx);
            return;
        }
        if self.ghost_waits(ticket, cx) {
            return;
        }
        let Some((ws, _)) = self.context.clone() else {
            return;
        };
        let ticket = ticket.to_owned();
        if !self.ghosts.opening.insert(ticket.clone()) {
            return;
        }
        let dirs = self.dirs.clone();
        cx.spawn(async move |this, cx| {
            let held = {
                let (ws, dirs, ticket) = (ws.clone(), dirs.clone(), ticket.clone());
                cx.background_executor()
                    .spawn(async move { take::take_over(&dirs, &ws, &ticket) })
                    .await
            };
            let ready = match held {
                Err(e) => Err(e.to_string()),
                Ok(()) => loop {
                    cx.background_executor().timer(TAKE_EVERY).await;
                    // Given back meanwhile, or another Workspace.
                    let wanted = this.update(cx, |a, _| a.ghosts.opening.contains(&ticket));
                    if !wanted.unwrap_or(false) {
                        return;
                    }
                    let (ws, dirs, ticket) = (ws.clone(), dirs.clone(), ticket.clone());
                    let found = cx.background_executor().spawn(async move {
                        let Some(run) = take::ready(&dirs, &ws, &ticket)? else {
                            return Ok(None);
                        };
                        match take::takeover_refusal(&dirs, &run.worktree)? {
                            Some(why) => Err(kiln_core::Error::Session(why)),
                            None => Ok(Some(run)),
                        }
                    });
                    match found.await {
                        Ok(None) => {}
                        Ok(Some(run)) => break Ok(run),
                        Err(e) => break Err(e.to_string()),
                    }
                },
            };
            let _ = this.update(cx, |a, cx| {
                if a.ghosts.opening.remove(&ticket) {
                    a.resume_ghost(window, ticket, ready, cx);
                }
            });
        })
        .detach();
    }

    fn resume_ghost(
        &mut self,
        window: WindowId,
        ticket: String,
        ready: Result<Run, String>,
        cx: &mut Context<Self>,
    ) {
        let started = ready.and_then(|run| {
            let (_, settings) = self.context.clone().ok_or("no Workspace is open")?;
            let resume = match run.todo {
                Todo::Review => run.review.or(run.conversation),
                _ => run.conversation,
            };
            let opts = StartOptions {
                shell: Some(self.new_shell()),
                resume,
                account: run.account,
                ..StartOptions::default()
            };
            let binding = Binding::Ticket(ticket.clone());
            self.launch_session(window, &settings, binding, run.worktree, opts, cx)
        });
        match started {
            Ok(session) => {
                let session = session.to_string();
                self.ghosts.links.start(&session, &ticket);
                self.save_link(ticket, session, cx);
            }
            Err(why) => {
                self.set_notice(format!("Could not open the Ghost on {ticket}: {why}"), cx);
                self.release_ghost(ticket, cx);
            }
        }
    }

    /// Gives `ticket` back: closes its Session, asking first if Claude is at work, and lets the
    /// director go on from what is in the worktree.
    pub fn give_back_ghost(&mut self, ticket: &str, cx: &mut Context<Self>) {
        self.link_ghosts(cx);
        self.ghosts.opening.remove(ticket);
        match self.ghost_terminal(ticket) {
            // Given back once it is gone.
            Some(terminal) => self.close_tab(terminal, cx),
            None if self.ghost_waits(ticket, cx) => {}
            None => {
                self.ghosts.links.open.retain(|_, t| t != ticket);
                self.release_ghost(ticket.to_owned(), cx);
            }
        }
    }

    /// Whether a pane of `ticket` is still to come, saying so if one is.
    fn ghost_waits(&mut self, ticket: &str, cx: &mut Context<Self>) -> bool {
        let restorable = |session: &str| {
            self.restore_progress().is_some()
                || self.restore_offer().is_some_and(|o| {
                    let mut tabs = o.file.tabs().into_iter();
                    tabs.any(|t| t.session.as_deref() == Some(session))
                })
        };
        let why = self
            .ghosts
            .links
            .waits(ticket, self.starting > 0, restorable);
        if let Some(why) = why {
            self.set_notice(format!("The Ghost on {ticket}: {why}"), cx);
        }
        why.is_some()
    }

    /// Loads the saved links of the open Workspace, once: after a start and a Workspace switch.
    fn link_ghosts(&mut self, cx: &mut Context<Self>) {
        let Some((ws, _)) = &self.context else {
            return;
        };
        if self.ghosts.links.root.as_deref() == Some(ws.root()) {
            return;
        }
        match take::links(&self.dirs, ws) {
            Ok(stored) => {
                let root = ws.root().to_owned();
                self.ghosts.links.load(&root, stored);
            }
            Err(e) => self.set_notice(format!("Could not read what is taken over: {e}"), cx),
        }
    }

    /// Moves a hold on to the Session that goes on for `old`.
    pub(super) fn relink_ghost(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        self.link_ghosts(cx);
        if let Some(ticket) = self.ghosts.links.relink(old, new) {
            self.save_link(ticket, new.to_owned(), cx);
        }
    }

    fn save_link(&mut self, ticket: String, session: String, cx: &mut Context<Self>) {
        let Some((ws, _)) = self.context.clone() else {
            return;
        };
        let dirs = self.dirs.clone();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { take::link(&dirs, &ws, &ticket, &session) })
                .await;
            if let Err(e) = done {
                let _ = this.update(cx, |a, cx| {
                    a.set_notice(format!("Could not save what is taken over: {e}"), cx);
                });
            }
        })
        .detach();
    }

    /// The Ticket the Session in `terminal` took over.
    pub(crate) fn ghost_of(&self, terminal: TerminalId) -> Option<&str> {
        let (session, _) = self.restore.agents.get(&terminal)?;
        self.ghosts.links.open.get(session).map(String::as_str)
    }

    fn ghost_terminal(&self, ticket: &str) -> Option<TerminalId> {
        let mut terminals = self.restore.agents.keys().copied();
        terminals.find(|id| self.ghost_of(*id) == Some(ticket))
    }

    /// A Session that is gone gives its Ticket back.
    fn give_back_closed(&mut self, cx: &mut Context<Self>) {
        // One that is still starting has no terminal yet.
        if self.starting > 0 {
            return;
        }
        let present = self.restore.agents.values();
        let present: BTreeSet<&str> = present.map(|(s, _)| s.as_str()).collect();
        for ticket in self.ghosts.links.gone(&present) {
            self.release_ghost(ticket, cx);
        }
    }

    fn release_ghost(&mut self, ticket: String, cx: &mut Context<Self>) {
        let Some((ws, _)) = self.context.clone() else {
            return;
        };
        let dirs = self.dirs.clone();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { take::give_back(&dirs, &ws, &ticket) })
                .await;
            if let Err(e) = done {
                let _ = this.update(cx, |a, cx| {
                    a.set_notice(format!("Could not give the Ticket back: {e}"), cx);
                });
            }
        })
        .detach();
    }

    fn tell_ghosts(&mut self, command: Command) -> Result<(), String> {
        let host = self.ghosts.host.as_ref();
        host.and_then(|h| h.send.send(command).ok())
            .ok_or_else(|| "Ghosts are not being directed".to_owned())
    }

    /// Tests only: what the director would have published.
    #[cfg(test)]
    pub(crate) fn set_ghosts(&mut self, view: Snapshot, cx: &mut Context<Self>) {
        self.ghosts.view = view;
        cx.notify();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use kiln_core::ghost::director::Runner;
    use kiln_core::ghost::run::{Step, StepResult};
    use kiln_core::settings::Repo;
    use kiln_core::ticket::create_ticket;

    use super::*;

    fn loaded(session: &str, ticket: &str) -> Links {
        let mut links = Links::default();
        let stored = BTreeMap::from([(ticket.to_owned(), session.to_owned())]);
        links.load(Path::new("ws"), stored);
        links
    }

    #[test]
    fn a_link_loaded_after_a_restart_holds_until_its_restored_pane_closes() {
        let mut links = loaded("old", "k-1");
        assert!(links.gone(&BTreeSet::new()).is_empty());
        assert!(links.waits("k-1", false, |s| s == "old").is_some());
        assert_eq!(links.relink("old", "new").as_deref(), Some("k-1"));
        assert!(links.gone(&BTreeSet::from(["new"])).is_empty());
        assert_eq!(links.gone(&BTreeSet::new()), ["k-1"]);
    }

    #[test]
    fn a_pane_still_starting_is_neither_opened_again_nor_given_back() {
        let mut links = Links::default();
        links.start("s", "k-1");
        assert!(links.waits("k-1", true, |_| false).is_some());
        assert!(links.waits("k-2", true, |_| false).is_none());
    }

    #[test]
    fn a_superseded_pane_still_holds_after_switching_away_and_back() {
        let mut links = Links::default();
        links.load(Path::new("ws"), BTreeMap::new());
        links.start("old", "k-1");
        links.relink("old", "new");
        links.load(Path::new("other"), BTreeMap::new());
        assert!(links.open.is_empty());
        let stored = BTreeMap::from([("k-1".to_owned(), "new".to_owned())]);
        links.load(Path::new("ws"), stored);
        assert!(links.gone(&BTreeSet::from(["old"])).is_empty());
        assert_eq!(links.gone(&BTreeSet::new()), ["k-1"]);
    }

    #[test]
    fn continuing_fresh_moves_the_link_and_keeps_the_hold_while_either_pane_is_open() {
        let mut links = Links::default();
        links.start("old", "k-1");
        assert_eq!(links.relink("old", "new").as_deref(), Some("k-1"));
        assert!(links.gone(&BTreeSet::from(["new"])).is_empty());
        assert!(links.relink("old", "other").is_none());
        assert_eq!(links.gone(&BTreeSet::new()), ["k-1"]);
    }

    #[test]
    fn the_thread_directs_while_on_and_lets_go_when_quitting() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("ws");
        std::fs::create_dir_all(&folder).unwrap();
        let ws = Workspace::init(&folder, "kiln").unwrap();
        let dirs = Dirs::new(temp.path().join("config"), temp.path().join("data"));
        std::fs::create_dir_all(temp.path().join("config")).unwrap();
        std::fs::write(dirs.settings_file(), "[ghosts]\non = true\n").unwrap();
        // No Ticket is allowed, so no step ever starts and the hook is never run.
        let hook = temp.path().join("no-hook");
        let make = {
            let (ws, dirs) = (ws.clone(), dirs.clone());
            move || {
                let programs = Programs {
                    ws: ws.clone(),
                    dirs: dirs.clone(),
                    hook: hook.clone(),
                };
                Director::new(ws.clone(), dirs.clone(), Arc::new(programs))
                    .map_err(|e| e.to_string())
            }
        };
        let again = make.clone();
        let (made, seen) = mpsc::channel();
        let mut host = Host::spawn(ws.clone(), dirs.clone(), move || {
            let result = make();
            let _ = made.send(result.as_ref().map(|_| ()).map_err(Clone::clone));
            result
        })
        .unwrap();
        seen.recv_timeout(QUIT_WAIT).unwrap().unwrap();
        // Held by the thread: nobody else directs.
        assert!(again().is_err());
        host.shutdown();
        assert!(host.thread.is_none());
        assert!(again().is_ok());
    }

    #[derive(Default)]
    struct Counting(AtomicUsize);

    impl Runner for Counting {
        fn step(&self, _: &Settings, _: &Step, _: &AtomicBool) -> kiln_core::Result<StepResult> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(kiln_core::Error::Session("no Claude".into()))
        }

        fn checks(
            &self,
            _: &Path,
            _: &[String],
            _: &AtomicBool,
        ) -> kiln_core::Result<Option<String>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }
    }

    struct Bench {
        _temp: tempfile::TempDir,
        ws: Workspace,
        dirs: Dirs,
        runner: Arc<Counting>,
    }

    impl Bench {
        fn new(settings: &str) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let folder = temp.path().join("ws");
            std::fs::create_dir_all(&folder).unwrap();
            let ws = Workspace::init(&folder, "kiln").unwrap();
            let dirs = Dirs::new(temp.path().join("config"), temp.path().join("data"));
            std::fs::create_dir_all(temp.path().join("config")).unwrap();
            std::fs::write(dirs.settings_file(), settings).unwrap();
            std::fs::create_dir_all(dirs.usage_file().parent().unwrap()).unwrap();
            Self {
                _temp: temp,
                ws,
                dirs,
                runner: Arc::default(),
            }
        }

        fn tick(
            &self,
            worker: &mut Worker,
            director: &mut Option<Director>,
            command: Option<Command>,
        ) {
            let make = || {
                Director::new(self.ws.clone(), self.dirs.clone(), self.runner.clone())
                    .map_err(|e| e.to_string())
            };
            let mut settings = Settings::default();
            worker.tick(command, director, &mut settings, &make);
        }
    }

    #[test]
    fn a_run_left_working_is_marked_lost_with_ghosts_off() {
        let bench = Bench::new("");
        let mut run = Run::new("kiln-1");
        run.running = true;
        let saved = serde_json::json!({ "v": 2, "runs": [run] });
        let file = bench.dirs.usage_file().with_file_name("ghosts.json");
        std::fs::write(file, saved.to_string()).unwrap();
        let mut worker = Worker::new(bench.ws.clone(), bench.dirs.clone());
        let mut director = None;
        bench.tick(&mut worker, &mut director, None);
        let (state, _) = load_state_of(&bench.dirs, &bench.ws).unwrap();
        let run = &state.runs["kiln-1"];
        assert!(!run.running, "{run:?}");
        assert_eq!(run.lost, 1);
        assert_eq!(bench.runner.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn with_ghosts_off_a_director_that_cannot_start_says_so_unless_another_directs() {
        let bench = Bench::new("");
        let mut run = Run::new("kiln-1");
        run.running = true;
        let saved = serde_json::json!({ "v": 2, "runs": [run] });
        let file = bench.dirs.usage_file().with_file_name("ghosts.json");
        std::fs::write(file, saved.to_string()).unwrap();
        let broken = || Err("broken".to_owned());
        let tick = |worker: &mut Worker| {
            worker.tick(None, &mut None, &mut Settings::default(), &broken);
        };
        let mut worker = Worker::new(bench.ws.clone(), bench.dirs.clone());
        tick(&mut worker);
        assert_eq!(worker.last.error.as_deref(), Some("broken"));
        let _other = Director::new(
            bench.ws.clone(),
            bench.dirs.clone(),
            bench.runner.clone(),
        )
        .unwrap();
        let mut worker = Worker::new(bench.ws.clone(), bench.dirs.clone());
        tick(&mut worker);
        assert_eq!(worker.last.error, None);
    }

    #[test]
    fn an_error_stays_until_it_is_closed() {
        let bench = Bench::new("");
        let stop_file = bench.dirs.usage_file().with_file_name("ghosts-stop.json");
        std::fs::create_dir_all(stop_file).unwrap();
        let mut worker = Worker::new(bench.ws.clone(), bench.dirs.clone());
        let mut director = None;
        let stop = Some(Command::Stop("kiln-1".into()));
        bench.tick(&mut worker, &mut director, stop);
        let error = worker.last.error.clone();
        assert!(error.is_some());
        for _ in 0..3 {
            bench.tick(&mut worker, &mut director, None);
            assert_eq!(worker.last.error, error);
        }
        bench.tick(&mut worker, &mut director, Some(Command::Dismiss));
        assert_eq!(worker.last.error, None);
    }

    #[test]
    fn the_log_is_read_again_only_when_it_changed() {
        let bench = Bench::new("");
        let file = bench.dirs.usage_file().with_file_name("ghosts.log");
        std::fs::write(&file, "{\"ticket\":\"kiln-1\"}\n").unwrap();
        let mut log = LogCache::default();
        assert!(log.read(&bench.dirs).1);
        assert!(!log.read(&bench.dirs).1);
        let mut more = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        more.write_all(b"{\"ticket\":\"kiln-2\"}\n").unwrap();
        drop(more);
        let (lines, changed) = log.read(&bench.dirs);
        assert!(changed);
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn starting_a_ticket_that_is_not_allowed_changes_no_stop() {
        let bench = Bench::new("[ghosts]\non = true\n");
        let id = create_ticket(&bench.ws, "One", None)
            .unwrap()
            .id
            .to_string();
        request_stop(&bench.dirs, None, "*").unwrap();
        let stop_file = bench.dirs.usage_file().with_file_name("ghosts-stop.json");
        let before = std::fs::read_to_string(&stop_file).unwrap();
        let mut worker = Worker::new(bench.ws.clone(), bench.dirs.clone());
        let mut director = None;
        let (reply, started) = flume::bounded(1);
        let start = Some(Command::Start(id.clone(), reply));
        bench.tick(&mut worker, &mut director, start);
        assert_eq!(
            started.recv().unwrap(),
            Err(format!("{id} is not allowed for Ghosts"))
        );
        assert_eq!(std::fs::read_to_string(&stop_file).unwrap(), before);
    }

    #[test]
    fn a_pull_request_counts_while_kiln_will_merge_it_itself() {
        let settings = Settings {
            repos: vec![Repo {
                path: "merged".into(),
                merge: MergeRule::WhenGreen,
                ..Repo::default()
            }],
            ..Settings::default()
        };
        let run = |ticket: &str, change: fn(&mut Run)| {
            let mut run = Run::new(ticket);
            run.todo = Todo::Watch;
            run.repo = "merged".into();
            change(&mut run);
            (ticket.to_owned(), run)
        };
        let runs = BTreeMap::from([
            run("T-1", |_| {}),
            run("T-2", |r| r.repo = "by-hand".into()),
            run("T-3", |r| r.stopped = true),
            run("T-4", |r| r.merged = true),
            run("T-5", |r| r.todo = Todo::Check),
            run("T-6", |_| {}),
        ]);
        let stop = BTreeSet::from(["T-6".to_owned()]);
        assert_eq!(
            to_be_merged(&settings, &runs, &stop),
            BTreeSet::from(["T-1".to_owned()])
        );
    }
}
