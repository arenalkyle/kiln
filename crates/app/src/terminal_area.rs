//! The terminal hub: split panes with tabs, in the main window and in detached windows, over
//! terminals owned by `kiln-core`'s [`TerminalService`]. Holds the live [`Windows`] model (IDs
//! only) and one [`TerminalView`] per terminal. Detaching a tab, re-docking it or moving it to
//! another window only changes the model and which window renders the view; the terminal
//! (pty, scrollback, program) is never touched. [`crate::terminal_window::TerminalWindow`]
//! renders one window of the model.
//!
//! # Keymap
//!
//! Terminal key bindings use `ctrl-shift` on Windows and Linux (plain `ctrl-` is left to the
//! shell) and `cmd` on macOS. See [`KEYMAP`](keymap::KEYMAP).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Instant;

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, EventEmitter, Focusable, KeyBinding, Pixels,
    Point, Size, Subscription, Task, Window, WindowBounds, WindowOptions, actions, point,
    prelude::*, px, size,
};
use gpui_component::{Root, TitleBar};
use kiln_core::accounts;
use kiln_core::activity::context_for;
use kiln_core::attention::{AttentionCache, SessionAttention};
use kiln_core::browser::Browser;
use kiln_core::cards::DECISION_META;
use kiln_core::cards::{Card, CardStore, visible_cards};
use kiln_core::cdp::{Endpoint, PageWatch};
use kiln_core::checks::CheckEntry;
use kiln_core::digest::{Digest, DigestCache};
use kiln_core::drift::answer_card;
use kiln_core::index::{Index, SyncOptions};
use kiln_core::layout::{
    Axis, DiffTarget, Direction, DropZone, Layout, PaneId, Rect, Tab, TabSpec,
};
use kiln_core::processes;
use kiln_core::recent_folders::{self, FolderChange};
use kiln_core::recovery;
use kiln_core::restore::RestoreStore;
use kiln_core::review::deliver::{self, Delivery, DeliveryStore, Verdict};
use kiln_core::session::SessionState;
use kiln_core::session::{
    Binding, PreparedSession, SessionId, SessionRecord, StartOptions, default_hook_path,
    prepare_session_opts, workspace_key_of,
};
use kiln_core::settings::DEFAULT_STATUS_BAR_TEXT;
use kiln_core::terminal::{
    AgentPhase, GridSize, ShellSpec, SpawnSpec, TerminalHandle, TerminalId, TerminalService,
};
use kiln_core::ticket::{Ticket, ensure_external_stub};
use kiln_core::ticket_usage::{TicketTotal, UsageCounter};
use kiln_core::time::OffsetDateTime;
use kiln_core::ui_state::{load_open_tabs, restorable_tabs, save_open_tabs};
use kiln_core::usage::{UsageReport, UsageStore};
use kiln_core::warnings::Warning;
use kiln_core::windows::{MAIN_WINDOW, WindowId, Windows, window_at};
use kiln_core::workdoc::{self, DocKind, WorkingDoc};
use kiln_core::{Dirs, Settings, Workspace};

use crate::awake::Awake;
use crate::bar_menu::MenuEntry;
use crate::browser_panel::BrowserPanel;
use crate::chips::{self, Chip, title_key};
use crate::close_prompt::{ClosePrompt, Target};
use crate::diff_view::DiffView;
use crate::doc_view::DocView;
use crate::doc_view::OpenSource;
use crate::file_view::{FileEvent, FileView};
use crate::frame::Frame;
use crate::graph_view::GraphView;
use crate::idle_alert::IdleAlerts;
use crate::notifications::Notifications;
use crate::processes_panel::{self, Running};
use crate::session_bar::{Launch, Numbers, kind_of, start_folder};
use crate::terminal_header::{Branches, HEADER_EVERY, Header, HeaderJob};
use crate::terminal_view::{OpenPath, TerminalChanged, TerminalNotice, TerminalView};
use crate::terminal_window::TerminalWindow;
use crate::ticker_model::{self, ChipKeys, NeedsRow, TickerInput, TickerItem, TicketRow};
use crate::tokens::motion::PULSE;
use crate::usage_line::{Subject, Usage};
use crate::warnings_model::Seen;
use crate::writes::{QUIT_LIMIT, Writes};
use restoring::Restoring;

mod browser;
mod cards;
mod closing;
mod files;
mod ghosts;
mod keymap;
mod launch;
mod poll;
mod restoring;
mod windows;

