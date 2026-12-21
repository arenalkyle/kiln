//! The diff panel (7.2): a collapsible right-hand sidebar that follows what you are looking at.
//! It lists the Ticket's Sessions (newest first) and a "Whole ticket" entry, the files the
//! selected entry changed, and the file activity of its Session(s) (what the agent read, edited,
//! created and searched). Clicking a changed file opens its diff beside the terminals; clicking a
//! read file opens it in the system editor (the Working Doc viewer for markdown in the
//! Workspace). Everything that runs git or reads logs happens off the UI thread; a running
//! Session's "so far" diff refreshes at most every five seconds while the panel shows.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, ClickEvent, Context, Entity, IntoElement, Render, SharedString, Subscription,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Disableable, Selectable, Sizable};
use kiln_core::activity::{
    ActivityCache, ActivityEntry, ActivityKind, FileActivity, apply_diff, by_file, context_for,
};
use kiln_core::git::diff::FileChange;
use kiln_core::git::overview::{Overview, Reuse, SessionRow, session_overview, ticket_overview};
use kiln_core::git::report::{RepoDiff, SessionDiff};
use kiln_core::index::Index;
use kiln_core::layout::DiffTarget;
use kiln_core::review::store::Status as ReviewStatus;
use kiln_core::review::{self, ReviewStore, Run as ReviewRun};
use kiln_core::session::{Binding, SessionRecord, SessionState, short_id};
use kiln_core::terminal::TerminalId;
use kiln_core::{Dirs, Workspace};

use crate::motion::{busy_after, pulse};
use crate::sidebar::TicketsSidebar;
use crate::terminal_area::TerminalArea;
use crate::tickets_model::format_unix;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::{Pulses, paint_probe};

actions!(kiln_diff_panel, [ToggleDiffPanel]);

const ROW_HEIGHT: f32 = 28.0;
/// A running Session's diff is refreshed at most this often.
pub const LIVE_REFRESH: Duration = Duration::from_secs(5);
/// A refresh asked for by an event waits at least this long after the last one.
const EVENT_REFRESH: Duration = Duration::from_secs(1);

/// What the panel is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    None,
    /// A Ticket or External ticket: its Sessions and its whole diff.
    Ticket(String),
    /// A Session with no Ticket (Scratch): just that Session.
    Scratch(String),
}

/// Which entry of the Session list is selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sel {
    Session(String),
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTab {
    Diff,
    Files,
}

/// One row of the lower list.
#[derive(Debug, Clone, PartialEq)]
pub enum ListRow {
    Change { repo: String, change: FileChange },
    File(FileActivity),
    Step(ActivityEntry),
}

/// The Session list's text for one Session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLine {
    pub id: String,
    pub short_id: String,
    pub state: &'static str,
    pub started: String,
    /// "3 files", "empty diff" or why there is no diff.
    pub files: String,
}

pub fn session_line(row: &SessionRow) -> SessionLine {
    let files = match &row.diff {
        SessionDiff::Diff(d) if d.files.is_empty() => "empty diff".to_owned(),
        SessionDiff::Diff(d) => match d.files.len() {
            1 => "1 file".to_owned(),
            n => format!("{n} files"),
        },
        SessionDiff::NotARepo => "no diff (not a git repo)".to_owned(),
        SessionDiff::NoSnapshot(_) => "no diff (no snapshot)".to_owned(),
    };
    SessionLine {
        id: row.record.id.clone(),
        short_id: short_id(&row.record.id).to_owned(),
        state: row.record.state.as_str(),
        started: format_unix(row.record.started_at.unix_timestamp()),
        files,
    }
}

/// One review run as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLine {
    pub id: String,
    pub reviewer: String,
    pub started: String,
    /// "running", "2 findings", "no findings", "no valid findings", "failed", "timed out".
    pub status: String,
    /// The reviewer's terminal, when this process still has it.
    pub terminal: Option<u64>,
}

pub fn review_line(
    run: &ReviewRun,
    now: kiln_core::time::OffsetDateTime,
    own_pid: u32,
    alive: impl Fn(u64) -> bool,
) -> ReviewLine {
    let s = &run.started;
    let status = match &run.finished {
        None if run.is_running(now, std::time::Duration::from_secs(3600)) => "running".to_owned(),
        None => "interrupted".to_owned(),
        Some(f) => match f.status {
            ReviewStatus::Ok if f.findings == 0 => "no findings".to_owned(),
            ReviewStatus::Ok if f.findings == 1 => "1 finding".to_owned(),
            ReviewStatus::Ok => format!("{} findings", f.findings),
            ReviewStatus::Invalid => "no valid findings".to_owned(),
            ReviewStatus::Failed => "failed".to_owned(),
            ReviewStatus::Timeout => "timed out".to_owned(),
        },
    };
    ReviewLine {
        id: s.id.clone(),
        reviewer: s.reviewer.clone(),
        started: format_unix(s.at.unix_timestamp()),
        status,
        terminal: s.terminal.filter(|t| s.pid == own_pid && alive(*t)),
    }
}

/// The runs that belong under `sel`: a Session's own, or the whole-Ticket ones.
pub fn reviews_for<'a>(runs: &'a [ReviewRun], sel: &Sel) -> Vec<&'a ReviewRun> {
    runs.iter()
        .filter(|r| match sel {
            Sel::Session(id) => r.started.session.as_deref() == Some(id.as_str()),
            Sel::Whole => r.started.scope == review::Scope::Ticket,
        })
        .collect()
}