use browser::BrowserLink;
#[cfg(test)]
pub use cards::PrLinks;
use cards::RESOLVED_KEPT;
pub(crate) use cards::{Done, PhoneView};
use files::DOC_TAB_BASE;
pub(crate) use ghosts::QUIT_WAIT;
pub use keymap::{GoToSession, KEYMAP, apply_shortcuts, bind_keys, effective_keys};
pub(crate) use launch::{Offer, found_shells, missing_shell};
use poll::{PollJob, TickerState};
pub use windows::drag_source;

/// Where a dragged tab would land: a zone of one pane of one window.
pub type DropTarget = (WindowId, PaneId, DropZone);

/// Where each pane was last painted, in its window's coordinates.
pub type PaneBounds = Rc<RefCell<HashMap<(WindowId, PaneId), Bounds<Pixels>>>>;

/// The panes whose last paint was darkened.
pub type DimmedPanes = Rc<RefCell<HashSet<(WindowId, PaneId)>>>;

/// The window a drag comes from, as far as other windows' positions need it.
#[derive(Clone, Copy)]
pub struct DragSource {
    pub window: WindowId,
    /// The pointer in screen units; `None` where the platform does not tell window positions.
    pub screen: Option<Point<f32>>,
}

actions!(
    kiln_terminal,
    [
        NewTab,
        CloseTab,
        ClosePane,
        SplitRight,
        SplitDown,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        NextTab,
        PrevTab,
        DetachTab,
        RedockTab,
        MaximisePane,
        FocusSessionBar,
        OpenStartBox
    ]
);

/// What the hub tells other views after a poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaEvent {
    /// The set or state of Sessions changed ([`TerminalArea::sessions`]).
    SessionsChanged,
    /// Ticket files changed on disk and the index caught up.
    TicketsChanged,
    /// A header chip asked to open this Ticket's detail in the sidebar.
    OpenTicket(String),
    /// A card's evidence asked for the diff sidebar.
    ShowDiff,
    /// Quitting is asked about, which shows above the terminals.
    AskingToQuit,
    /// The shortcut asked for the Session bar of this window.
    FocusSessionBar(WindowId),
    OpenStartBox(WindowId),
    /// The usage lines have new numbers.
    UsageRead,
    /// Open the card panel on this card.
    ShowCard(String),
    /// Open the card panel on the card of this Session.
    ShowSessionCard(String),
    /// The start box pinned a folder or started in one: Settings is to be written.
    Folders(FolderChange),
    StatusBarText(u32),
    BarChoice(MenuEntry),
}

/// What a Working Doc belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocTarget {
    Ticket(String),
    External(String),
}

/// The Working Doc owner of a Session binding (`None` for Scratch).
pub fn doc_target(binding: &Binding) -> Option<DocTarget> {
    match binding {
        Binding::Ticket(id) => Some(DocTarget::Ticket(id.clone())),
        Binding::External { id, .. } => Some(DocTarget::External(id.clone())),
        Binding::Scratch => None,
    }
}

impl EventEmitter<AreaEvent> for TerminalArea {}

/// Counts for tests and `--smoke`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaSummary {
    /// Panes in the main window.
    pub panes: usize,
    /// Terminals in all windows.
    pub terminals: usize,
    pub alive: usize,
    /// Model windows: the main one plus detached ones.
    pub windows: usize,
}

/// Whether the terminal `s` names is one of this process (`own`). An ended Session without a
/// process could name another run's terminal.
fn of_this_run(s: &SessionRecord, own: u32) -> bool {
    s.pid
        .map_or(s.state != SessionState::Ended, |pid| pid == own)
}

/// The system's shell. The e2e tests have a neutral one, as their screenshots are published.
fn system_shell() -> ShellSpec {
    #[cfg(test)]
    return crate::e2e::neutral_shell();
    #[cfg(not(test))]
    kiln_core::terminal::default_shell()
}