/// The subject for the focused tab: a Session tab's Ticket (or the Scratch Session), a diff
/// tab's target, else the Ticket open in the sidebar. Also the Session to select by default.
pub fn subject_for(
    tab: Option<&kiln_core::layout::Tab>,
    sessions: &[SessionRecord],
    own_pid: u32,
    open_ticket: Option<String>,
) -> (Subject, Option<String>) {
    let of_session = |s: &SessionRecord| match s.binding.id() {
        Some(id) => Subject::Ticket(id.to_owned()),
        None => Subject::Scratch(s.id.clone()),
    };
    if let Some(tab) = tab {
        if let Some(target) = &tab.spec.diff {
            if let Some(id) = &target.session
                && let Some(s) = sessions.iter().find(|s| s.id == *id)
            {
                return (of_session(s), Some(s.id.clone()));
            }
            if let Some(t) = &target.ticket {
                return (Subject::Ticket(t.clone()), None);
            }
        } else if tab.spec.doc.is_none()
            && let Some(s) = sessions.iter().find(|s| {
                s.terminal == Some(tab.terminal.0)
                    && s.state != SessionState::Ended
                    && s.pid.is_none_or(|p| p == own_pid)
            })
        {
            return (of_session(s), Some(s.id.clone()));
        }
    }
    match open_ticket {
        Some(t) => (Subject::Ticket(t), None),
        None => (Subject::None, None),
    }
}

/// The rows of the changed-files list for the selection.
pub fn change_rows(overview: &Overview, sel: &Sel) -> Vec<ListRow> {
    let diffs: Vec<&RepoDiff> = match sel {
        Sel::Session(id) => overview
            .sessions
            .iter()
            .find(|r| r.record.id == *id)
            .and_then(SessionRow::repo_diff)
            .into_iter()
            .collect(),
        Sel::Whole => overview.whole.iter().collect(),
    };
    diffs
        .into_iter()
        .flat_map(|d| {
            d.files.iter().map(|c| ListRow::Change {
                repo: d.repo.clone(),
                change: c.clone(),
            })
        })
        .collect()
}

/// What the background job brings back.
struct Loaded {
    overview: Overview,
    selected: Option<Sel>,
    activity: Vec<ActivityEntry>,
    files: Vec<FileActivity>,
    root: Option<String>,
    reviews: Vec<ReviewRun>,
}

struct Job {
    ws: Workspace,
    dirs: Dirs,
    subject: Subject,
    want: Option<Sel>,
    hint: Option<String>,
    reuse: Reuse,
    cache: Arc<Mutex<ActivityCache>>,
}

impl Job {
    fn run(self) -> Result<Loaded, String> {
        let e = |e: kiln_core::Error| e.to_string();
        let index = Index::open(&self.ws, &self.dirs).map_err(e)?;
        let overview = match &self.subject {
            Subject::None => Overview::default(),
            Subject::Ticket(t) => ticket_overview(&index, t, &self.reuse).map_err(e)?,
            Subject::Scratch(id) => {
                let record = index.session(id).map_err(e)?;
                session_overview(&index, record, &self.reuse).map_err(e)?
            }
        };
        let review_key = match &self.subject {
            Subject::Ticket(t) => Some(t.clone()),
            Subject::Scratch(id) => Some(id.clone()),
            Subject::None => None,
        };
        let reviews = match review_key {
            Some(key) => ReviewStore::new(self.dirs.reviews_file())
                .runs_for(&key)
                .map_err(e)?,
            None => Vec::new(),
        };
        let has = |id: &str| overview.sessions.iter().any(|r| r.record.id == id);
        let selected = match self.want {
            Some(Sel::Session(id)) if has(&id) => Some(Sel::Session(id)),
            Some(Sel::Whole) if overview.ticket.is_some() => Some(Sel::Whole),
            _ => match self.hint {
                Some(id) if has(&id) => Some(Sel::Session(id)),
                _ => overview
                    .sessions
                    .first()
                    .map(|r| Sel::Session(r.record.id.clone()))
                    .or_else(|| overview.ticket.as_ref().map(|_| Sel::Whole)),
            },
        };
        let mut activity: Vec<ActivityEntry> = Vec::new();
        let mut root = None;
        let wanted: Vec<&SessionRow> = match &selected {
            Some(Sel::Session(id)) => overview
                .sessions
                .iter()
                .filter(|r| r.record.id == *id)
                .collect(),
            Some(Sel::Whole) => overview.sessions.iter().collect(),
            None => Vec::new(),
        };
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| "the activity cache is poisoned".to_owned())?;
        for row in wanted {
            let ctx = context_for(&index, &row.record);
            let log = self
                .dirs
                .events_dir()
                .join(format!("{}.jsonl", row.record.id));
            let mut entries = cache
                .refreshed(&row.record.id, &log, &ctx)
                .map_err(e)?
                .entries()
                .to_vec();
            if let Some(d) = row.repo_diff() {
                apply_diff(&mut entries, &d.files);
            }
            root.get_or_insert(ctx.root.clone());
            activity.extend(entries);
        }
        drop(cache);
        activity.sort_by_key(|a| a.ts);
        let files = by_file(&activity);
        Ok(Loaded {
            overview,
            selected,
            activity,
            files,
            root,
            reviews,
        })
    }
}

/// The background part of "Review": builds the request for `sel`, runs the review to the end and
/// says what came of it.
fn run_review(
    ws: &Workspace,
    dirs: &Dirs,
    settings: kiln_core::Settings,
    service: kiln_core::terminal::TerminalService,
    sel: &Sel,
    ticket: Option<String>,
) -> Result<String, String> {
    let e = |e: kiln_core::Error| e.to_string();
    let index = Index::open(ws, dirs).map_err(e)?;
    let req = match (sel, ticket) {
        (Sel::Session(id), _) => review::session_request(&index, ws, id).map_err(e)?,
        (Sel::Whole, Some(t)) => review::ticket_requests(&index, ws, &t)
            .map_err(e)?
            .into_iter()
            .max_by_key(|r| r.diff.files.len())
            .ok_or("nothing to review")?,
        (Sel::Whole, None) => return Err("the whole-Ticket diff needs a Ticket".into()),
    };
    let env = review::Env {
        dirs: dirs.clone(),
        settings,
        service,
        launcher: review::Launcher::current_exe().map_err(e)?,
    };
    let out = review::review(&env, &req).map_err(e)?;
    Ok(match out.status {
        ReviewStatus::Ok if out.findings == 0 => "Review finished: no findings.".to_owned(),
        ReviewStatus::Ok => format!(
            "Review finished: {} finding(s), {} new card(s).",
            out.findings,
            out.cards.len()
        ),
        ReviewStatus::Invalid => "Review finished without valid findings (see the card).".into(),
        ReviewStatus::Failed => format!("Review failed: {}.", out.error.unwrap_or_default()),
        ReviewStatus::Timeout => "Review timed out.".into(),
    })
}

pub struct DiffPanel {
    ws: Workspace,
    dirs: Dirs,
    area: Entity<TerminalArea>,
    sidebar: Entity<TicketsSidebar>,
    visible: bool,
    subject: Subject,
    /// What focus alone would show; a pin lasts until this changes.
    computed: Subject,
    pin: Option<Subject>,
    hint: Option<String>,
    selected: Option<Sel>,
    tab: PanelTab,
    chronological: bool,
    overview: Overview,
    activity: Vec<ActivityEntry>,
    files: Vec<FileActivity>,
    rows: Vec<ListRow>,
    root: Option<String>,
    reviews: Vec<ReviewRun>,
    reviewing: bool,
    loading: bool,
    pulses: Pulses,
    again: bool,
    dirty: bool,
    loaded_at: Option<Instant>,
    error: Option<String>,
    notice: Option<String>,
    cache: Arc<Mutex<ActivityCache>>,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

impl DiffPanel {
    pub fn new(
        ws: Workspace,
        dirs: Dirs,
        area: Entity<TerminalArea>,
        sidebar: Entity<TicketsSidebar>,
        visible: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let subs = vec![
            cx.observe(&area, |this, _, cx| this.follow(cx)),
            cx.observe(&sidebar, |this, _, cx| this.follow(cx)),
            cx.subscribe(&area, |this, _, ev: &crate::terminal_area::AreaEvent, _| {
                if matches!(ev, crate::terminal_area::AreaEvent::SessionsChanged) {
                    this.dirty = true;
                }
            }),
        ];
        let mut this = Self {
            ws,
            dirs,
            area,
            sidebar,
            visible,
            subject: Subject::None,
            computed: Subject::None,
            pin: None,
            hint: None,
            selected: None,
            tab: PanelTab::Diff,
            chronological: false,
            overview: Overview::default(),
            activity: Vec::new(),
            files: Vec::new(),
            rows: Vec::new(),
            root: None,
            reviews: Vec::new(),
            reviewing: false,
            loading: false,
            pulses: Pulses::default(),
            again: false,
            dirty: false,
            loaded_at: None,
            error: None,
            notice: None,
            cache: Arc::default(),
            scroll: UniformListScrollHandle::new(),
            _subs: subs,
        };
        this.start_ticking(cx);
        this.follow(cx);
        this
    }

    // ---- view model (smoke and tests) ----

    pub fn selected(&self) -> Option<&Sel> {
        self.selected.as_ref()
    }

    pub fn overview(&self) -> &Overview {
        &self.overview
    }

    pub fn session_lines(&self) -> Vec<SessionLine> {
        self.overview.sessions.iter().map(session_line).collect()
    }

    /// The selected Session's (or the whole Ticket's) activity, oldest first.
    pub fn activity(&self) -> &[ActivityEntry] {
        &self.activity
    }

    pub fn file_activity(&self) -> &[FileActivity] {
        &self.files
    }

    pub fn rows(&self) -> &[ListRow] {
        &self.rows
    }

    pub fn is_loading(&self) -> bool {
        self.loading || self.again
    }

    pub fn loaded(&self) -> bool {
        self.loaded_at.is_some() && !self.is_loading()
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if visible {
                self.follow(cx);
            }
        }
    }

    /// Shows `subject` regardless of focus, until focus moves somewhere else.
    pub fn pin(&mut self, subject: Subject, hint: Option<String>, cx: &mut Context<Self>) {
        self.pin = Some(subject.clone());
        self.set_subject(subject, hint, cx);
    }