pub struct TerminalArea {
    service: TerminalService,
    windows: Windows,
    views: HashMap<TerminalId, Entity<TerminalView>>,
    /// Document tabs (Working Doc viewers), keyed by their virtual tab ID.
    docs: HashMap<TerminalId, Entity<DocView>>,
    /// Diff tabs, keyed by their virtual tab ID (same ID space as `docs`).
    diffs: HashMap<TerminalId, Entity<DiffView>>,
    graphs: HashMap<TerminalId, Entity<GraphView>>,
    /// File tabs, keyed by their virtual tab ID (same ID space as `docs`).
    files: HashMap<TerminalId, Entity<FileView>>,
    /// The File and document tabs with unsaved changes.
    unsaved: HashSet<TerminalId>,
    next_doc: u64,
    /// Titles of the Tickets and External tickets that running Sessions are bound to.
    titles: HashMap<String, String>,
    /// What the header above each terminal shows, as of the last header poll.
    headers: HashMap<TerminalId, Header>,
    /// Counts the headers read ahead of their poll, which makes a poll on its way stale.
    headers_epoch: u64,
    /// Set by a test that forces a terminal's Claude flag, so the header poll leaves it alone.
    #[cfg(test)]
    pub(crate) claude_held: bool,
    /// Remembered Working Doc tabs not reopened because Tickets are off.
    held_tabs: Vec<TabSpec>,
    subs: HashMap<TerminalId, Subscription>,
    /// Session browsers (ADR-0008) by terminal, and the screencast panels that are open.
    browsers: HashMap<TerminalId, BrowserLink>,
    shots_kept: u64,
    browser_panels: HashMap<TerminalId, Entity<BrowserPanel>>,
    /// Working directory of new tabs (the Workspace root).
    cwd: PathBuf,
    dirs: Dirs,
    /// Open Workspace and Settings, for starting Sessions.
    pub(crate) context: Option<(Workspace, Settings)>,
    /// [`workspace_key_of`] the context's Workspace: it reads the disk, which render must not.
    pub(crate) workspace_key: String,
    /// The Session number of every terminal (see [`Numbers`]).
    numbers: Numbers,
    running: Running,
    /// Sessions being started, for the bar's busy sign.
    starting: usize,
    /// Sessions asked for by [`Self::start_session`] whose tab is not open yet.
    starting_for: Vec<(Binding, SessionId)>,
    /// The bar's Claude button is still starting one.
    claude_starting: bool,
    /// A shell in a further account is still being started.
    shell_starting: bool,
    /// The further account of the terminals that run in one, by its id.
    terminal_accounts: HashMap<TerminalId, String>,
    /// The first account's files; `None` takes them from Kiln's environment.
    first_account: Option<accounts::First>,
    names: poll::Names,
    fresh: launch::Fresh,
    dimmed: DimmedPanes,
    /// Card resolutions (results attached included), off the UI thread and in order.
    card_writes: Writes,
    /// Pull request cards with a Merge or Discard on its way to GitHub.
    pr_sends: HashSet<String>,
    /// Snapshot pruning ran once for this Workspace.
    pruned: bool,
    /// Tab titles of Session terminals (the Ticket ID or "Scratch").
    session_labels: HashMap<TerminalId, String>,
    /// Cards of the Workspace as of the last poll: every open one and the latest resolved ones.
    cards: Vec<Card>,
    /// Finished writes that patched `cards`: a poll that started before one brings stale cards.
    card_writes_done: u64,
    /// The Ticket open in the sidebar's detail view (the cards panel can filter by it).
    detail_ticket: Option<String>,
    /// Every Session in the index, as of the last poll.
    sessions: Vec<SessionRecord>,
    cards_open: bool,
    asked_session: Option<String>,
    usage_totals: Usage,
    /// The open card of a Sessions view, and its window.
    usage_card: Option<(WindowId, String)>,
    /// The Ticket sidebar is off screen: collapsed, or closed for room.
    sidebar_hidden: bool,
    cards_window: WindowId,
    /// What the Ticker shows from the Session logs and transcripts, as of the last poll.
    attention: HashMap<String, SessionAttention>,
    usage: UsageReport,
    /// What each live Session's log says beyond its activity, as of the last poll.
    digests: HashMap<String, Digest>,
    /// Warnings the user has marked "Seen".
    seen_warnings: Seen,
    /// Shared with the poll thread, which reads the logs and transcripts.
    ticker: Arc<Mutex<TickerState>>,
    /// Accepted findings and why the pending ones are not sent yet (9.2).
    deliveries: Vec<Delivery>,
    delivery_verdicts: HashMap<String, Verdict>,
    delivery_pump: deliver::Pump,
    /// A poll has come in, so what the chips hold is real.
    polled: bool,
    /// When the last poll succeeded.
    pub(crate) polled_at: Instant,
    notice: Option<String>,
    pub(crate) notifications: Notifications,
    pub(crate) idle: IdleAlerts,
    pub(crate) awake: Awake,
    /// The question whether to close what still works.
    pub(crate) closing: Option<ClosePrompt>,
    /// What is being looked at before it closes.
    pub(crate) checking: Vec<Target>,
    /// The user chose to quit with work running.
    #[cfg(test)]
    pub(crate) quit_confirmed: bool,
    /// Where a clicked notification reports its terminal.
    clicked: flume::Sender<Option<TerminalId>>,
    /// OS windows of detached windows (the main one is owned by the app root).
    handles: HashMap<WindowId, AnyWindowHandle>,
    /// Detached windows whose OS window is being opened.
    opening: HashSet<WindowId>,
    /// Kiln has no window: none is opened until [`Self::leave_background`].
    hidden: bool,
    /// Where the detached windows were when Kiln's windows closed.
    kept_bounds: HashMap<WindowId, WindowBounds>,
    /// Shells are being looked at before quitting without a window.
    pub(crate) looking_to_quit: bool,
    /// Where to open the OS window of a tab dragged out, in screen units.
    open_at: HashMap<WindowId, (Point<f32>, Option<Size<Pixels>>)>,
    /// Windows in the order they were last active: a stand-in for their stacking order.
    recent: Vec<WindowId>,
    pane_bounds: PaneBounds,
    /// Where the tab being dragged would land.
    drop_preview: Option<DropTarget>,
    /// What is saved for the next run, and the last run's offer.
    restore: Restoring,
    /// The Ghosts' director and what it last said.
    ghosts: ghosts::Ghosts,
    poll_every: std::time::Duration,
    _quit: Subscription,
}