    pub fn set_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.rebuild_rows();
        cx.notify();
    }

    pub fn set_chronological(&mut self, on: bool, cx: &mut Context<Self>) {
        self.chronological = on;
        self.rebuild_rows();
        cx.notify();
    }

    pub fn select(&mut self, sel: Sel, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&sel) {
            return;
        }
        self.selected = Some(sel);
        self.rebuild_rows();
        self.refresh(cx);
        cx.notify();
    }

    // ---- following focus ----

    fn follow(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let tab = self.area.read(cx).focused_tab();
        let open = self.sidebar.read(cx).detail_id();
        let (computed, hint) = subject_for(
            tab.as_ref(),
            self.area.read(cx).sessions(),
            std::process::id(),
            open,
        );
        if computed != self.computed {
            self.computed = computed.clone();
            self.pin = None;
        }
        let wanted = self.pin.clone().unwrap_or(computed);
        self.set_subject(wanted, hint, cx);
    }

    fn set_subject(&mut self, subject: Subject, hint: Option<String>, cx: &mut Context<Self>) {
        if subject == self.subject {
            // Same Ticket, another Session tab focused: move the selection with it.
            if let Some(h) = hint
                && self.hint.as_ref() != Some(&h)
            {
                self.hint = Some(h.clone());
                if self.overview.sessions.iter().any(|r| r.record.id == h) {
                    self.select(Sel::Session(h), cx);
                }
            }
            return;
        }
        self.subject = subject;
        self.hint = hint;
        self.selected = None;
        self.overview = Overview::default();
        self.activity.clear();
        self.files.clear();
        self.rows.clear();
        self.root = None;
        self.error = None;
        self.notice = None;
        self.refresh(cx);
        cx.notify();
    }

    // ---- loading ----

    /// Loads the overview and the selection's activity on a background thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.again = true;
            return;
        }
        self.again = false;
        self.dirty = false;
        let job = Job {
            ws: self.ws.clone(),
            dirs: self.dirs.clone(),
            subject: self.subject.clone(),
            want: self.selected.clone(),
            hint: self.hint.clone(),
            reuse: self
                .overview
                .sessions
                .iter()
                .map(|r| (r.record.id.clone(), r.diff.clone()))
                .collect(),
            cache: self.cache.clone(),
        };
        if job.subject == Subject::None {
            self.loaded_at = Some(Instant::now());
            return;
        }
        self.loading = true;
        let subject = job.subject.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            let _ = this.update(cx, |this, cx| this.apply(subject, result, cx));
        })
        .detach();
    }

    fn apply(&mut self, subject: Subject, result: Result<Loaded, String>, cx: &mut Context<Self>) {
        self.loading = false;
        self.loaded_at = Some(Instant::now());
        if subject != self.subject {
            // Focus moved on while the job ran.
            self.refresh(cx);
            return;
        }
        match result {
            Ok(l) => {
                self.error = None;
                self.overview = l.overview;
                self.activity = l.activity;
                self.files = l.files;
                self.root = l.root;
                self.reviews = l.reviews;
                if self.selected.is_none() {
                    self.selected = l.selected;
                }
                self.rebuild_rows();
            }
            Err(e) => self.error = Some(format!("Could not load the diff: {e}")),
        }
        cx.notify();
        if self.again {
            self.refresh(cx);
        }
    }

    fn rebuild_rows(&mut self) {
        let Some(sel) = &self.selected else {
            self.rows.clear();
            return;
        };
        self.rows = match self.tab {
            PanelTab::Diff => change_rows(&self.overview, sel),
            PanelTab::Files if self.chronological => self
                .activity
                .iter()
                .filter(|e| e.path.is_some() || e.kind != ActivityKind::Command)
                .cloned()
                .map(ListRow::Step)
                .collect(),
            PanelTab::Files => self.files.iter().cloned().map(ListRow::File).collect(),
        };
    }

    fn any_running(&self) -> bool {
        self.overview
            .sessions
            .iter()
            .any(|r| r.record.state != SessionState::Ended)
    }

    /// Once a second: a refresh when events came in, and the live refresh every five seconds.
    fn start_ticking(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    if !this.visible || this.loading || this.subject == Subject::None {
                        return;
                    }
                    let since = this.loaded_at.map_or(Duration::MAX, |t| t.elapsed());
                    let live_due = this.any_running() && since >= LIVE_REFRESH;
                    let event_due = this.dirty && since >= EVENT_REFRESH;
                    if live_due || event_due {
                        this.refresh(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    // ---- clicks ----

    fn target_for(&self, path: &str) -> Option<DiffTarget> {
        match self.selected.as_ref()? {
            Sel::Session(id) => {
                let d = self
                    .overview
                    .sessions
                    .iter()
                    .find(|r| r.record.id == *id)?
                    .repo_diff()?;
                kiln_core::git::diff::find(&d.files, path)?;
                Some(DiffTarget::session(id.clone(), path))
            }
            Sel::Whole => {
                let d = self
                    .overview
                    .whole
                    .iter()
                    .find(|d| kiln_core::git::diff::find(&d.files, path).is_some())?;
                Some(DiffTarget::ticket(
                    self.overview.ticket.clone()?,
                    Some(d.repo.clone()),
                    path,
                ))
            }
        }
    }

    pub fn open_diff(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.target_for(path) else {
            return false;
        };
        self.area.update(cx, |a, acx| {
            a.open_diff_tab(target, acx);
        });
        true
    }

    fn absolute(&self, path: &str) -> PathBuf {
        let p = std::path::Path::new(path);
        match &self.root {
            Some(root) if !p.is_absolute() && !path.contains(':') => PathBuf::from(root).join(p),
            _ => p.to_path_buf(),
        }
    }

    pub fn open_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let abs = self.absolute(path);
        let result = self.area.update(cx, |a, acx| a.open_file(&abs, acx));
        self.notice = result.err();
        cx.notify();
    }

    /// A click on a file in the activity list: the diff when the Session changed it, else the file.
    pub fn open_activity(&mut self, path: &str, changed: bool, cx: &mut Context<Self>) {
        if changed && self.open_diff(path, cx) {
            return;
        }
        self.open_path(path, cx);
    }

    // ---- rendering ----

    /// The selected entry is an ended Session whose result can be attached to its Working Doc.
    pub fn can_attach(&self) -> bool {
        let Some(Sel::Session(id)) = &self.selected else {
            return false;
        };
        self.overview
            .sessions
            .iter()
            .find(|r| r.record.id == *id)
            .is_some_and(|r| {
                r.record.state == SessionState::Ended && r.record.binding != Binding::Scratch
            })
    }

    /// "Attach result": appends the selected Session's final message to its Working Doc.
    pub fn attach_result(&mut self, cx: &mut Context<Self>) {
        let Some(Sel::Session(id)) = self.selected.clone() else {
            return;
        };
        let outcome = kiln_core::index::Index::open(&self.ws, &self.dirs)
            .and_then(|index| kiln_core::attach::attach_session(&index, &self.dirs, &id));
        match outcome {
            Ok((a, _)) => {
                let name = a
                    .path
                    .strip_prefix(self.ws.root())
                    .unwrap_or(&a.path)
                    .to_string_lossy()
                    .replace('\\', "/");
                self.notice = Some(if a.already {
                    format!("The result is already in {name}.")
                } else if a.redirected {
                    format!("Result attached to {name} (the Working Doc is not markdown).")
                } else {
                    format!("Result attached to {name}.")
                });
                self.error = None;
                self.pulses.fire("attach");
            }
            Err(e) => self.error = Some(format!("Could not attach the result: {e}")),
        }
        cx.notify();
    }

    // ---- review (9.1) ----

    /// The review lines under the selected entry, newest first.
    pub fn review_lines(&self, cx: &gpui::App) -> Vec<ReviewLine> {
        let Some(sel) = &self.selected else {
            return Vec::new();
        };
        let service = self.area.read(cx).service().clone();
        let now = kiln_core::time::OffsetDateTime::now_utc();
        reviews_for(&self.reviews, sel)
            .into_iter()
            .map(|r| {
                review_line(r, now, std::process::id(), |t| {
                    service.get(TerminalId(t)).is_some()
                })
            })
            .collect()
    }

    pub fn reviewing(&self) -> bool {
        self.reviewing
    }

    /// Why "Review" is unavailable, or `None` when it can run.
    pub fn review_blocked(&self, cx: &gpui::App) -> Option<String> {
        let settings = self.area.read(cx).settings()?;
        if settings.reviewer_cli == kiln_core::ReviewerCli::None {
            return Some("Choose a Reviewer CLI (Codex or Copilot) in Settings to review.".into());
        }
        if self.reviewing {
            return Some("A review is running.".into());
        }
        match &self.selected {
            Some(Sel::Session(_)) => None,
            Some(Sel::Whole) if !self.overview.whole.is_empty() => None,
            Some(Sel::Whole) => Some("This Ticket has no diff to review.".into()),
            None => Some("Select a Session or Whole ticket to review.".into()),
        }
    }

    /// "Review": runs the reviewer on the selected Session's or the whole Ticket's diff in a
    /// background terminal; findings arrive as Decision cards.
    pub fn start_review(&mut self, cx: &mut Context<Self>) {
        if let Some(why) = self.review_blocked(cx) {
            self.notice = Some(why);
            cx.notify();
            return;
        }
        let (Some(settings), Some(sel)) = (self.area.read(cx).settings(), self.selected.clone())
        else {
            return;
        };
        let ticket = match &self.subject {
            Subject::Ticket(t) => Some(t.clone()),
            _ => None,
        };
        let (ws, dirs) = (self.ws.clone(), self.dirs.clone());
        let service = self.area.read(cx).service().clone();
        self.reviewing = true;
        self.error = None;
        self.notice = Some("Review started.".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_review(&ws, &dirs, settings, service, &sel, ticket) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reviewing = false;
                match result {
                    Ok(note) => {
                        this.notice = Some(note);
                        this.error = None;
                    }
                    Err(e) => {
                        this.notice = None;
                        this.error = Some(format!("Review: {e}"));
                    }
                }
                this.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// "Show reviewer output": the review's terminal as a tab.
    pub fn show_review_output(&mut self, terminal: u64, cx: &mut Context<Self>) {
        let shown = self.area.update(cx, |a, cx| {
            a.show_terminal(TerminalId(terminal), "Review", cx)
        });
        if !shown {
            self.notice =
                Some("The reviewer's terminal is gone; its files are in the review folder.".into());
            cx.notify();
        }
    }

    fn render_review_row(&self, line: ReviewLine, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(ROW_HEIGHT))
            .px_2()
            .text_size(text::SMALL)
            .child(div().flex_none().child(line.status.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .child(format!("{}  {}", line.started, line.reviewer)),
            );
        if let Some(t) = line.terminal {
            row = row.child(
                Button::new(SharedString::from(format!("review-output-{}", line.id)))
                    .xsmall()
                    .label("Show reviewer output")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.show_review_output(t, cx);
                    })),
            );
        }
        row.into_any_element()
    }

    fn render_session_row(&self, id: Sel, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.selected.as_ref() == Some(&id);
        let base = div()
            .id(SharedString::from(format!("sel-{id:?}")))
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(ROW_HEIGHT))
            .px_2()
            .cursor_pointer()
            .text_size(text::SMALL)
            .when(selected, |d| d.bg(theme.list_active))
            .hover(|s| s.bg(theme.list_hover))
            .on_click({
                let id = id.clone();
                cx.listener(move |this, _: &ClickEvent, _, cx| this.select(id.clone(), cx))
            });
        match &id {
            Sel::Whole => {
                let files: usize = self.overview.whole.iter().map(|d| d.files.len()).sum();
                let (a, r) = self
                    .overview
                    .whole
                    .iter()
                    .fold((0, 0), |(a, r), d| (a + d.added(), r + d.removed()));
                let repos = self.overview.whole.len();
                let tail = match (files, repos) {
                    (0, _) => "empty diff".to_owned(),
                    (n, 1) => format!("{n} files  +{a} \u{2212}{r}"),
                    (n, k) => format!("{n} files in {k} repos  +{a} \u{2212}{r}"),
                };
                base.child(div().flex_1().child("Whole ticket"))
                    .child(div().text_color(theme.muted_foreground).child(tail))
                    .into_any_element()
            }
            Sel::Session(sid) => {
                let Some(row) = self.overview.sessions.iter().find(|r| r.record.id == *sid) else {
                    return base.into_any_element();
                };
                let line = session_line(row);
                let dot = match row.record.state {
                    SessionState::Running => theme.success,
                    SessionState::Starting => theme.warning,
                    SessionState::Ended => theme.muted_foreground,
                };
                base.child(div().flex_none().text_color(dot).child("\u{25CF}"))
                    .child(div().flex_none().child(line.state))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(format!("{}  {}", line.started, line.short_id)),
                    )
                    .child(div().flex_none().child(line.files))
                    .into_any_element()
            }
        }
    }

    fn render_list_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let base = div()
            .id(("row", ix))
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(ROW_HEIGHT))
            .px_2()
            .text_size(text::SMALL)
            .hover(|s| s.bg(theme.list_hover));
        let time = |t: kiln_core::time::OffsetDateTime| {
            format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())
        };
        match self.rows[ix].clone() {
            ListRow::Change { change, .. } => {
                let colour = match change.status {
                    'A' => theme.success,
                    'D' => theme.danger,
                    'R' => theme.warning,
                    _ => theme.foreground,
                };
                let counts = match (change.added, change.removed) {
                    (Some(a), Some(r)) => format!("+{a} \u{2212}{r}"),
                    _ => "binary".to_owned(),
                };
                let path = change.path.clone();
                let name = match &change.old_path {
                    Some(old) => format!("{old} \u{2192} {}", change.path),
                    None => change.path.clone(),
                };
                base.cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_diff(&path, cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .w(px(12.0))
                            .text_color(colour)
                            .child(change.status.to_string()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.muted_foreground)
                            .child(counts),
                    )
                    .into_any_element()
            }
            ListRow::File(f) => {
                let path = f.path.clone();
                let changed = f.edits > 0;
                base.cursor_pointer()
                    .when(f.subagent_only, |d| d.opacity(0.55))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_activity(&path, changed, cx);
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(f.path.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.muted_foreground)
                            .child(format!("R{} E{}  {}", f.reads, f.edits, time(f.last_ts))),
                    )
                    .into_any_element()
            }
            ListRow::Step(e) => {
                let label = e.path.clone().or(e.detail.clone()).unwrap_or_default();
                let click = e.path.clone().map(|p| (p, e.kind.is_change()));
                let times = if e.count > 1 {
                    format!(" \u{00D7}{}", e.count)
                } else {
                    String::new()
                };
                let mut row = base.when(e.subagent, |d| d.opacity(0.55));
                if let Some((path, changed)) = click {
                    row = row.cursor_pointer().on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.open_activity(&path, changed, cx);
                        },
                    ));
                }
                row.child(
                    div()
                        .flex_none()
                        .w(px(54.0))
                        .text_color(theme.muted_foreground)
                        .child(e.kind.as_str()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("{label}{times}")),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(time(e.ts)),
                )
                .into_any_element()
            }
        }
    }

    fn subject_label(&self) -> String {
        match &self.subject {
            Subject::None => "Nothing selected".to_owned(),
            Subject::Ticket(t) => t.clone(),
            Subject::Scratch(id) => format!("Scratch {}", short_id(id)),
        }
    }
}