impl TerminalArea {
    /// Creates the hub and reopens the remembered document, diff and File tabs. No terminal is
    /// started: the last run's are only offered (ADR-0017).
    /// Call [`TerminalArea::sync_windows`] afterwards (the constructor already schedules it).
    ///
    /// At `let tickets = this.tickets_enabled();`: Only documents, diffs and files come back by
    /// themselves; terminals wait for a click.
    pub fn new(
        dirs: &Dirs,
        ws: Workspace,
        settings: Settings,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cwd = ws.root().to_path_buf();
        let service = TerminalService::new();
        let (clicked, clicks) = flume::unbounded();
        crate::background::watch_ghosts(cx.weak_entity(), cx);
        cx.spawn(async move |this, cx| {
            while let Ok(id) = clicks.recv_async().await {
                if this.update(cx, |a, acx| a.open_clicked(id, acx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let quit = cx.on_app_quit(|this: &mut Self, cx| {
            this.keep_unsaved(cx);
            this.card_writes.drain(QUIT_LIMIT);
            this.save_tabs();
            this.save_usage();
            this.restore_quit();
            this.ghosts.shutdown();
            kiln_core::process_trees::end_all();
            this.awake.release();
            this.service.close_all();
            std::future::ready(())
        });
        let mut this = Self {
            service,
            windows: Windows::new(),
            views: HashMap::new(),
            docs: HashMap::new(),
            diffs: HashMap::new(),
            graphs: HashMap::new(),
            files: HashMap::new(),
            unsaved: HashSet::new(),
            next_doc: 0,
            titles: HashMap::new(),
            headers: HashMap::new(),
            headers_epoch: 0,
            #[cfg(test)]
            claude_held: false,
            held_tabs: Vec::new(),
            subs: HashMap::new(),
            browsers: HashMap::new(),
            shots_kept: 0,
            browser_panels: HashMap::new(),
            cwd,
            dirs: dirs.clone(),
            workspace_key: workspace_key_of(&ws),
            context: Some((ws, settings)),
            numbers: Numbers::default(),
            running: Running::default(),
            starting: 0,
            starting_for: Vec::new(),
            claude_starting: false,
            shell_starting: false,
            terminal_accounts: HashMap::new(),
            first_account: None,
            names: Default::default(),
            fresh: launch::Fresh::default(),
            dimmed: DimmedPanes::default(),
            card_writes: Writes::default(),
            pr_sends: HashSet::new(),
            pruned: false,
            session_labels: HashMap::new(),
            cards: Vec::new(),
            card_writes_done: 0,
            detail_ticket: None,
            sessions: Vec::new(),
            cards_open: false,
            asked_session: None,
            usage_totals: Usage::new(),
            usage_card: None,
            sidebar_hidden: false,
            cards_window: MAIN_WINDOW,
            attention: HashMap::new(),
            usage: UsageReport::default(),
            digests: HashMap::new(),
            seen_warnings: Seen::new(OffsetDateTime::now_utc()),
            ticker: Arc::default(),
            polled: false,
            polled_at: Instant::now(),
            deliveries: Vec::new(),
            delivery_verdicts: HashMap::new(),
            delivery_pump: deliver::Pump::default(),
            notice: None,
            notifications: Notifications::default(),
            idle: IdleAlerts::default(),
            awake: Awake::default(),
            closing: None,
            checking: Vec::new(),
            #[cfg(test)]
            quit_confirmed: false,
            clicked,
            handles: HashMap::new(),
            opening: HashSet::new(),
            hidden: false,
            kept_bounds: HashMap::new(),
            looking_to_quit: false,
            open_at: HashMap::new(),
            recent: Vec::new(),
            pane_bounds: Rc::default(),
            drop_preview: None,
            restore: Restoring::new(RestoreStore::new(dirs)),
            ghosts: ghosts::Ghosts::default(),
            poll_every: poll::POLL_EVERY,
            _quit: quit,
        };
        let tickets = this.tickets_enabled();
        let (open, held) = restorable_tabs(load_open_tabs(&this.dirs), tickets);
        this.held_tabs = held;
        for spec in open {
            if let Some(terminal) = this.spawn_terminal(&spec, cx) {
                this.windows.add_tab(MAIN_WINDOW, Tab { terminal, spec });
            }
        }
        this.restore_start(cx);
        this.start_polling(cx);
        this.start_headers(cx);
        this.start_retro(cx);
        this.start_ghosts(cx);
        this
    }

    /// The header of a terminal tab, once it was read.
    pub fn header(&self, id: TerminalId) -> Option<&Header> {
        self.headers.get(&id)
    }

    /// What the Sessions left running (38.2).
    pub fn left_running(&self) -> &Running {
        &self.running
    }

    /// What the last poll read for the usage lines.
    pub fn usage_totals(&self) -> &Usage {
        &self.usage_totals
    }

    /// The Sessions view of `window` shows this card open, or none.
    pub fn show_usage_card(&mut self, window: WindowId, session: Option<String>) {
        match session {
            Some(id) => self.usage_card = Some((window, id)),
            None => {
                if self.usage_card.as_ref().is_some_and(|(w, _)| *w == window) {
                    self.usage_card = None;
                }
            }
        }
    }

    pub fn set_sidebar_hidden(&mut self, hidden: bool) {
        self.sidebar_hidden = hidden;
    }

    /// Every Session in the index as of the last poll (all Workspaces).
    pub fn sessions(&self) -> &[SessionRecord] {
        &self.sessions
    }

    pub(crate) fn workspace(&self) -> Option<&Workspace> {
        self.context.as_ref().map(|(ws, _)| ws)
    }

    /// The Sessions with a live card, in the order the cards are listed.
    pub fn session_card_records(&self) -> Vec<&SessionRecord> {
        if self.context.is_none() {
            return Vec::new();
        }
        crate::live_card::listed(
            &self.sessions,
            &self.workspace_key,
            std::process::id(),
            OffsetDateTime::now_utc(),
            |id| self.session_terminal(id).map(|(n, _)| n),
            self.asked_session.as_deref(),
        )
    }

    /// The Session of this Workspace the Sessions view was asked for, however old: it has a card
    /// until the panel closes.
    pub fn ask_session(&mut self, session: &str) {
        self.asked_session = Some(session.to_owned());
    }

    /// The terminal of `session` while it lives, `Some(None)` once it has none; `None` when this
    /// Workspace has no such Session.
    pub fn living_terminal(&self, session: &str) -> Option<Option<TerminalId>> {
        let record = self
            .sessions
            .iter()
            .find(|s| s.id == session && s.workspace == self.workspace_key)?;
        Some(
            (record.state != SessionState::Ended)
                .then(|| self.session_terminal(session).map(|(_, t)| t))
                .flatten(),
        )
    }

    /// The Ticket sidebar is off screen: collapsed, or closed for room.
    pub fn sidebar_hidden(&self) -> bool {
        self.sidebar_hidden
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn dirs(&self) -> &Dirs {
        &self.dirs
    }

    /// One chip per running Session of this process (see [`chips::build`]).
    pub fn chips(&self) -> Vec<Chip> {
        if self.context.is_none() {
            return Vec::new();
        }
        let mut chips = chips::build(
            &self.sessions,
            &self.workspace_key,
            std::process::id(),
            &self.windows,
            &self.titles,
        );
        if !self.tickets_enabled() {
            chips.iter_mut().for_each(Chip::hide_ticket);
        }
        chips
    }

    /// Whether Settings has Tickets on.
    pub fn tickets_enabled(&self) -> bool {
        self.context
            .as_ref()
            .is_some_and(|(_, s)| s.tickets_enabled)
    }

    /// Usage totals, limits and each Session's statusline reading, as of the last poll.
    pub fn usage(&self) -> &UsageReport {
        &self.usage
    }

    /// The status bar's chips now (see [`ticker_model::build`]).
    pub fn ticker_items(&self) -> Vec<TickerItem> {
        self.with_ticker_input(ticker_model::build)
    }

    /// Sessions that wait on the user, longest wait first.
    pub fn needs_you(&self) -> Vec<NeedsRow> {
        self.with_ticker_input(ticker_model::needs_you)
    }

    /// Tickets that wait on you; none while Tickets are off.
    pub fn tickets_awaiting(&self) -> Vec<TicketRow> {
        self.with_ticker_input(ticker_model::tickets_awaiting)
    }

    /// What each chip holds, once a poll has come in.
    pub fn chip_keys(&self) -> Option<ChipKeys> {
        self.polled
            .then(|| self.with_ticker_input(ticker_model::chip_keys))
    }

    fn with_ticker_input<T>(&self, f: impl FnOnce(&TickerInput<'_>) -> T) -> T {
        let chips = self.chips();
        let waiting = chips
            .iter()
            .filter_map(|c| Some((c.session.clone(), self.waiting_for(c.terminal)?)))
            .collect();
        f(&TickerInput {
            chips: &chips,
            attention: &self.attention,
            waiting: &waiting,
            cards: &self.cards,
            tickets: self.tickets_enabled(),
        })
    }

    /// The number and terminal of a Session of this process whose terminal is still open.
    pub fn session_terminal(&self, session: &str) -> Option<(u32, TerminalId)> {
        let s = self.sessions.iter().find(|s| s.id == session)?;
        let own = std::process::id();
        if !of_this_run(s, own) {
            return None;
        }
        let terminal = TerminalId(s.terminal?);
        self.numbers
            .list()
            .into_iter()
            .find(|(_, t)| *t == terminal)
            .map(|(n, _)| (n, terminal))
    }

    /// The live Session of this process in terminal `id`.
    pub fn session_in(&self, id: TerminalId) -> Option<&SessionRecord> {
        let own = std::process::id();
        self.sessions.iter().rev().find(|s| {
            s.terminal == Some(id.0)
                && s.pid.is_none_or(|p| p == own)
                && s.state != SessionState::Ended
        })
    }

    /// What follows "Session " for `session`: its terminal's number while that terminal is open,
    /// else the end of its ID.
    pub fn session_name(&self, session: &str) -> String {
        self.session_terminal(session).map_or_else(
            || kiln_core::session::short_id(session).to_owned(),
            |(n, _)| n.to_string(),
        )
    }

    /// What names the closed `terminal`: its Session's Ticket, else the end of the Session's ID.
    /// `None` for a terminal that held no Session.
    fn ended_name(&self, terminal: TerminalId) -> Option<String> {
        let own = std::process::id();
        let session = self
            .sessions
            .iter()
            .rev()
            .find(|s| s.terminal == Some(terminal.0) && of_this_run(s, own))?;
        Some(session.binding.id().map_or_else(
            || format!("Session {}", kiln_core::session::short_id(&session.id)),
            str::to_owned,
        ))
    }

    /// The warnings of `session` not marked "Seen", newest first.
    pub fn unseen_warnings(&self, session: &str) -> Vec<&Warning> {
        self.digests.get(session).map_or_else(Vec::new, |d| {
            let unseen = d.warnings.iter().filter(|w| self.seen_warnings.unseen(w));
            crate::warnings_model::merged(unseen.collect())
        })
    }

    pub fn mark_warning_seen(&mut self, id: &str, cx: &mut Context<Self>) {
        let all = self.digests.values().flat_map(|d| &d.warnings);
        self.seen_warnings.mark_row(id, all);
        cx.notify();
    }

    /// Every live Session's digest, as of the last poll.
    pub fn digests(&self) -> &HashMap<String, Digest> {
        &self.digests
    }

    /// Shows `message` in the notice line.
    pub fn set_notice(&mut self, message: String, cx: &mut Context<Self>) {
        self.notice = Some(message);
        cx.notify();
    }

    /// A chip was clicked: select its Session's tab.
    pub fn focus_chip(&mut self, chip: &Chip, cx: &mut Context<Self>) {
        self.activate(chip.terminal, cx);
    }

    /// Where a Session's line leads: its terminal while it has one here, else its card.
    ///
    /// At `match self.living_terminal(session).flatten()`: Not `session_terminal`: an ended
    /// Session's terminal may host a newer one.
    pub fn show_session(&mut self, session: &str, cx: &mut Context<Self>) {
        match self.living_terminal(session).flatten() {
            Some(terminal) => self.show_numbered(MAIN_WINDOW, terminal, cx),
            None => {
                self.ask_session(session);
                cx.emit(AreaEvent::ShowSessionCard(session.to_owned()));
            }
        }
    }

    /// Asks the card panel for the card `id`.
    pub fn show_decision(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.emit(AreaEvent::ShowCard(id.to_owned()));
    }

    /// Asks the sidebar to open a Ticket's detail.
    pub fn open_ticket(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.emit(AreaEvent::OpenTicket(id.to_owned()));
    }

    /// The active tab of the focused pane of the focused window.
    pub fn focused_tab(&self) -> Option<Tab> {
        let l = self.windows.layout(self.windows.focused())?;
        l.pane(l.focus())?.active_tab().cloned()
    }

    pub(crate) fn attention(&self) -> &HashMap<String, SessionAttention> {
        &self.attention
    }

    pub(crate) fn clicked(&self) -> &flume::Sender<Option<TerminalId>> {
        &self.clicked
    }

    /// Shells found running a command before the header poll saw it: their id and the line.
    pub(crate) fn found_commands(&mut self, found: Vec<(TerminalId, Option<String>)>) {
        if found.is_empty() {
            return;
        }
        self.headers_epoch += 1;
        for (id, command) in found {
            let header = self.headers.entry(id).or_default();
            header.child = true;
            header.command = command;
        }
    }

    pub fn service(&self) -> &TerminalService {
        &self.service
    }

    pub fn windows(&self) -> &Windows {
        &self.windows
    }

    /// The main window's layout.
    pub fn layout(&self) -> &Layout {
        self.windows.main()
    }

    /// Where new shells start when no terminal says otherwise.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn set_cwd(&mut self, cwd: PathBuf) {
        self.cwd = cwd;
    }

    /// The open Workspace and Settings, used to start Sessions.
    pub fn brief_context(&self) -> Option<(Workspace, Settings, Dirs)> {
        let (ws, settings) = self.context.clone()?;
        Some((ws, settings, self.dirs.clone()))
    }

    pub fn set_context(&mut self, ws: Workspace, settings: Settings) {
        self.workspace_key = workspace_key_of(&ws);
        self.context = Some((ws, settings));
        self.name_accounts();
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn view(&self, id: TerminalId) -> Option<&Entity<TerminalView>> {
        self.views.get(&id)
    }

    /// The OS window of a detached window, once opened.
    pub fn window_handle(&self, id: WindowId) -> Option<AnyWindowHandle> {
        self.handles.get(&id).copied()
    }

    pub fn summary(&self) -> AreaSummary {
        let ids: Vec<TerminalId> = self
            .windows
            .terminal_ids()
            .into_iter()
            .filter(|id| {
                !self.docs.contains_key(id)
                    && !self.diffs.contains_key(id)
                    && !self.graphs.contains_key(id)
                    && !self.files.contains_key(id)
            })
            .collect();
        AreaSummary {
            panes: self.windows.main().pane_count(),
            terminals: ids.len(),
            alive: ids
                .iter()
                .filter(|id| self.service.get(**id).is_some_and(|t| t.is_alive()))
                .count(),
            windows: self.windows.window_count(),
        }
    }

    pub fn terminal(&self, id: TerminalId) -> Option<kiln_core::terminal::TerminalHandle> {
        self.service.get(id)
    }

    #[cfg(test)]
    pub fn terminal_view(&self, id: TerminalId) -> Option<Entity<TerminalView>> {
        self.views.get(&id).cloned()
    }

    /// Short name of a window for buttons and titles.
    pub fn window_label(id: WindowId) -> String {
        if id == MAIN_WINDOW {
            "Main".to_string()
        } else {
            format!("Window {}", id.0)
        }
    }

    /// What Kiln named a Session it started (its Ticket), over the terminal's own title.
    pub fn session_label(&self, id: TerminalId) -> Option<&str> {
        self.session_labels.get(&id).map(String::as_str)
    }

    pub fn tab_label(&self, tab: &Tab) -> String {
        let handle = self.service.get(tab.terminal);
        let title = match self.session_labels.get(&tab.terminal) {
            Some(label) => label.clone(),
            None => handle
                .as_ref()
                .and_then(|h| h.title())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| tab.spec.title.clone()),
        };
        match handle.and_then(|h| h.exit_status()) {
            Some(code) => format!("{title} (exited {code})"),
            None if self.unsaved.contains(&tab.terminal) => format!("\u{25cf} {title}"),
            None => title,
        }
    }

    /// The shell of Settings `shell`, `None` when that is blank.
    fn chosen_shell(&self) -> Option<ShellSpec> {
        self.context
            .as_ref()
            .and_then(|(_, s)| launch::shell_spec(&s.shell))
    }

    /// The shell of a new terminal.
    fn new_shell(&self) -> ShellSpec {
        self.chosen_shell().unwrap_or_else(system_shell)
    }

    /// The status bar items switched off.
    pub fn status_bar_hidden(&self) -> &[String] {
        self.context
            .as_ref()
            .map_or(&[], |(_, s)| s.status_bar_hidden.as_slice())
    }

    pub fn status_bar_text(&self) -> u32 {
        self.context
            .as_ref()
            .map_or(DEFAULT_STATUS_BAR_TEXT, |(_, s)| s.status_bar_text)
    }

    pub fn default_spec(&self) -> TabSpec {
        let chosen = self.chosen_shell();
        let shell = self.new_shell();
        let title = std::path::Path::new(&shell.program)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("shell")
            .to_string();
        TabSpec {
            title,
            program: chosen.as_ref().map(|s| s.program.clone()),
            args: chosen.map(|s| s.args).unwrap_or_default(),
            cwd: Some(self.cwd.clone()),
            doc: None,
            diff: None,
            file: None,
            graph: None,
        }
    }

    /// Remembers the open document and diff tabs of every window.
    fn save_tabs(&mut self) {
        let tabs = self
            .windows
            .terminal_ids()
            .into_iter()
            .filter_map(|id| self.windows.tab(id))
            .map(|t| &t.spec);
        if let Err(e) = save_open_tabs(&self.dirs, tabs.chain(&self.held_tabs)) {
            self.notice = Some(format!("Could not save the open tabs: {e}"));
        }
    }

    /// Persists the open tabs, syncs OS windows, focuses the active terminal and repaints.
    fn after_change(&mut self, cx: &mut Context<Self>) {
        self.save_tabs();
        self.restore_changed(cx);
        self.sync_windows(cx);
        self.sync_browser_panels(cx);
        self.focus_active(cx);
        cx.notify();
    }

    pub fn numbers(&self) -> &Numbers {
        &self.numbers
    }

    #[cfg(test)]
    pub(crate) fn renumber(&mut self, terminals: &[(TerminalId, u32)]) {
        for &(terminal, _) in terminals {
            self.numbers.remove(terminal);
        }
        for &(terminal, number) in terminals {
            self.numbers.assign(terminal);
            self.numbers.restore(&[(terminal, Some(number))]);
        }
    }

    /// Whether a terminal is Claude or a shell now.
    pub fn kind(&self, id: TerminalId) -> Launch {
        let Some(t) = self.service.get(id) else {
            return Launch::Shell;
        };
        let detected = self.headers.get(&id).is_some_and(|h| h.claude);
        kind_of(t.is_alive(), t.agent_phase(), detected)
    }

    /// The panes drawn darkened: the unfocused ones of a split.
    pub fn dimmed_panes(&self) -> DimmedPanes {
        self.dimmed.clone()
    }

    /// The Settings the app runs with, once a Workspace is open.
    pub fn settings(&self) -> Option<Settings> {
        self.context.as_ref().map(|(_, s)| s.clone())
    }

    /// The terminal or document tab shown in the focused pane of `window`.
    pub fn active_terminal(&self, window: WindowId) -> Option<TerminalId> {
        let l = self.windows.layout(window)?;
        l.pane(l.focus())
            .and_then(kiln_core::layout::Pane::active_tab)
            .map(|t| t.terminal)
    }
}

#[cfg(test)]
mod run_tests {
    use super::*;

    #[test]
    fn an_ended_session_without_a_process_names_no_terminal_of_this_run() {
        let mut s = SessionRecord {
            id: "s".into(),
            state: SessionState::Ended,
            binding: kiln_core::session::Binding::Scratch,
            workspace: String::new(),
            cwd: String::new(),
            agent: "claude".into(),
            branch: None,
            terminal: Some(1),
            pid: None,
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
            account: None,
        };
        assert!(!of_this_run(&s, 7));
        s.pid = Some(7);
        assert!(of_this_run(&s, 7));
        assert!(!of_this_run(&s, 8));
    }
}