impl Render for DiffPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let live = match &self.selected {
            Some(Sel::Session(id)) => self
                .overview
                .sessions
                .iter()
                .find(|r| r.record.id == *id)
                .and_then(SessionRow::repo_diff)
                .is_some_and(|d| d.live),
            Some(Sel::Whole) => self.overview.whole.iter().any(|d| d.live),
            None => false,
        };
        let mut head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().text_sm().child("Diff"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(self.subject_label()),
            );
        head = head
            .child(
                Button::new("panel-tab-diff")
                    .xsmall()
                    .ghost()
                    .label("Diff")
                    .selected(self.tab == PanelTab::Diff)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_tab(PanelTab::Diff, cx);
                    })),
            )
            .child(
                Button::new("panel-tab-files")
                    .xsmall()
                    .ghost()
                    .label("Files")
                    .selected(self.tab == PanelTab::Files)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_tab(PanelTab::Files, cx);
                    })),
            );
        let mut sessions = div()
            .id("panel-sessions")
            .flex()
            .flex_col()
            .flex_none()
            .max_h(px(ROW_HEIGHT * 6.0))
            .overflow_y_scroll()
            .border_b_1()
            .border_color(theme.border);
        if self.overview.ticket.is_some() {
            sessions = sessions.child(self.render_session_row(Sel::Whole, cx));
        }
        for r in &self.overview.sessions {
            sessions =
                sessions.child(self.render_session_row(Sel::Session(r.record.id.clone()), cx));
        }
        if self.overview.sessions.is_empty() && self.loaded() {
            sessions = sessions.child(
                div()
                    .p_2()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(if self.subject == Subject::None {
                        "Focus a Session tab or open a Ticket to see its changes."
                    } else {
                        "No Sessions yet."
                    }),
            );
        }
        let mut bar = div()
            .flex()
            .flex_none()
            // A narrow panel gets a second row instead of clipping controls.
            .flex_wrap()
            .items_center()
            .gap(space::SM)
            .px(space::SM)
            .min_h(px(ROW_HEIGHT))
            .text_size(text::SMALL)
            .text_color(theme.muted_foreground);
        bar = match self.tab {
            PanelTab::Diff => {
                let n = self.rows.len();
                bar.child(div().flex_1().child(if live {
                    format!("{n} files changed so far (live)")
                } else if n == 0 && self.selected.is_some() && self.loaded() {
                    "empty diff".to_owned()
                } else {
                    format!("{n} files changed")
                }))
            }
            PanelTab::Files => bar
                .child(
                    div()
                        .flex_1()
                        .child(format!("{} files touched", self.files.len())),
                )
                .child(
                    Button::new("panel-by-file")
                        .xsmall()
                        .ghost()
                        .label("By file")
                        .selected(!self.chronological)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_chronological(false, cx);
                        })),
                )
                .child(
                    Button::new("panel-chrono")
                        .xsmall()
                        .ghost()
                        .label("In order")
                        .selected(self.chronological)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.set_chronological(true, cx);
                        })),
                ),
        };
        if self.can_attach() {
            bar = bar.child(
                div()
                    .relative()
                    .child(
                        Button::new("panel-attach")
                            .xsmall()
                            .ghost()
                            .label("Attach result")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.attach_result(cx)),
                            ),
                    )
                    .children(pulse(
                        "attach-pulse",
                        self.pulses.count("attach"),
                        theme.success,
                    )),
            );
        }
        let blocked = self.review_blocked(cx);
        bar = bar.child(
            Button::new("panel-review")
                .small()
                .h(HIT_TARGET)
                .primary()
                .label(if self.reviewing {
                    "Reviewing\u{2026}"
                } else {
                    "Review"
                })
                .disabled(blocked.is_some())
                .tooltip(blocked.clone().unwrap_or_else(|| {
                    "Run the Reviewer CLI on this diff; findings become Decision cards".into()
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_review(cx))),
        );
        bar = bar.child(
            Button::new("panel-refresh")
                .xsmall()
                .ghost()
                .label("Refresh")
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
        );
        let count = self.rows.len();
        let list = if count == 0 && self.loading {
            busy_after(
                div()
                    .p(space::SM)
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child("Loading changes\u{2026}"),
                "panel-busy",
            )
            .into_any_element()
        } else if count == 0 {
            div().into_any_element()
        } else {
            uniform_list(
                "panel-rows",
                count,
                cx.processor(|this, range: Range<usize>, _, cx| {
                    range
                        .map(|ix| this.render_list_row(ix, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        // A failure is red; a plain note is not.
        let message = self
            .error
            .clone()
            .map(|m| (m, theme.danger))
            .or_else(|| self.notice.clone().map(|m| (m, theme.muted_foreground)));
        let review_lines = self.review_lines(cx);
        let review_hint = self
            .area
            .read(cx)
            .settings()
            .filter(|s| s.reviewer_cli == kiln_core::ReviewerCli::None)
            .map(|_| "Choose a Reviewer CLI (Codex or Copilot) in Settings to review.");
        div()
            .id("diff-panel")
            .key_context("DiffPanel")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_l_1()
            .border_color(theme.border)
            .child(head)
            .children(message.map(|(m, color)| {
                div()
                    .px(space::SM)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(color)
                    .child(m)
            }))
            .child(sessions)
            .children((!review_lines.is_empty()).then(|| {
                let mut block = div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .max_h(px(ROW_HEIGHT * 4.0))
                    .overflow_hidden()
                    .border_b_1()
                    .border_color(theme.border);
                for l in review_lines {
                    block = block.child(self.render_review_row(l, cx));
                }
                block
            }))
            .child(bar)
            .children(review_hint.map(|h| {
                div()
                    .px_2()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(h)
            }))
            .child(div().flex_1().min_h_0().child(list))
            .child(paint_probe("diff-panel"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::git::report::RepoDiff;
    use kiln_core::layout::{Tab, TabSpec};
    use kiln_core::session::Binding;
    use kiln_core::terminal::TerminalId;
    use kiln_core::time::OffsetDateTime;

    fn record(
        id: &str,
        binding: Binding,
        terminal: Option<u64>,
        state: SessionState,
    ) -> SessionRecord {
        SessionRecord {
            id: id.to_owned(),
            state,
            binding,
            workspace: "/ws".into(),
            cwd: "/repo".into(),
            agent: "agent".into(),
            branch: None,
            terminal,
            pid: Some(std::process::id()),
            started_at: OffsetDateTime::UNIX_EPOCH,
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
        }
    }

    fn change(path: &str) -> FileChange {
        FileChange {
            path: path.to_owned(),
            old_path: None,
            status: 'M',
            added: Some(1),
            removed: Some(0),
        }
    }

    fn repo_diff(files: Vec<FileChange>) -> RepoDiff {
        RepoDiff {
            repo: "/repo".into(),
            common: "/repo/.git".into(),
            from: "a".into(),
            to: "b".into(),
            live: false,
            sessions: Vec::new(),
            files,
        }
    }

    fn shell_tab(n: u64) -> Tab {
        Tab {
            terminal: TerminalId(n),
            spec: TabSpec::default(),
        }
    }

    #[test]
    fn the_panel_follows_the_focused_session_tab_else_the_open_ticket() {
        let own = std::process::id();
        let sessions = vec![
            record(
                "s-ticket",
                Binding::Ticket("kiln-1".into()),
                Some(1),
                SessionState::Running,
            ),
            record(
                "s-scratch",
                Binding::Scratch,
                Some(2),
                SessionState::Running,
            ),
            record(
                "s-ended",
                Binding::Ticket("kiln-9".into()),
                Some(3),
                SessionState::Ended,
            ),
        ];
        let open = || Some("kiln-5".to_owned());
        let follow = |tab: Option<&Tab>| subject_for(tab, &sessions, own, open());
        assert_eq!(
            follow(Some(&shell_tab(1))),
            (Subject::Ticket("kiln-1".into()), Some("s-ticket".into()))
        );
        assert_eq!(
            follow(Some(&shell_tab(2))),
            (
                Subject::Scratch("s-scratch".into()),
                Some("s-scratch".into())
            )
        );
        // A plain shell, an ended Session's tab and no tab at all fall back to the open Ticket.
        for tab in [Some(shell_tab(7)), Some(shell_tab(3)), None] {
            assert_eq!(
                follow(tab.as_ref()),
                (Subject::Ticket("kiln-5".into()), None)
            );
        }
        let doc = Tab {
            terminal: TerminalId(1),
            spec: TabSpec::document("/ws/x.md", "x"),
        };
        assert_eq!(follow(Some(&doc)).0, Subject::Ticket("kiln-5".into()));
        // A diff tab shows its own Session (and Ticket).
        let diff = Tab {
            terminal: TerminalId(99),
            spec: TabSpec::diff_tab(DiffTarget::session("s-ended", "a.rs")),
        };
        assert_eq!(
            follow(Some(&diff)),
            (Subject::Ticket("kiln-9".into()), Some("s-ended".into()))
        );
        let whole = Tab {
            terminal: TerminalId(98),
            spec: TabSpec::diff_tab(DiffTarget::ticket("kiln-4", None, "a.rs")),
        };
        assert_eq!(follow(Some(&whole)).0, Subject::Ticket("kiln-4".into()));
        assert_eq!(
            subject_for(None, &sessions, own, None),
            (Subject::None, None)
        );
        // Another process's Session terminal numbers are not ours.
        let other = vec![SessionRecord {
            pid: Some(own.wrapping_add(1)),
            ..record("s-other", Binding::Scratch, Some(1), SessionState::Running)
        }];
        assert_eq!(
            subject_for(Some(&shell_tab(1)), &other, own, None).0,
            Subject::None
        );
    }

    #[test]
    fn session_lines_say_empty_diff_for_zero_files_and_why_when_there_is_none() {
        let row = |diff| SessionRow {
            record: record(
                "0123456789abcdef",
                Binding::Scratch,
                None,
                SessionState::Ended,
            ),
            diff,
        };
        let empty = session_line(&row(SessionDiff::Diff(repo_diff(Vec::new()))));
        assert_eq!(empty.files, "empty diff");
        assert_eq!(empty.short_id, "abcdef");
        assert_eq!(empty.state, "ended");
        assert_eq!(empty.started, "1970-01-01 00:00 UTC");
        let one = session_line(&row(SessionDiff::Diff(repo_diff(vec![change("a")]))));
        assert_eq!(one.files, "1 file");
        let two = session_line(&row(SessionDiff::Diff(repo_diff(vec![
            change("a"),
            change("b"),
        ]))));
        assert_eq!(two.files, "2 files");
        assert!(
            session_line(&row(SessionDiff::NotARepo))
                .files
                .starts_with("no diff")
        );
        assert!(
            session_line(&row(SessionDiff::NoSnapshot("x".into())))
                .files
                .starts_with("no diff")
        );
    }

    #[test]
    fn change_rows_follow_the_selection() {
        let mk = |id: &str, files: Vec<FileChange>| SessionRow {
            record: record(
                id,
                Binding::Ticket("kiln-1".into()),
                None,
                SessionState::Ended,
            ),
            diff: SessionDiff::Diff(repo_diff(files)),
        };
        let overview = Overview {
            ticket: Some("kiln-1".into()),
            sessions: vec![
                mk("new", Vec::new()),
                mk("old", vec![change("a"), change("b")]),
            ],
            whole: vec![repo_diff(vec![change("a"), change("b"), change("c")])],
        };
        assert!(change_rows(&overview, &Sel::Session("new".into())).is_empty());
        assert_eq!(change_rows(&overview, &Sel::Session("old".into())).len(), 2);
        assert_eq!(change_rows(&overview, &Sel::Whole).len(), 3);
        assert!(change_rows(&overview, &Sel::Session("gone".into())).is_empty());
    }
}
