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
//! shell) and `cmd` on macOS. See [`KEYMAP`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Instant;

use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, EventEmitter, KeyBinding, Pixels, Point, Size,
    Subscription, Task, Window, WindowBounds, WindowOptions, actions, point, prelude::*, px, size,
};
use gpui_component::{Root, TitleBar};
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
use kiln_core::recovery;
use kiln_core::restore::RestoreStore;
use kiln_core::review::deliver::{self, Delivery, DeliveryStore, Verdict};
use kiln_core::session::SessionState;
use kiln_core::session::{
    Binding, PreparedSession, SessionId, SessionRecord, StartOptions, default_hook_path,
    prepare_session_opts, workspace_key_of,
};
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
use crate::browser_panel::BrowserPanel;
use crate::chips::{self, Chip, title_key};
use crate::close_prompt::{ClosePrompt, Target};
use crate::diff_view::DiffView;
use crate::doc_view::DocView;
use crate::doc_view::OpenSource;
use crate::file_view::{FileEvent, FileView};
use crate::frame::Frame;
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

mod restoring;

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

/// Screen units per logical unit of a window: Windows places windows in physical pixels.
fn screen_scale(window: &Window) -> f32 {
    if cfg!(windows) {
        window.scale_factor()
    } else {
        1.0
    }
}

/// The content rectangle of a window, in screen units.
///
/// At `let top = (bounds.size.height - …`: The title bar, on the platforms whose window bounds
/// include it.
fn screen_rect(window: &Window) -> Rect {
    let (bounds, view, k) = (
        window.bounds(),
        window.viewport_size(),
        screen_scale(window),
    );
    let top = (bounds.size.height - view.height).max(px(0.0));
    Rect {
        x: bounds.origin.x.as_f32() * k,
        y: (bounds.origin.y + top).as_f32() * k,
        w: view.width.as_f32() * k,
        h: view.height.as_f32() * k,
    }
}

/// The pointer at `at` in `window`, as a [`DragSource`].
///
/// At `let screen = (cx.compositor_name() != …`: Wayland does not tell a client where its windows
/// are.
pub fn drag_source(id: WindowId, at: Point<Pixels>, window: &Window, cx: &App) -> DragSource {
    let screen = (cx.compositor_name() != "Wayland").then(|| {
        let (r, k) = (screen_rect(window), screen_scale(window));
        point(r.x + at.x.as_f32() * k, r.y + at.y.as_f32() * k)
    });
    DragSource { window: id, screen }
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
        MaximisePane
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
    /// The usage lines have new numbers.
    UsageRead,
    /// Open the card panel on this card.
    ShowCard(String),
    /// Open the card panel on the card of this Session.
    ShowSessionCard(String),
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

/// True when `path` is `root` or lies under it (case-insensitive on Windows, either separator).
pub fn path_inside(path: &Path, root: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    let (p, r) = (norm(path), norm(root));
    let r = r.trim_end_matches('/');
    p == r || p.strip_prefix(r).is_some_and(|rest| rest.starts_with('/'))
}

/// The browser of a Session tab.
struct BrowserLink {
    endpoint: Endpoint,
    /// `None` for `--smoke`'s fake browser.
    browser: Option<Weak<Browser>>,
    headed: bool,
    /// A page with content is open; until then there is no button.
    content: bool,
    /// Follows the pages; dropped with the link.
    _watch: Option<Task<()>>,
    /// Takes the pictures of the Session's pages (42.2); dropped with the link.
    _capture: Option<Task<()>>,
}

impl BrowserLink {
    fn alive(&self) -> bool {
        self.browser
            .as_ref()
            .is_none_or(|b| b.upgrade().is_some_and(|b| b.is_running()))
    }
}

/// Terminal IDs at or above this number belong to document tabs, which have no terminal.
const DOC_TAB_BASE: u64 = 1 << 48;

impl EventEmitter<AreaEvent> for TerminalArea {}

#[cfg(target_os = "macos")]
const MAC: bool = true;
#[cfg(not(target_os = "macos"))]
const MAC: bool = false;

/// One row of the keymap: action, Windows/Linux keys, macOS keys.
pub struct KeyRow {
    /// Documentation column (shown by tests on failure).
    #[allow(dead_code)]
    pub action: &'static str,
    pub other: &'static str,
    pub mac: &'static str,
}

/// The terminal keymap (also documented in `crates/app/README.md` and `MANUAL-CHECKS.md`).
pub const KEYMAP: &[KeyRow] = &[
    KeyRow {
        action: "New shell (in the focused terminal's folder)",
        other: "ctrl-shift-t",
        mac: "cmd-t",
    },
    KeyRow {
        action: "Close tab",
        other: "ctrl-shift-w",
        mac: "cmd-w",
    },
    KeyRow {
        action: "Close pane (and its tabs)",
        other: "ctrl-shift-q",
        mac: "cmd-shift-w",
    },
    KeyRow {
        action: "Split right",
        other: "ctrl-shift-d",
        mac: "cmd-d",
    },
    KeyRow {
        action: "Split down",
        other: "ctrl-shift-e",
        mac: "cmd-shift-d",
    },
    KeyRow {
        action: "Focus pane left",
        other: "alt-shift-left",
        mac: "cmd-alt-left",
    },
    KeyRow {
        action: "Focus pane right",
        other: "alt-shift-right",
        mac: "cmd-alt-right",
    },
    KeyRow {
        action: "Focus pane up",
        other: "alt-shift-up",
        mac: "cmd-alt-up",
    },
    KeyRow {
        action: "Focus pane down",
        other: "alt-shift-down",
        mac: "cmd-alt-down",
    },
    KeyRow {
        action: "Next tab",
        other: "ctrl-pagedown",
        mac: "cmd-shift-]",
    },
    KeyRow {
        action: "Previous tab",
        other: "ctrl-pageup",
        mac: "cmd-shift-[",
    },
    KeyRow {
        action: "Paste",
        other: "ctrl-shift-v",
        mac: "cmd-v",
    },
    KeyRow {
        action: "Detach tab to a new window",
        other: "ctrl-shift-o",
        mac: "cmd-shift-o",
    },
    KeyRow {
        action: "Re-dock tab to the main window",
        other: "ctrl-shift-r",
        mac: "cmd-shift-r",
    },
    KeyRow {
        action: "Show or hide the ticket sidebar",
        other: "ctrl-shift-b",
        mac: "cmd-b",
    },
    KeyRow {
        action: "New ticket (focus quick-create)",
        other: "ctrl-shift-n",
        mac: "cmd-n",
    },
    KeyRow {
        action: "Filter tickets",
        other: "ctrl-shift-l",
        mac: "cmd-shift-f",
    },
    KeyRow {
        action: "Show or hide the diff sidebar",
        other: "ctrl-shift-g",
        mac: "cmd-shift-g",
    },
    KeyRow {
        action: "Search past Sessions",
        other: "ctrl-shift-s",
        mac: "cmd-shift-s",
    },
    KeyRow {
        action: "Maximise the pane, or bring the split back",
        other: "ctrl-shift-m",
        mac: "cmd-shift-m",
    },
    KeyRow {
        action: "Find in terminal",
        other: "ctrl-shift-f",
        mac: "cmd-f",
    },
];

/// Registers the terminal key bindings. Call once at startup.
///
/// At `let by = |action: &str|`: Rows added later are looked up by action, so their place can't
/// matter.
pub fn bind_keys(cx: &mut App) {
    crate::file_view::bind_keys(cx);
    crate::close_prompt::bind_keys(cx);
    let k = |row: usize| {
        let r = &KEYMAP[row];
        if MAC { r.mac } else { r.other }
    };
    let by = |action: &str| {
        let row = KEYMAP.iter().position(|r| r.action == action);
        k(row.expect("action is in KEYMAP"))
    };
    let area = Some("TerminalArea");
    let app = Some("KilnApp");
    cx.bind_keys([
        KeyBinding::new(k(0), NewTab, area),
        KeyBinding::new(k(1), CloseTab, area),
        KeyBinding::new(k(2), ClosePane, area),
        KeyBinding::new(k(3), SplitRight, area),
        KeyBinding::new(k(4), SplitDown, area),
        KeyBinding::new(k(5), FocusLeft, area),
        KeyBinding::new(k(6), FocusRight, area),
        KeyBinding::new(k(7), FocusUp, area),
        KeyBinding::new(k(8), FocusDown, area),
        KeyBinding::new(k(9), NextTab, area),
        KeyBinding::new(k(10), PrevTab, area),
        KeyBinding::new(k(11), crate::terminal_view::Paste, Some("Terminal")),
        KeyBinding::new(k(12), DetachTab, area),
        KeyBinding::new(k(13), RedockTab, area),
        KeyBinding::new(k(14), crate::sidebar::ToggleSidebar, app),
        KeyBinding::new(k(15), crate::sidebar::FocusQuickCreate, app),
        KeyBinding::new(k(16), crate::sidebar::FocusFilter, app),
        KeyBinding::new(k(17), crate::diff_sidebar::ToggleDiffPanel, app),
        KeyBinding::new(
            by("Maximise the pane, or bring the split back"),
            MaximisePane,
            area,
        ),
        KeyBinding::new(
            by("Find in terminal"),
            crate::find_bar::Find,
            Some("FindScope"),
        ),
        KeyBinding::new("tab", crate::terminal_view::SendTab, Some("Terminal")),
        KeyBinding::new(
            "shift-tab",
            crate::terminal_view::SendBackTab,
            Some("Terminal"),
        ),
    ]);
}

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

/// The shell of a new terminal. The e2e tests have a neutral one, as their screenshots are
/// published.
fn new_shell() -> ShellSpec {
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
    workspace_key: String,
    /// The Session number of every terminal (see [`Numbers`]).
    numbers: Numbers,
    running: Running,
    /// Sessions being started, for the bar's busy sign.
    starting: usize,
    /// Sessions asked for by [`Self::start_session`] whose tab is not open yet.
    starting_for: Vec<(Binding, SessionId)>,
    /// The bar's Claude button is still starting one.
    claude_starting: bool,
    dimmed: DimmedPanes,
    /// Card resolutions (results attached included), off the UI thread and in order.
    card_writes: Writes,
    /// Snapshot pruning ran once for this Workspace.
    pruned: bool,
    /// Tab titles of Session terminals (the Ticket ID or "Scratch").
    session_labels: HashMap<TerminalId, String>,
    /// Cards of the Workspace as of the last poll: every open one and the latest resolved ones.
    cards: Vec<Card>,
    /// The Ticket open in the sidebar's detail view (the cards panel can filter by it).
    detail_ticket: Option<String>,
    /// Every Session in the index, as of the last poll.
    sessions: Vec<SessionRecord>,
    cards_open: bool,
    asked_session: Option<String>,
    usage_totals: Usage,
    /// The open card of a Sessions view, and its window.
    usage_card: Option<(WindowId, String)>,
    /// The Ticket sidebar is collapsed.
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
    _quit: Subscription,
}

/// Resolved cards kept for the panel's "show resolved" list.
const RESOLVED_KEPT: usize = 100;

/// Every open card of the Workspace `key` and its latest [`RESOLVED_KEPT`] resolved ones, oldest
/// first.
fn recent_cards(store: &CardStore, key: &str) -> kiln_core::Result<Vec<Card>> {
    let mut mine: Vec<Card> = store
        .load()?
        .cards
        .into_iter()
        .filter(|c| c.workspace == key)
        .collect();
    let resolved = mine.iter().filter(|c| !c.is_open()).count();
    let mut drop = resolved.saturating_sub(RESOLVED_KEPT);
    mine.retain(|c| {
        if c.is_open() || drop == 0 {
            return true;
        }
        drop -= 1;
        false
    });
    Ok(mine)
}

/// Session logs and transcripts as read so far (see [`kiln_core::attention`], [`kiln_core::usage`]).
#[derive(Default)]
struct TickerState {
    attention: AttentionCache,
    digests: DigestCache,
    /// Loaded from `usage.json` by the first poll.
    usage: Option<UsageStore>,
    unsaved: bool,
    /// The Workspace's lasting usage records (ADR-0018).
    records: UsageCounter,
    saved_at: Option<Instant>,
}

/// `usage.json` is written at most this often (and when Kiln quits).
const USAGE_SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

fn lock(state: &Mutex<TickerState>) -> MutexGuard<'_, TickerState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

impl TickerState {
    /// Reads the new log lines and transcript lines of the recent Sessions and returns what the
    /// Ticker needs: each Session's state and the usage totals.
    ///
    /// At `let _ = store.save(&dirs.usage_file());`: A cache: failing to write it only costs a
    /// re-read at the next start.
    fn update(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        now: OffsetDateTime,
    ) -> (HashMap<String, SessionAttention>, UsageReport) {
        self.attention.refresh(dirs, sessions, now);
        let states = self.attention.states();
        let store = self
            .usage
            .get_or_insert_with(|| UsageStore::load(&dirs.usage_file()));
        self.unsaved |= store.refresh_all(&states);
        self.unsaved |= store.refresh_reported(&dirs.statusline_dir(), now);
        store.prune(now);
        self.records
            .record_due(ws, dirs, sessions, std::process::id(), now);
        let due = self
            .saved_at
            .is_none_or(|at| at.elapsed() >= USAGE_SAVE_EVERY);
        if self.unsaved && due {
            let _ = store.save(&dirs.usage_file());
            self.unsaved = false;
            self.saved_at = Some(Instant::now());
        }
        (states, store.report(now))
    }

    /// The digest of each of `sessions` (ID and repository root) from its event log.
    ///
    /// At `for (id, root) in sessions`: A collision shows only against cached Sessions, so all are
    /// read before any digest.
    fn digests(
        &mut self,
        dirs: &Dirs,
        sessions: &[(String, String)],
        entries: &[CheckEntry],
    ) -> HashMap<String, Digest> {
        self.digests
            .retain(|id| sessions.iter().any(|(s, _)| s == id));
        let log = |id: &str| dirs.events_dir().join(format!("{id}.jsonl"));
        for (id, root) in sessions {
            let _ = self.digests.refreshed(id, &log(id), root, entries);
        }
        sessions
            .iter()
            .filter_map(|(id, root)| {
                let tracker = self.digests.refreshed(id, &log(id), root, entries).ok()?;
                Some((id.clone(), tracker.digest()))
            })
            .collect()
    }

    /// What the usage lines on screen show (ADR-0018).
    fn totals(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        wanted: Vec<Subject>,
    ) -> Usage {
        wanted
            .into_iter()
            .map(|subject| {
                let total = match &subject {
                    Subject::Ticket(id) => self.records.ticket_total(ws, dirs, sessions, id),
                    Subject::Session(id) => {
                        let known = self.records.session_total(ws, dirs, sessions, id);
                        TicketTotal {
                            sessions: 1,
                            unrecorded: usize::from(known.is_none()),
                            models: known.unwrap_or_default(),
                        }
                    }
                };
                (subject, total)
            })
            .collect()
    }

    fn save(&mut self, dirs: &Dirs) {
        if let (true, Some(store)) = (self.unsaved, &self.usage) {
            let _ = store.save(&dirs.usage_file());
            self.unsaved = false;
        }
    }
}

/// How often Session events are read.
const POLL_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// What one poll needs, copied out of the hub so it can run on a background thread.
struct PollJob {
    ws: Workspace,
    dirs: Dirs,
    settings: Settings,
    live: HashSet<u64>,
    /// Prune snapshots of Sessions older than this many days first (once per start).
    prune_days: Option<u32>,
    ticker: Arc<Mutex<TickerState>>,
    /// The usage lines on screen.
    wanted: Vec<Subject>,
    processes: ProcessJob,
}

/// What one reading of the processes needs.
struct ProcessJob {
    watch: Arc<Mutex<processes_panel::Watch>>,
    agent_command: String,
    ports: bool,
    service: TerminalService,
}

impl ProcessJob {
    fn run(self) -> processes_panel::Scan {
        processes_panel::scan(&self.watch, &self.agent_command, self.ports, &self.service)
    }
}

struct PollResult {
    cards: Vec<Card>,
    sessions: Vec<SessionRecord>,
    tickets_changed: bool,
    /// Tab titles by terminal number, for the Sessions of this process.
    labels: HashMap<u64, String>,
    titles: HashMap<String, String>,
    attention: HashMap<String, SessionAttention>,
    usage: UsageReport,
    totals: Usage,
    digests: HashMap<String, Digest>,
    deliveries: Vec<Delivery>,
    processes: processes_panel::Scan,
}

impl PollJob {
    /// At `let now = OffsetDateTime::now_utc();`: Not those that can have a card.
    fn run(self) -> Option<PollResult> {
        let mut index = Index::open(&self.ws, &self.dirs).ok()?;
        let tickets_changed = index.sync().ok()?.changed();
        if let Some(days) = self.prune_days {
            let _ = index.sync_sessions(&self.dirs, &self.settings.external_prefixes);
            let age = std::time::Duration::from_secs(u64::from(days) * 86_400);
            let _ = index.prune_snapshots(age);
        }
        let opts = SyncOptions {
            live_terminals: Some(self.live),
            ..SyncOptions::default()
        };
        index
            .sync_sessions_and_cards(&self.dirs, &self.settings.external_prefixes, &opts)
            .ok()?;
        let own = std::process::id();
        let sessions = index.sessions().ok()?;
        if let Some(days) = self.prune_days {
            let now = OffsetDateTime::now_utc();
            let carded: Vec<&str> = sessions
                .iter()
                .filter(|s| crate::live_card::may_have_card(s, now))
                .map(|s| s.id.as_str())
                .collect();
            let age = std::time::Duration::from_secs(u64::from(days) * 86_400);
            let root = self.dirs.page_shots_root();
            kiln_core::page_shots::prune(&root, age, std::time::SystemTime::now(), &carded);
        }
        let (attention, usage) =
            lock(&self.ticker).update(&self.ws, &self.dirs, &sessions, OffsetDateTime::now_utc());
        let labels = sessions
            .iter()
            .filter(|s| s.pid.is_none_or(|p| p == own))
            .filter_map(|s| {
                let binding = chips::shown_binding(&s.binding, self.settings.tickets_enabled);
                Some((s.terminal?, binding.label()))
            })
            .collect();
        let key = workspace_key_of(&self.ws);
        let cards = recent_cards(&CardStore::new(self.dirs.cards_file()), &key).ok()?;
        let running: Vec<&SessionRecord> = sessions
            .iter()
            .filter(|s| s.workspace == key && s.state != SessionState::Ended)
            .filter(|s| s.pid.is_none_or(|p| p == own))
            .collect();
        let mut titles = HashMap::new();
        for s in &running {
            let title = match &chips::shown_binding(&s.binding, self.settings.tickets_enabled) {
                Binding::Ticket(id) => index.resolve(id).ok().map(|t| t.title),
                Binding::External { id, .. } => {
                    index.external(id).ok().flatten().and_then(|e| e.title)
                }
                Binding::Scratch => None,
            };
            if let (Some(id), Some(title)) = (s.binding.id(), title) {
                titles.insert(title_key(id), title);
            }
        }
        let roots: Vec<(String, String)> = running
            .iter()
            .map(|s| (s.id.clone(), context_for(&index, s).root))
            .collect();
        let digests = lock(&self.ticker).digests(&self.dirs, &roots, &self.ws.checks().0);
        let totals = lock(&self.ticker).totals(&self.ws, &self.dirs, &sessions, self.wanted);
        Some(PollResult {
            processes: self.processes.run(),
            totals,
            digests,
            cards,
            sessions,
            tickets_changed,
            labels,
            titles,
            attention,
            usage,
            deliveries: DeliveryStore::for_dirs(&self.dirs)
                .load()
                .unwrap_or_default(),
        })
    }
}

/// Default size of a detached window.
const DETACHED_SIZE: (f32, f32) = (800.0, 520.0);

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
            files: HashMap::new(),
            unsaved: HashSet::new(),
            next_doc: 0,
            titles: HashMap::new(),
            headers: HashMap::new(),
            headers_epoch: 0,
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
            dimmed: DimmedPanes::default(),
            card_writes: Writes::default(),
            pruned: false,
            session_labels: HashMap::new(),
            cards: Vec::new(),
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
        this
    }

    /// Every [`HEADER_EVERY`]: reads each terminal's folder and branch off the UI thread.
    fn start_headers(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut branches = Branches::new();
            loop {
                let kept = std::mem::take(&mut branches);
                let Ok((job, epoch)) =
                    this.update(cx, |a, _| (a.header_job(kept), a.headers_epoch))
                else {
                    break;
                };
                if let Some(job) = job {
                    let (headers, used) = cx
                        .background_executor()
                        .spawn(async move { job.run() })
                        .await;
                    branches = used;
                    let applied = this.update(cx, |a, acx| {
                        if a.headers_epoch == epoch && a.headers != headers {
                            for (id, header) in &headers {
                                if let Some(t) = a.service.get(*id) {
                                    t.set_claude_seen(header.claude);
                                }
                            }
                            a.headers = headers;
                            a.check_closing(acx);
                            a.restore_changed(acx);
                            acx.notify();
                        }
                    });
                    if applied.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(HEADER_EVERY).await;
            }
        })
        .detach();
    }

    /// `None` while there is no terminal to read.
    fn header_job(&self, branches: Branches) -> Option<HeaderJob> {
        let (ws, _) = self.context.as_ref()?;
        let terminals: Vec<_> = self
            .views
            .keys()
            .filter_map(|id| Some((*id, self.service.get(*id)?)))
            .collect();
        if terminals.is_empty() {
            return None;
        }
        let docs = self
            .chips()
            .iter()
            .filter_map(|c| Some((c.terminal, doc_target(&c.binding)?)))
            .collect();
        Some(HeaderJob {
            ws: ws.clone(),
            terminals,
            docs,
            branches,
        })
    }

    /// The header of a terminal tab, once it was read.
    pub fn header(&self, id: TerminalId) -> Option<&Header> {
        self.headers.get(&id)
    }

    /// Every [`POLL_EVERY`]: reads new Session events (raising drift cards, ending stale
    /// Sessions) off the UI thread, then refreshes tab titles and the card badge.
    ///
    /// At `let Ok(job) = this.update(cx, |a, acx|`: Here and not after the poll, which may keep
    /// failing.
    fn start_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let Ok(job) = this.update(cx, |a, acx| {
                    a.check_awake(Instant::now());
                    a.check_closing(acx);
                    a.check_background(acx);
                    a.poll_job()
                }) else {
                    break;
                };
                let Some(job) = job else { continue };
                let result = cx
                    .background_executor()
                    .spawn(async move { job.run() })
                    .await;
                if this.update(cx, |a, acx| a.apply_poll(result, acx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_job(&mut self) -> Option<PollJob> {
        let (ws, settings) = self.context.clone()?;
        let prune_days = (!self.pruned).then(|| settings.snapshot_prune_days());
        self.pruned = true;
        Some(PollJob {
            processes: self.process_job(&settings),
            prune_days,
            ws,
            dirs: self.dirs.clone(),
            settings,
            live: self.service.ids().iter().map(|t| t.0).collect(),
            ticker: Arc::clone(&self.ticker),
            wanted: self.wanted_usage(),
        })
    }

    fn process_job(&self, settings: &Settings) -> ProcessJob {
        ProcessJob {
            watch: Arc::clone(&self.running.watch),
            agent_command: settings.agent_command.clone(),
            ports: self.running.ports_wanted(),
            service: self.service.clone(),
        }
    }

    /// What the Sessions left running (38.2).
    pub fn left_running(&self) -> &Running {
        &self.running
    }

    /// A terminal's number in the Session bar, kept after its tab closed.
    pub fn terminal_number(&self, id: TerminalId) -> Option<u32> {
        self.numbers
            .get(id)
            .or_else(|| self.running.closed_number(id))
    }

    /// `window` opened or closed the list of processes: ports are read only while it is open.
    pub fn want_ports(&mut self, window: WindowId, on: bool, cx: &mut Context<Self>) {
        if self.running.want_ports(window, on) && on {
            self.read_processes(cx);
        }
    }

    /// Reads the processes now, off the UI thread, without waiting for the next poll.
    fn read_processes(&mut self, cx: &mut Context<Self>) {
        let Some((_, settings)) = &self.context else {
            return;
        };
        let job = self.process_job(settings);
        cx.spawn(async move |this, cx| {
            let scan = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            let _ = this.update(cx, |a, acx| {
                if a.running.apply(scan) {
                    acx.notify();
                }
            });
        })
        .detach();
    }

    /// The user pressed **Stop** on an entry. Nothing else stops one.
    pub fn stop_process(&mut self, key: processes_panel::Key, cx: &mut Context<Self>) {
        let Some(left) = self.running.begin_stop(key) else {
            return;
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { processes::stop(&left).map_err(|e| e.to_string()) })
                .await;
            let stopped = result.is_ok();
            let Ok(()) = this.update(cx, |a, acx| {
                a.running.end_stop(key, result);
                a.read_processes(acx);
                acx.notify();
            }) else {
                return;
            };
            if stopped {
                cx.background_executor().timer(PULSE).await;
                let _ = this.update(cx, |a, acx| {
                    a.running.remove(key);
                    acx.notify();
                });
            }
        })
        .detach();
    }

    /// The usage lines on screen: the Ticket detail (and a Ticket's cards), and the open
    /// Session card with its Ticket.
    fn wanted_usage(&self) -> Vec<Subject> {
        let tickets = self.tickets_enabled();
        let mut wanted = Vec::new();
        if tickets
            && (!self.sidebar_hidden || self.cards_open)
            && let Some(id) = &self.detail_ticket
        {
            wanted.push(Subject::Ticket(id.clone()));
        }
        if self.cards_open
            && let Some((window, id)) = &self.usage_card
            && *window == self.cards_window
            && let Some(record) = self.sessions.iter().find(|r| r.id == *id)
        {
            wanted.push(Subject::Session(id.clone()));
            if let Some(ticket) = chips::shown_binding(&record.binding, tickets).id() {
                let ticket = Subject::Ticket(ticket.to_owned());
                if !wanted.contains(&ticket) {
                    wanted.push(ticket);
                }
            }
        }
        wanted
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

    /// At `changed |= !std::mem::replace(&mut self.polled, …`: The first poll fills the chips;
    /// nothing in it is news.
    ///
    /// At `let usage = UsageReport`: `now` moves on every poll; the rest is what changed.
    fn apply_poll(&mut self, result: Option<PollResult>, cx: &mut Context<Self>) {
        let Some(result) = result else { return };
        self.polled_at = Instant::now();
        let tickets = self.tickets_enabled();
        let cards = visible_cards(result.cards, tickets);
        let attention_before = self.attention.clone();
        let mut changed = cards != self.cards;
        self.cards = cards;
        if result.sessions != self.sessions {
            self.sessions = result.sessions;
            self.restore_changed(cx);
            cx.emit(AreaEvent::SessionsChanged);
        }
        if result.tickets_changed {
            cx.emit(AreaEvent::TicketsChanged);
        }
        changed |= !std::mem::replace(&mut self.polled, true);
        let usage = UsageReport {
            now: self.usage.now,
            ..result.usage.clone()
        };
        changed |= result.attention != self.attention || usage != self.usage;
        self.attention = result.attention;
        self.session_signals(&attention_before, cx);
        let cards = self.cards.clone();
        self.decision_signals(&cards, cx);
        self.check_idle(OffsetDateTime::now_utc(), cx);
        self.usage = result.usage;
        self.check_limit(cx);
        if result.totals != self.usage_totals {
            self.usage_totals = result.totals;
            cx.emit(AreaEvent::UsageRead);
            changed = true;
        }
        changed |= result.titles != self.titles;
        self.titles = result.titles;
        for (terminal, label) in result.labels {
            let id = TerminalId(terminal);
            if let Some(current) = self.session_labels.get_mut(&id)
                && *current != label
            {
                *current = label;
                changed = true;
            }
        }
        changed |= self.running.apply(result.processes) || self.running.ports_wanted();
        changed |= result.digests != self.digests;
        self.digests = result.digests;
        self.deliveries = result.deliveries;
        changed |= self.pump_deliveries(None);
        if changed {
            cx.notify();
        }
    }

    /// Sends accepted findings whose Session is ready for them (see [`deliver`]). `force` is a
    /// delivery the user asked to send now. True when something changed on screen.
    fn pump_deliveries(&mut self, force: Option<&str>) -> bool {
        self.pump_deliveries_at(force, OffsetDateTime::now_utc())
    }

    /// `--smoke` only: one whole poll now, then a delivery pass with the clock `ahead` of real
    /// time, so every timed delivery wait has run out without sleeping through it. False when the
    /// poll could not run (the index was busy).
    pub fn smoke_poll_ahead(
        &mut self,
        ahead: kiln_core::time::Duration,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(result) = self.poll_job().and_then(PollJob::run) else {
            return false;
        };
        self.apply_poll(Some(result), cx);
        if self.pump_deliveries_at(None, OffsetDateTime::now_utc() + ahead) {
            cx.notify();
        }
        true
    }

    /// [`Self::pump_deliveries`] with the time the delivery waits are measured against.
    fn pump_deliveries_at(&mut self, force: Option<&str>, now: OffsetDateTime) -> bool {
        if !self.deliveries.iter().any(Delivery::is_pending) && self.delivery_verdicts.is_empty() {
            return false;
        }
        let mut pump = std::mem::take(&mut self.delivery_pump);
        let report = pump.run(
            &deliver::Env {
                dirs: &self.dirs,
                sessions: &self.sessions,
                attention: &self.attention,
                own_pid: std::process::id(),
                now,
            },
            &self.service,
            force,
        );
        self.delivery_pump = pump;
        match report {
            Ok(r) => {
                if !r.sent.is_empty() {
                    let ids: Vec<&String> = r.sent.iter().flat_map(|s| &s.ids).collect();
                    let answers = self
                        .deliveries
                        .iter()
                        .filter(|d| d.answer && ids.contains(&&d.id))
                        .count();
                    self.notice = Some(sent_notice(answers, ids.len() - answers));
                    self.deliveries = DeliveryStore::for_dirs(&self.dirs)
                        .load()
                        .unwrap_or_default();
                }
                let changed = !r.sent.is_empty() || r.pending != self.delivery_verdicts;
                self.delivery_verdicts = r.pending;
                changed
            }
            Err(e) => {
                self.notice = Some(format!("Could not send to the agent: {e}"));
                true
            }
        }
    }

    /// Types `text` into the focused terminal of `window` without submitting it, when that
    /// terminal is a Claude Session's agent and the text cannot answer a prompt (see
    /// [`deliver::decide`]). Returns the terminal, or why nothing was typed.
    ///
    /// At `force: true`: Nothing is submitted, so a busy agent or a draft is no reason to hold
    /// back.
    ///
    /// At `terminal.paste(&deliver::clean(text, …`: A paste by the user: it counts as their draft,
    /// so no finding is sent on top of it.
    pub fn type_into_claude(
        &mut self,
        window: WindowId,
        text: &str,
    ) -> Result<TerminalId, &'static str> {
        let id = self
            .active_terminal(window)
            .ok_or("no terminal is focused")?;
        let own_pid = std::process::id();
        let session = self
            .sessions
            .iter()
            .filter(|s| s.terminal == Some(id.0) && s.pid.is_none_or(|p| p == own_pid))
            .filter(|s| s.state != SessionState::Ended)
            .max_by_key(|s| s.started_at)
            .ok_or("the focused terminal is not a Claude Session")?;
        let verdict = deliver::decide(&deliver::Facts {
            session: Some(session),
            attention: self.attention.get(&session.id),
            term: deliver::Terminals::facts(&self.service, id.0, &session.id),
            inputs: &[],
            own_pid,
            now: OffsetDateTime::now_utc(),
            last_sent: None,
            force: true,
        });
        if verdict != Verdict::Send {
            return Err(verdict.label());
        }
        let terminal = self.service.get(id).ok_or("the terminal is closed")?;
        terminal.paste(&deliver::clean(text, deliver::FINDING_CHARS).replace('\n', " "));
        Ok(id)
    }

    /// What the card of an accepted finding shows about its delivery.
    pub fn delivery_view(&self, card: &str) -> Option<crate::cards_model::DeliveryView> {
        let d = self.deliveries.iter().find(|d| d.id == card)?;
        Some(crate::cards_model::delivery_view(
            d,
            self.delivery_verdicts.get(card).copied(),
        ))
    }

    /// "Send now": tries the delivery at once, skipping the wait for an idle agent (never a
    /// permission prompt, a question, a shell or an ended Session).
    pub fn send_delivery_now(&mut self, card: &str, cx: &mut Context<Self>) {
        self.pump_deliveries(Some(card));
        let still = self.delivery_verdicts.get(card).copied();
        if let Some(v) = still
            && !self
                .deliveries
                .iter()
                .any(|d| d.id == card && !d.is_pending())
        {
            self.notice = Some(format!("Not sent: {}.", v.label()));
        }
        cx.notify();
    }

    /// Gives up on a pending delivery.
    pub fn cancel_delivery(&mut self, card: &str, cx: &mut Context<Self>) {
        match DeliveryStore::for_dirs(&self.dirs).cancel(card) {
            Ok(_) => {
                self.deliveries = DeliveryStore::for_dirs(&self.dirs)
                    .load()
                    .unwrap_or_default();
                self.delivery_verdicts.remove(card);
            }
            Err(e) => self.notice = Some(format!("Could not cancel the delivery: {e}")),
        }
        cx.notify();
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

    /// The Ticket sidebar is collapsed.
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

    /// Sessions at a permission prompt or a question, longest wait first.
    pub fn needs_you(&self) -> Vec<NeedsRow> {
        ticker_model::needs_you(&self.chips(), &self.attention)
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
        f(&TickerInput {
            chips: &chips,
            attention: &self.attention,
            cards: &self.cards,
            tickets: self.tickets_enabled(),
        })
    }

    /// The number and terminal of a Session of this process whose terminal is still open.
    ///
    /// At `let own = std::process::id();`: An ended Session without a process could name another
    /// run's terminal.
    pub fn session_terminal(&self, session: &str) -> Option<(u32, TerminalId)> {
        let s = self.sessions.iter().find(|s| s.id == session)?;
        let own = std::process::id();
        if s.pid.is_some_and(|p| p != own) || (s.pid.is_none() && s.state == SessionState::Ended) {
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

    /// What follows "Session " for `session`: its terminal's number, else its short ID.
    pub fn session_name(&self, session: &str) -> String {
        self.sessions
            .iter()
            .find(|s| s.id == session)
            .and_then(|s| self.numbers.get(TerminalId(s.terminal?)))
            .map_or_else(|| session.chars().take(8).collect(), |n| n.to_string())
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

    /// Writes `usage.json` when it has unsaved changes, and the running Sessions' usage
    /// records.
    fn save_usage(&self) {
        let mut ticker = lock(&self.ticker);
        ticker.save(&self.dirs);
        if let Some((ws, _)) = &self.context {
            ticker.records.record_running(
                ws,
                &self.dirs,
                &self.sessions,
                std::process::id(),
                OffsetDateTime::now_utc(),
            );
        }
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

    pub fn doc_view(&self, id: TerminalId) -> Option<&Entity<DocView>> {
        self.docs.get(&id)
    }

    pub fn diff_view(&self, id: TerminalId) -> Option<&Entity<DiffView>> {
        self.diffs.get(&id)
    }

    /// The active tab of the focused pane of the focused window.
    pub fn focused_tab(&self) -> Option<Tab> {
        let l = self.windows.layout(self.windows.focused())?;
        l.pane(l.focus())?.active_tab().cloned()
    }

    /// Shows one file's diff in a tab of the focused window, or selects the tab that already
    /// shows it.
    pub fn open_diff_tab(
        &mut self,
        target: DiffTarget,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let existing = self.windows.terminal_ids().into_iter().find(|id| {
            self.windows
                .tab(*id)
                .is_some_and(|t| t.spec.diff.as_ref() == Some(&target))
        });
        if let Some(id) = existing {
            self.activate(id, cx);
            return Some(id);
        }
        let window = self.windows.focused();
        self.open_tab(window, TabSpec::diff_tab(target), cx)
    }

    pub fn file_view(&self, id: TerminalId) -> Option<&Entity<FileView>> {
        self.files.get(&id)
    }

    /// Shows a text file in a File tab, or selects the tab that already shows it. It never
    /// covers a terminal: see [`Layout::open_beside`].
    ///
    /// At `.is_some_and(|f| path_inside(f, path) && …`: Inside each other: the same file, however
    /// it is spelled.
    pub fn open_file(&mut self, path: &Path, cx: &mut Context<Self>) -> Result<(), String> {
        let existing = self.windows.terminal_ids().into_iter().find(|id| {
            self.windows
                .tab(*id)
                .and_then(|t| t.spec.file.as_deref())
                .is_some_and(|f| path_inside(f, path) && path_inside(path, f))
        });
        if let Some(id) = existing {
            self.activate(id, cx);
            self.raise_window_of(id, cx);
            return Ok(());
        }
        if !path.is_file() {
            return Err(format!("{} no longer exists", path.display()));
        }
        let failed = || format!("could not open a tab for {}", path.display());
        let window = self.windows.focused();
        let spec = TabSpec::file_tab(path);
        let terminal = self.spawn_terminal(&spec, cx).ok_or_else(failed)?;
        if !self.open_beside(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return Err(failed());
        }
        self.after_change(cx);
        Ok(())
    }

    /// At `let share = l.maximised().and_then(|m|`: A maximised pane splits at the size it goes
    /// back to.
    fn open_beside(&mut self, window: WindowId, tab: Tab) -> bool {
        let width = self.windows.layout(window).and_then(|l| {
            let bounds = self.pane_bounds.borrow();
            let width = bounds.get(&(window, l.focus()))?.size.width.as_f32();
            let share = l.maximised().and_then(|m| {
                l.rects()
                    .into_iter()
                    .find(|(p, _)| *p == m)
                    .map(|(_, r)| r.w)
            });
            Some(width * share.unwrap_or(1.0))
        });
        self.windows.set_focused(window);
        self.windows
            .layout_mut(window)
            .is_some_and(|l| l.open_beside(tab, width))
    }

    /// Moves a viewer tab that a terminal covers (dragged or restored into its pane) to where a
    /// new one would open.
    ///
    /// At `self.windows.close_tab(id);`: The pane keeps its terminal, so neither it nor its window
    /// goes away.
    fn uncover(&mut self, id: TerminalId) {
        let Some(window) = self.windows.window_of(id) else {
            return;
        };
        let covered = self
            .windows
            .layout(window)
            .is_some_and(|l| l.is_behind_terminal(id));
        if let Some(tab) = self.windows.tab(id).filter(|_| covered).cloned() {
            self.windows.close_tab(id);
            self.open_beside(window, tab);
        }
    }

    /// [`open_file`](Self::open_file) at the line a path or link named; failures are shown in
    /// the notice line.
    pub fn open_at(&mut self, target: &OpenPath, cx: &mut Context<Self>) {
        if let Err(e) = self.open_file(&target.path, cx) {
            self.notice = Some(e);
            cx.notify();
            return;
        }
        let view = self.focused_tab().and_then(|t| self.files.get(&t.terminal));
        if let (Some(view), Some(line)) = (view.cloned(), target.line) {
            view.update(cx, |v, cx| v.goto(line, target.column.unwrap_or(1), cx));
        }
    }

    /// [`open_file`](Self::open_file) showing the source: a new tab starts in Raw, one that
    /// is open keeps its mode and cursor.
    pub fn open_source(&mut self, path: &Path, cx: &mut Context<Self>) {
        let open: Vec<TerminalId> = self.files.keys().copied().collect();
        if let Err(e) = self.open_file(path, cx) {
            self.notice = Some(e);
            cx.notify();
            return;
        }
        if let Some(tab) = self.focused_tab().map(|t| t.terminal)
            && !open.contains(&tab)
            && let Some(view) = self.files.get(&tab).cloned()
        {
            view.update(cx, |v, cx| v.set_formatted(false, cx));
        }
    }

    /// A clicked notification: its terminal, in front, or the main window for one without a
    /// terminal. Nothing when the terminal was closed meanwhile.
    ///
    /// At `if self.hidden`: A click on any notification brings a closed window back.
    fn open_clicked(&mut self, id: Option<TerminalId>, cx: &mut Context<Self>) {
        if self.hidden {
            cx.defer(|cx| crate::background::show(cx).detach());
        }
        let Some(id) = id else {
            self.raise_window(Some(MAIN_WINDOW), cx);
            return;
        };
        if let Some(window) = self.windows.window_of(id) {
            self.show_numbered(window, id, cx);
        }
    }

    pub(crate) fn attention(&self) -> &HashMap<String, SessionAttention> {
        &self.attention
    }

    pub(crate) fn clicked(&self) -> &flume::Sender<Option<TerminalId>> {
        &self.clicked
    }

    /// Brings the window holding `id` to the front.
    pub(crate) fn raise_window_of(&self, id: TerminalId, cx: &mut Context<Self>) {
        self.raise_window(self.windows.window_of(id), cx);
    }

    /// Brings the window `shown_in` to the front.
    ///
    /// At `let handle = handle.or_else(||`: The main window is the only one not held here.
    pub(crate) fn raise_window(&self, shown_in: Option<WindowId>, cx: &mut Context<Self>) {
        let handle = shown_in.and_then(|w| self.handles.get(&w).copied());
        let detached: Vec<AnyWindowHandle> = self.handles.values().copied().collect();
        cx.defer(move |cx| {
            let handle = handle.or_else(|| {
                (shown_in == Some(MAIN_WINDOW))
                    .then(|| cx.windows().into_iter().find(|w| !detached.contains(w)))
                    .flatten()
            });
            if let Some(handle) = handle {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            }
        });
    }

    /// Selects the tab `id` and asks what to do with its unsaved changes.
    fn ask_unsaved(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some(view) = self.files.get(&id).cloned() {
            self.activate(id, cx);
            self.raise_window_of(id, cx);
            view.update(cx, |v, cx| v.ask_close(cx));
        } else if let Some(view) = self.docs.get(&id).cloned() {
            self.activate(id, cx);
            self.raise_window_of(id, cx);
            view.update(cx, |v, cx| v.ask_close(cx));
        }
    }

    /// The app is quitting without having asked (the OS ended it): keeps a recovery copy of
    /// each unsaved edit. The edited files themselves are not written.
    fn keep_unsaved(&self, cx: &App) {
        for id in &self.unsaved {
            let file = self.files.get(id).and_then(|v| {
                let v = v.read(cx);
                Some((v.path(), v.unsaved_text(cx)?))
            });
            let unsaved = file.or_else(|| {
                let v = self.docs.get(id)?.read(cx);
                Some((v.path(), v.unsaved_text(cx)?))
            });
            if let Some((path, text)) = unsaved
                && let Err(e) = recovery::save(&self.dirs, path, &text)
            {
                eprintln!("kiln: could not keep the unsaved {}: {e}", path.display());
            }
        }
    }

    /// Tests only: the header poll has not seen the terminal's command yet.
    #[cfg(test)]
    pub(crate) fn forget_child(&mut self, id: TerminalId) {
        self.headers_epoch += 1;
        if let Some(header) = self.headers.get_mut(&id) {
            header.child = false;
        }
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

    /// Asks each unsaved tab what to do; false when there is none.
    pub(crate) fn ask_all_unsaved(&mut self, cx: &mut Context<Self>) -> bool {
        let unsaved: Vec<TerminalId> = self.unsaved.iter().copied().collect();
        for id in &unsaved {
            self.ask_unsaved(*id, cx);
        }
        !unsaved.is_empty()
    }

    /// Whether the app may quit. With unsaved File or document tabs it may not: each of them
    /// asks. Then, with work running, the main window asks. With shells to look at first it
    /// says no, and quits by itself when they have nothing running.
    pub fn confirm_quit(&mut self, cx: &mut Context<Self>) -> bool {
        !self.ask_all_unsaved(cx) && !self.ask_close_running(Target::Quit, cx)
    }

    fn ticket_path(&self, ws: &Workspace, id: &str) -> Result<PathBuf, String> {
        let direct = ws.tickets_dir().join(format!("{id}.md"));
        if direct.is_file() {
            return Ok(direct);
        }
        let mut index = Index::open(ws, &self.dirs).map_err(|e| e.to_string())?;
        index.sync().map_err(|e| e.to_string())?;
        Ok(index.resolve(id).map_err(|e| e.to_string())?.path)
    }

    /// Opens the Working Doc: markdown in a doc tab beside the terminals, HTML in the webview
    /// helper, a link in the system browser. With `create`, a missing doc is created first.
    pub fn open_working_doc(
        &mut self,
        window: WindowId,
        target: &DocTarget,
        create: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (ws, _) = self.context.clone().ok_or("no Workspace is open")?;
        let (title, doc) = match target {
            DocTarget::Ticket(id) => {
                let ticket =
                    Ticket::read(&self.ticket_path(&ws, id)?).map_err(|e| e.to_string())?;
                let found = workdoc::resolve_for_ticket(&ws, &ticket).filter(|d| match d {
                    WorkingDoc::File { path, .. } => path.is_file(),
                    WorkingDoc::Url(_) => true,
                });
                let doc = match found {
                    Some(d) => d,
                    None if create => {
                        workdoc::create_for_ticket(&ws, &ticket).map_err(|e| e.to_string())?
                    }
                    None => return Err(format!("{id} has no Working Doc yet")),
                };
                (format!("{id} doc"), doc)
            }
            DocTarget::External(id) => {
                let doc = match workdoc::resolve_for_external(&ws, id) {
                    Some(d) => d,
                    None if create => {
                        let title = workdoc::stub_title(&ws, id);
                        workdoc::create_for_external(&ws, id, title.as_deref())
                            .map_err(|e| e.to_string())?
                    }
                    None => return Err(format!("{id} has no Working Doc yet")),
                };
                (format!("{id} doc"), doc)
            }
        };
        match doc {
            WorkingDoc::Url(url) => {
                cx.open_url(&url);
                Ok(())
            }
            WorkingDoc::File {
                path,
                kind: DocKind::Html,
            } => crate::webview::open(&path),
            WorkingDoc::File { path, .. } => {
                self.open_doc_tab(window, &path, &title, cx);
                Ok(())
            }
        }
    }

    /// Opens the stub of an External ticket in the default editor, creating it first when it
    /// is missing.
    pub fn open_external_stub(&mut self, id: &str, url: &str) -> Result<(), String> {
        let (ws, _) = self.context.as_ref().ok_or("no Workspace is open")?;
        ensure_external_stub(ws, id, url).map_err(|e| e.to_string())?;
        let path = kiln_core::ticket::external_path(ws, id).map_err(|e| e.to_string())?;
        crate::sidebar::open_in_default_app(&path)
    }

    /// Shows a markdown file in a doc tab of `window`, or selects the tab that already shows it.
    ///
    /// At `self.held_tabs.retain(|t| t.doc.as_deref() != …`: Open again: from now on it is
    /// remembered as an open tab, and closing it forgets it.
    pub fn open_doc_tab(
        &mut self,
        window: WindowId,
        path: &Path,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let existing = self.windows.terminal_ids().into_iter().find(|id| {
            self.windows
                .tab(*id)
                .is_some_and(|t| t.spec.doc.as_deref() == Some(path))
        });
        if let Some(id) = existing {
            self.activate(id, cx);
            return Some(id);
        }
        self.held_tabs.retain(|t| t.doc.as_deref() != Some(path));
        let spec = TabSpec::document(path, title);
        self.open_tab(window, spec, cx)
    }

    pub fn cards_open(&self) -> bool {
        self.cards_open
    }

    /// The window whose card panel is open.
    pub fn cards_window(&self) -> WindowId {
        self.cards_window
    }

    /// Opens the card panel of `window`, closing any other window's.
    pub fn open_cards_in(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if !self.cards_open || self.cards_window != window {
            self.cards_open = true;
            self.cards_window = window;
            cx.notify();
        }
    }

    /// Opens (in the main window) or closes the card panel.
    pub fn set_cards_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.open_cards_in(MAIN_WINDOW, cx);
        } else if self.cards_open {
            self.cards_open = false;
            self.asked_session = None;
            cx.notify();
        }
    }

    /// The Ticket open in the sidebar's detail view.
    pub fn detail_ticket(&self) -> Option<&str> {
        self.detail_ticket.as_deref()
    }

    pub fn set_detail_ticket(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.detail_ticket != id {
            self.detail_ticket = id;
            cx.notify();
        }
    }

    /// Puts the open card `id` aside, or brings it back. Not an answer: it stays open.
    pub fn put_card_aside(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        let op = if on { "put aside" } else { "bring back" };
        let Some(turn) = self.card_writes.begin(id, op) else {
            return;
        };
        let write = turn.id;
        let (dirs, card) = (self.dirs.clone(), id.to_owned());
        let job = cx.background_spawn(turn.run(move || {
            CardStore::new(dirs.cards_file())
                .put_aside(&card, on)
                .map_err(|e| e.to_string())
        }));
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, cx| {
                a.card_writes.finish(write);
                match result {
                    Ok(done) => {
                        if let Some(c) = a.cards.iter_mut().find(|c| c.id == done.id) {
                            c.put_aside = done.put_aside;
                        }
                    }
                    Err(e) => a.notice = Some(format!("Could not put the card aside: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Carries out `option` of the open card `id` (off the UI thread: `attach` writes the
    /// Working Doc) and marks it resolved in the list. The receiver gets whether it resolved.
    pub fn resolve_card_option(
        &mut self,
        id: &str,
        option: &str,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<bool> {
        self.answer_card_option(id, option, None, cx)
    }

    /// [`Self::resolve_card_option`] with the user's note, or their own answer.
    ///
    /// At `a.pump_deliveries(None);`: One pass first, so the notice says what the card says.
    pub fn answer_card_option(
        &mut self,
        id: &str,
        option: &str,
        text: Option<String>,
        cx: &mut Context<Self>,
    ) -> flume::Receiver<bool> {
        let (tx, rx) = flume::bounded(1);
        let Some((ws, _)) = self.context.clone() else {
            return rx;
        };
        let Some(turn) = self.card_writes.begin(id, option) else {
            return rx;
        };
        let write = turn.id;
        let (dirs, card, key) = (self.dirs.clone(), id.to_owned(), option.to_owned());
        let job = cx.background_spawn(turn.run(move || {
            let done =
                answer_card(&ws, &dirs, &card, &key, text.as_deref()).map_err(|e| e.to_string())?;
            let deliveries = DeliveryStore::for_dirs(&dirs).load().unwrap_or_default();
            Ok::<_, String>((done, deliveries))
        }));
        let (id, option) = (id.to_owned(), option.to_owned());
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, cx| {
                a.card_writes.finish(write);
                let _ = tx.send(result.is_ok());
                match result {
                    Ok((done, deliveries)) => {
                        let accepted =
                            option == "accept" && kiln_core::review::cards::is_finding(&done);
                        if let Some(c) = a.cards.iter_mut().find(|c| c.id == id) {
                            c.resolved = done.resolved;
                        }
                        let answered = done.meta["type"] == DECISION_META;
                        a.deliveries = deliveries;
                        a.notice = if answered || accepted {
                            a.pump_deliveries(None);
                            let said = if answered { "Answered" } else { "Accepted" };
                            Some(resolved_notice(said, a.delivery_view(&id).as_ref()))
                        } else {
                            (option == "attach")
                                .then(|| "Result attached to the Working Doc.".to_owned())
                        };
                    }
                    Err(e) => a.notice = Some(format!("Could not resolve the card: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        rx
    }

    /// Whether a card is still being resolved.
    pub fn saving_cards(&self) -> bool {
        self.card_writes.busy()
    }

    /// "Open" on a card: the Session's tab when it runs here, else the Ticket's detail.
    pub fn open_card(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(card) = self.cards.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        if let Some(s) = &card.session
            && let Some(chip) = self.chips().into_iter().find(|c| c.session == s.as_str())
        {
            self.focus_chip(&chip, cx);
            return;
        }
        match &card.ticket {
            Some(t) => self.open_ticket(t, cx),
            None => {
                self.notice = Some("That card has no Ticket or running Session to open.".into())
            }
        }
        cx.notify();
    }

    /// The diff sidebar, with the terminal of the card's Session in front when it is open.
    pub fn show_card_diff(&mut self, id: &str, cx: &mut Context<Self>) {
        let session = self.cards.iter().find(|c| c.id == id);
        let session = session.and_then(|c| c.session.as_ref());
        let terminal = session.and_then(|s| self.session_terminal(s.as_str()));
        match terminal {
            Some((_, terminal)) => {
                self.activate(terminal, cx);
                cx.emit(AreaEvent::ShowDiff);
            }
            None => {
                self.notice =
                    Some("That card's Session is not open, so its diff is not shown.".into());
                cx.notify();
            }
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
    /// What the Catch-up brief reads from.
    pub fn brief_context(&self) -> Option<(Workspace, Settings, Dirs)> {
        let (ws, settings) = self.context.clone()?;
        Some((ws, settings, self.dirs.clone()))
    }

    pub fn set_context(&mut self, ws: Workspace, settings: Settings) {
        self.workspace_key = workspace_key_of(&ws);
        self.context = Some((ws, settings));
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Whether this tab has a Session browser with a page to show (or a panel to close).
    pub fn has_browser(&self, id: TerminalId) -> bool {
        self.browser_panels.contains_key(&id)
            || self
                .browsers
                .get(&id)
                .is_some_and(|l| l.content && l.alive())
    }

    /// Follows the pages of a tab's browser, for [`Self::has_browser`].
    ///
    /// At `let _ = this.update(cx, |a, cx|`: Connection lost: no button, but an open panel stays to
    /// say why.
    fn watch_pages(&self, id: TerminalId, endpoint: Endpoint, cx: &mut Context<Self>) -> Task<()> {
        let watch = PageWatch::connect(endpoint);
        cx.spawn(async move |this, cx| {
            let changes = watch.changes();
            while let Ok(content) = changes.recv_async().await {
                if this
                    .update(cx, |a, cx| a.set_browser_content(id, content, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |a, cx| {
                if let Some(link) = a.browsers.get_mut(&id) {
                    link.content = false;
                    cx.notify();
                }
            });
        })
    }

    /// The last page with content closing takes the open panel with the button.
    fn set_browser_content(&mut self, id: TerminalId, content: bool, cx: &mut Context<Self>) {
        let Some(link) = self.browsers.get_mut(&id) else {
            return;
        };
        link.content = content;
        if !content && self.browser_panels.contains_key(&id) {
            self.toggle_browser_panel(id, cx);
        }
        cx.notify();
    }

    /// Tests only: a tab's browser at `endpoint`, followed like a real one.
    #[cfg(test)]
    pub fn test_watch_browser(
        &mut self,
        id: TerminalId,
        endpoint: Endpoint,
        cx: &mut Context<Self>,
    ) {
        let watch = self.watch_pages(id, endpoint.clone(), cx);
        let link = BrowserLink {
            endpoint,
            browser: None,
            headed: false,
            content: false,
            _watch: Some(watch),
            _capture: None,
        };
        self.browsers.insert(id, link);
    }

    pub fn browser_panel(&self, id: TerminalId) -> Option<&Entity<BrowserPanel>> {
        self.browser_panels.get(&id)
    }

    /// Opens or closes the screencast panel beside a Session's terminal.
    pub fn toggle_browser_panel(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some(panel) = self.browser_panels.remove(&id) {
            panel.update(cx, BrowserPanel::stop);
            self.focus_active(cx);
        } else if let Some(link) = self.browsers.get(&id).filter(|l| l.alive()) {
            let (endpoint, headed) = (link.endpoint.clone(), link.headed);
            let panel = cx.new(|cx| BrowserPanel::new(endpoint, headed, cx));
            self.browser_panels.insert(id, panel);
        }
        cx.notify();
    }

    /// `--smoke` only: gives a tab a browser at `endpoint` (a fake one).
    ///
    /// At `content: true`: The fake serves one client, the panel: nothing watches its pages.
    pub fn smoke_link_browser(&mut self, id: TerminalId, endpoint: Endpoint) {
        let link = BrowserLink {
            endpoint,
            browser: None,
            headed: false,
            content: true,
            _watch: None,
            _capture: None,
        };
        self.browsers.insert(id, link);
    }

    /// How many page pictures were kept: a change means the cards read theirs again.
    pub fn page_shots_kept(&self) -> u64 {
        self.shots_kept
    }

    pub fn page_shot_kept(&mut self, cx: &mut Context<Self>) {
        self.shots_kept += 1;
        cx.notify();
    }

    fn stop_browser_of_ended(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if self
            .service
            .get(id)
            .is_some_and(|t| t.exit_status().is_some() || t.agent_phase() == AgentPhase::Exited)
        {
            self.browsers.remove(&id);
            if let Some(panel) = self.browser_panels.get(&id) {
                panel.update(cx, BrowserPanel::stop);
            }
        }
    }

    /// Pauses the screencasts of panels behind another tab or a maximised pane.
    fn sync_browser_panels(&mut self, cx: &mut Context<Self>) {
        for (id, panel) in &self.browser_panels {
            let visible = self
                .windows
                .window_of(*id)
                .and_then(|w| self.windows.layout(w))
                .is_some_and(|l| {
                    l.panes()
                        .iter()
                        .any(|p| l.shows(p.id) && p.active_tab().is_some_and(|t| t.terminal == *id))
                });
            panel.update(cx, |p, _| p.set_visible(visible));
        }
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

    pub fn default_spec(&self) -> TabSpec {
        let shell = new_shell();
        let title = std::path::Path::new(&shell.program)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("shell")
            .to_string();
        TabSpec {
            title,
            program: None,
            args: Vec::new(),
            cwd: Some(self.cwd.clone()),
            doc: None,
            diff: None,
            file: None,
        }
    }

    fn file_event(&mut self, id: TerminalId, ev: &FileEvent, cx: &mut Context<Self>) {
        match ev {
            FileEvent::DirtyChanged(dirty) => {
                if *dirty {
                    self.unsaved.insert(id);
                } else {
                    self.unsaved.remove(&id);
                }
                cx.notify();
            }
            FileEvent::Close => self.close_tab(id, cx),
            FileEvent::Open(target) => self.open_at(target, cx),
        }
    }

    fn spawn_terminal(&mut self, spec: &TabSpec, cx: &mut Context<Self>) -> Option<TerminalId> {
        if let Some(path) = &spec.doc {
            let id = TerminalId(DOC_TAB_BASE + self.next_doc);
            self.next_doc += 1;
            let view = cx.new(|cx| DocView::new(path, cx));
            cx.subscribe(&view, |this, _, ev: &OpenPath, cx| this.open_at(ev, cx))
                .detach();
            cx.subscribe(&view, |this, _, ev: &OpenSource, cx| {
                this.open_source(&ev.0, cx)
            })
            .detach();
            let sub = cx.subscribe(&view, move |this, _, ev: &FileEvent, cx| {
                this.file_event(id, ev, cx)
            });
            self.docs.insert(id, view);
            self.subs.insert(id, sub);
            return Some(id);
        }
        if let Some(target) = &spec.diff {
            let id = TerminalId(DOC_TAB_BASE + self.next_doc);
            self.next_doc += 1;
            let ws = self.context.as_ref().map(|(ws, _)| ws.clone());
            let (dirs, area) = (self.dirs.clone(), cx.entity().downgrade());
            let target = target.clone();
            self.diffs
                .insert(id, cx.new(|cx| DiffView::new(target, ws, dirs, area, cx)));
            return Some(id);
        }
        if let Some(path) = &spec.file {
            let id = TerminalId(DOC_TAB_BASE + self.next_doc);
            self.next_doc += 1;
            let dirs = self.dirs.clone();
            let view = cx.new(|cx| FileView::new(path, dirs, cx));
            let sub = cx.subscribe(&view, move |this, _, ev: &FileEvent, cx| {
                this.file_event(id, ev, cx)
            });
            self.files.insert(id, view);
            self.subs.insert(id, sub);
            return Some(id);
        }
        let sp = SpawnSpec {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: spec.cwd.clone().or_else(|| Some(self.cwd.clone())),
            env: Vec::new(),
            size: GridSize::DEFAULT,
        };
        match self.spawn_spec(sp, cx) {
            Ok(id) => Some(id),
            Err(e) => {
                self.notice = Some(format!("Could not start a terminal: {e}"));
                None
            }
        }
    }

    fn spawn_spec(
        &mut self,
        mut sp: SpawnSpec,
        cx: &mut Context<Self>,
    ) -> Result<TerminalId, String> {
        if let Some((_, settings)) = &self.context {
            sp.env
                .extend(settings.terminal_env(|k| std::env::var_os(k).is_some()));
        }
        #[cfg(test)]
        crate::e2e::neutral_spawn(&mut sp);
        let id = self.service.spawn(sp).map_err(|e| e.to_string())?;
        let handle = self.service.get(id).ok_or("terminal vanished")?;
        let view = self.terminal_view_of(handle, cx);
        let sub = cx.subscribe(&view, move |this, _, _: &TerminalChanged, cx| {
            this.terminal_signals(id, cx);
            this.stop_browser_of_ended(id, cx);
            cx.notify();
        });
        cx.subscribe(&view, |this, _, ev: &OpenPath, cx| this.open_at(ev, cx))
            .detach();
        self.views.insert(id, view);
        self.subs.insert(id, sub);
        self.numbers.assign(id);
        Ok(id)
    }

    /// A new view of a terminal, its notices shown in the notice line.
    fn terminal_view_of(
        &self,
        handle: TerminalHandle,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let pasted = self.dirs.pasted_dir();
        let view = cx.new(|cx| TerminalView::new(handle, pasted, cx));
        cx.subscribe(&view, |this, _, notice: &TerminalNotice, cx| {
            this.set_notice(notice.0.clone(), cx);
        })
        .detach();
        view
    }

    fn forget_terminal(&mut self, id: TerminalId) {
        self.session_labels.remove(&id);
        self.restore.agents.remove(&id);
        self.restore.background.remove(&id);
        self.notifications.forget(id);
        self.idle.forget(id);
        if let Some(number) = self.numbers.get(id) {
            self.running.terminal_closed(id, number);
        }
        self.numbers.remove(id);
        self.headers.remove(&id);
        self.docs.remove(&id);
        self.diffs.remove(&id);
        self.files.remove(&id);
        self.unsaved.remove(&id);
        self.views.remove(&id);
        self.subs.remove(&id);
        self.browsers.remove(&id);
        self.browser_panels.remove(&id);
        self.service.close(id);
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

    /// At `if active.is_some_and(|id| self.asked_about(id))`: The question about closing that
    /// terminal keeps the keyboard.
    pub(crate) fn focus_active(&mut self, cx: &mut Context<Self>) {
        let focused = self.windows.focused();
        let active = self.windows.layout(focused).and_then(|l| {
            l.pane(l.focus())
                .and_then(kiln_core::layout::Pane::active_tab)
                .map(|t| t.terminal)
        });
        if active.is_some_and(|id| self.asked_about(id)) {
            return;
        }
        if let Some(view) = active.and_then(|id| self.views.get(&id)) {
            view.update(cx, |v, cx| v.request_focus(cx));
        }
        if let Some(view) = active.and_then(|id| self.files.get(&id)) {
            view.update(cx, |v, cx| v.request_focus(cx));
        }
    }

    /// Opens an OS window for every detached window in the model that has none, and closes the
    /// OS windows of detached windows that left the model.
    ///
    /// At `self.set_window_active(id, false);`: A window torn down reports no loss of the keyboard.
    pub fn sync_windows(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let wanted = self.windows.ids();
        let gone: Vec<WindowId> = self
            .handles
            .keys()
            .filter(|id| !wanted.contains(id))
            .copied()
            .collect();
        for id in gone {
            if let Some(handle) = self.handles.remove(&id) {
                self.set_window_active(id, false);
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
            }
        }
        for id in wanted {
            if id == MAIN_WINDOW || self.handles.contains_key(&id) || !self.opening.insert(id) {
                continue;
            }
            let area = cx.entity();
            cx.defer(move |cx| open_detached_window(area, id, cx));
        }
    }

    /// At `if self.hidden`: Kiln's windows closed while this one was on its way.
    fn window_opened(
        &mut self,
        id: WindowId,
        handle: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        self.opening.remove(&id);
        let Some(h) = handle else { return };
        if self.hidden {
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            });
        } else {
            self.handles.insert(id, h);
        }
    }

    pub(crate) fn hidden(&self) -> bool {
        self.hidden
    }

    /// Closes the detached windows and forgets what only a window has. Layouts, terminals and
    /// the polls stay.
    ///
    /// At `a.set_window_active(id, false);`: A window torn down reports no loss of the keyboard.
    pub(crate) fn enter_background(&mut self, cx: &mut Context<Self>) {
        self.hidden = true;
        self.closing = None;
        self.checking.clear();
        self.drop_preview = None;
        self.detail_ticket = None;
        self.notifications.no_window_active();
        self.recent.clear();
        self.pane_bounds.borrow_mut().clear();
        for (id, handle) in std::mem::take(&mut self.handles) {
            let area = cx.entity();
            cx.defer(move |cx| {
                let bounds = handle.update(cx, |_, window, _| {
                    let bounds = window.window_bounds();
                    window.remove_window();
                    bounds
                });
                area.update(cx, |a, _| {
                    a.set_window_active(id, false);
                    if let Ok(bounds) = bounds {
                        a.kept_bounds.insert(id, bounds);
                    }
                });
            });
        }
    }

    /// The main window is back: so are the detached ones.
    pub(crate) fn leave_background(&mut self, cx: &mut Context<Self>) {
        self.hidden = false;
        self.after_change(cx);
    }

    /// A detached window's OS window is closing (title-bar X): its tabs re-dock into the main
    /// window. Terminals are never killed.
    pub fn window_closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        self.handles.remove(&id);
        self.set_window_active(id, false);
        self.recent.retain(|w| *w != id);
        self.pane_bounds.borrow_mut().retain(|k, _| k.0 != id);
        let moved = self.windows.close_window(id);
        if !moved.is_empty() {
            self.notice = Some(format!(
                "Re-docked {} tab(s) into the main window",
                moved.len()
            ));
        }
        self.after_change(cx);
    }

    pub fn window_activated(&mut self, id: WindowId) {
        self.windows.set_focused(id);
        self.recent.retain(|w| *w != id);
        self.recent.insert(0, id);
    }

    pub fn pane_bounds(&self) -> PaneBounds {
        Rc::clone(&self.pane_bounds)
    }

    pub fn drop_preview(&self) -> Option<DropTarget> {
        self.drop_preview
    }

    pub fn set_drop_preview(&mut self, target: Option<DropTarget>, cx: &mut Context<Self>) {
        if self.drop_preview != target {
            self.drop_preview = target;
            cx.notify();
        }
    }

    /// The drop target under `at` of window `window`.
    ///
    /// At `let zone = if p.tabs.is_empty()`: An empty pane has nothing to split off.
    pub fn target_in(&self, window: WindowId, at: Point<Pixels>) -> Option<DropTarget> {
        let layout = self.windows.layout(window)?;
        let bounds = self.pane_bounds.borrow();
        layout.panes().into_iter().find_map(|p| {
            let b = bounds
                .get(&(window, p.id))
                .filter(|b| layout.shows(p.id) && b.contains(&at))?;
            let zone = if p.tabs.is_empty() {
                DropZone::Center
            } else {
                DropZone::at(
                    (at.x - b.origin.x).as_f32(),
                    (at.y - b.origin.y).as_f32(),
                    b.size.width.as_f32(),
                    b.size.height.as_f32(),
                    0.0,
                )
            };
            Some((window, p.id, zone))
        })
    }

    /// The other Kiln window under the pointer of a drag that left its own window, and the
    /// pointer in that window's coordinates.
    ///
    /// At `let handle = …`: The main window's handle is the one not held here.
    fn window_under(
        &self,
        source: DragSource,
        cx: &mut Context<Self>,
    ) -> Option<(WindowId, Point<Pixels>)> {
        let screen = source.screen?;
        let detached: Vec<AnyWindowHandle> = self.handles.values().copied().collect();
        let mut order = self.recent.clone();
        order.extend(self.windows.ids());
        let stack = cx.window_stack().unwrap_or_default();
        let mut rects: Vec<(WindowId, Rect, AnyWindowHandle, f32)> = Vec::new();
        for id in order {
            if id == source.window || rects.iter().any(|r| r.0 == id) {
                continue;
            }
            let handle = self.handles.get(&id).copied().or_else(|| {
                (id == MAIN_WINDOW)
                    .then(|| cx.windows().into_iter().find(|w| !detached.contains(w)))
                    .flatten()
            });
            let Some(handle) = handle else { continue };
            if let Ok((r, k)) = handle.update(cx, |_, w, _| (screen_rect(w), screen_scale(w))) {
                rects.push((id, r, handle, k));
            }
        }
        rects.sort_by_key(|r| stack.iter().position(|h| *h == r.2).unwrap_or(usize::MAX));
        let list: Vec<_> = rects.iter().map(|r| (r.0, r.1)).collect();
        let (id, x, y) = window_at(&list, screen.x, screen.y)?;
        let k = rects.iter().find(|r| r.0 == id)?.3;
        Some((id, point(px(x / k), px(y / k))))
    }

    /// The preview of a drag outside its own window.
    pub fn preview_outside(&mut self, source: DragSource, cx: &mut Context<Self>) {
        let target = self
            .window_under(source, cx)
            .and_then(|(w, at)| self.target_in(w, at));
        self.set_drop_preview(target, cx);
    }

    /// A tab was dropped on a pane (view move only).
    pub fn drop_tab(
        &mut self,
        terminal: TerminalId,
        target: DropTarget,
        before: Option<TerminalId>,
        cx: &mut Context<Self>,
    ) {
        self.drop_preview = None;
        let (window, pane, zone) = target;
        if self.windows.drop_tab(terminal, window, pane, zone, before) {
            self.after_change(cx);
        }
        cx.notify();
    }

    /// A dragged tab was released outside its window: it goes to the Kiln window under the
    /// pointer, else into a new window there.
    pub fn drag_out(
        &mut self,
        terminal: TerminalId,
        source: DragSource,
        cx: &mut Context<Self>,
    ) -> Option<WindowId> {
        self.drop_preview = None;
        if let Some((window, at)) = self.window_under(source, cx) {
            match self.target_in(window, at) {
                Some(target) => self.drop_tab(terminal, target, None, cx),
                None => self.move_to_window(terminal, window, cx),
            }
            self.raise_window_of(terminal, cx);
            return Some(window);
        }
        let Some(id) = self.windows.detach(terminal) else {
            return self.move_lone_window(terminal, source.screen?, cx);
        };
        if let Some(screen) = source.screen {
            self.open_at.insert(id, (screen, None));
        }
        self.after_change(cx);
        Some(id)
    }

    /// A tab alone in its detached window, let go on the desktop: the window goes there. GPUI
    /// cannot move a window, so it is closed and opened again at that place, same size.
    fn move_lone_window(
        &mut self,
        terminal: TerminalId,
        to: Point<f32>,
        cx: &mut Context<Self>,
    ) -> Option<WindowId> {
        let id = self
            .windows
            .window_of(terminal)
            .filter(|w| *w != MAIN_WINDOW)?;
        let handle = self.handles.remove(&id)?;
        let dims = handle.update(cx, |_, w, _| w.viewport_size()).ok();
        self.open_at.insert(id, (to, dims));
        self.set_window_active(id, false);
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        self.after_change(cx);
        Some(id)
    }

    pub fn new_tab(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let spec = self.default_spec();
        self.open_tab(window, spec, cx);
    }

    pub fn numbers(&self) -> &Numbers {
        &self.numbers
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

    /// Sessions being started right now.
    pub fn starting(&self) -> usize {
        self.starting
    }

    /// Starts a Session from the bar in `window`: in `folder`, else in the focused terminal's
    /// current folder, else in the Workspace root. Finding that folder reads the process list,
    /// off the UI thread.
    ///
    /// At `if launch == Launch::Claude && …`: A second click while the first is still starting is
    /// the same request.
    pub fn start(
        &mut self,
        window: WindowId,
        launch: Launch,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if launch == Launch::Claude && std::mem::replace(&mut self.claude_starting, true) {
            return;
        }
        self.starting += 1;
        cx.notify();
        let run = move |a: &mut Self, folder: PathBuf, acx: &mut Context<Self>| {
            a.starting -= 1;
            match launch {
                Launch::Shell => {
                    let spec = TabSpec {
                        cwd: Some(folder),
                        ..a.default_spec()
                    };
                    a.open_tab(window, spec, acx);
                }
                Launch::Claude => {
                    let result = a.context.clone().ok_or("no Workspace is open".to_owned());
                    let result = result.and_then(|(_, settings)| {
                        let shell = Some(new_shell());
                        let binding = Binding::Scratch;
                        a.launch_session(window, &settings, binding, folder, shell, acx)
                    });
                    if let Err(e) = result {
                        a.claude_starting = false;
                        a.set_notice(format!("Could not start Claude: {e}"), acx);
                    }
                }
            }
            acx.notify();
        };
        match folder {
            Some(folder) => run(self, folder, cx),
            None => self.in_current_folder(window, cx, run),
        }
    }

    /// A number of the bar was clicked: focuses its terminal where it is shown, else brings it
    /// into the current pane of `window`.
    ///
    /// At `let viewer = self.windows.tab(id).is_some_and(|t| …`: A viewer tab stays out of the
    /// terminals' pane; `activate` shows it.
    ///
    /// At `self.raise_window_of(id, cx);`: The terminal may be in another OS window.
    pub fn show_numbered(&mut self, window: WindowId, id: TerminalId, cx: &mut Context<Self>) {
        let Some((at, pane)) = self.windows.pane_of(id) else {
            return;
        };
        let shown = self
            .windows
            .layout(at)
            .and_then(|l| l.pane(pane))
            .and_then(kiln_core::layout::Pane::active_tab)
            .is_some_and(|t| t.terminal == id);
        let viewer = self.windows.tab(id).is_some_and(|t| t.spec.is_viewer());
        if !shown && !viewer {
            if at == window {
                if let Some(l) = self.windows.layout_mut(window) {
                    l.move_tab(id, l.focus());
                }
            } else {
                self.windows.move_to_window(id, window);
            }
        }
        self.activate(id, cx);
        self.raise_window_of(id, cx);
    }

    /// The Settings the app runs with, once a Workspace is open.
    pub fn settings(&self) -> Option<Settings> {
        self.context.as_ref().map(|(_, s)| s.clone())
    }

    /// Shows a terminal the core started in the background (a review's reviewer) as a tab of the
    /// focused window, or selects its tab. False when the terminal is gone.
    pub fn show_terminal(
        &mut self,
        terminal: TerminalId,
        title: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(handle) = self.service.get(terminal) else {
            return false;
        };
        if self.views.contains_key(&terminal) {
            self.activate(terminal, cx);
            return true;
        }
        let view = self.terminal_view_of(handle, cx);
        let sub = cx.subscribe(&view, move |this, _, _: &TerminalChanged, cx| {
            this.terminal_signals(terminal, cx);
            cx.notify();
        });
        self.views.insert(terminal, view);
        self.subs.insert(terminal, sub);
        let spec = TabSpec {
            title: title.to_owned(),
            program: None,
            args: Vec::new(),
            cwd: None,
            doc: None,
            diff: None,
            file: None,
        };
        self.numbers.assign(terminal);
        self.restore.background.insert(terminal);
        let window = self.windows.focused();
        if !self.windows.add_tab(window, Tab { terminal, spec }) {
            self.numbers.remove(terminal);
            self.views.remove(&terminal);
            self.subs.remove(&terminal);
            return false;
        }
        self.windows.set_focused(window);
        self.after_change(cx);
        true
    }

    /// `window`, else the main window: one that closed while a Session was starting must not
    /// cost the Session.
    fn open_window_or_main(&self, window: WindowId) -> WindowId {
        if self.windows.contains(window) {
            window
        } else {
            MAIN_WINDOW
        }
    }

    /// Starts a terminal from `spec` as a new tab in `window`'s focused pane.
    pub fn open_tab(
        &mut self,
        window: WindowId,
        spec: TabSpec,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let window = self.open_window_or_main(window);
        let terminal = self.spawn_terminal(&spec, cx)?;
        if !self.windows.add_tab(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return None;
        }
        self.windows.set_focused(window);
        self.after_change(cx);
        Some(terminal)
    }

    /// Starts a Session with the app's Settings: the agent command in a new tab of `window`.
    ///
    /// At `let (cwd, shell) = (self.cwd.clone(), …`: Typed into a shell, as from the bar: the
    /// terminal is still usable when Claude exits.
    pub fn start_session(
        &mut self,
        window: WindowId,
        binding: Binding,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        if let Some((_, id)) = self.starting_for.iter().find(|(b, _)| *b == binding) {
            return Ok(id.clone());
        }
        let (_, settings) = self.context.clone().ok_or("no Workspace is open")?;
        let (cwd, shell) = (self.cwd.clone(), Some(new_shell()));
        let id = self.launch_session(window, &settings, binding.clone(), cwd, shell, cx)?;
        self.starting_for.push((binding, id.clone()));
        Ok(id)
    }

    /// Like [`TerminalArea::start_session`] with explicit Settings (`--smoke` swaps the agent).
    /// The ID is returned at once; the slow part (the start snapshot, `git`) runs off the UI
    /// thread and the tab opens when it is done, before the agent exists. Failures show as a
    /// notice.
    pub fn start_session_with(
        &mut self,
        window: WindowId,
        settings: &Settings,
        binding: Binding,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        self.launch_session(window, settings, binding, self.cwd.clone(), None, cx)
    }

    /// Starts a Session in `cwd`; with a `shell`, the agent command is typed into it.
    fn launch_session(
        &mut self,
        window: WindowId,
        settings: &Settings,
        binding: Binding,
        cwd: PathBuf,
        shell: Option<ShellSpec>,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        let (ws, _) = self.context.clone().ok_or("no Workspace is open")?;
        let hook = default_hook_path().map_err(|e| e.to_string())?;
        let id = SessionId::generate();
        let (dirs, settings) = (self.dirs.clone(), settings.clone());
        let session_id = id.clone();
        let from_bar = shell.is_some() && binding == Binding::Scratch;
        let started = id.clone();
        self.starting += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let opts = StartOptions {
                        id: Some(session_id),
                        shell,
                        ..StartOptions::default()
                    };
                    prepare_session_opts(&ws, &dirs, &settings, &hook, binding, &cwd, &opts)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |a, acx| {
                a.starting -= 1;
                a.starting_for.retain(|(_, id)| *id != started);
                if from_bar {
                    a.claude_starting = false;
                }
                acx.notify();
                let result = prepared.and_then(|p| {
                    a.open_session_tab(window, &p, acx)
                        .inspect_err(|e| p.failed(e))
                        .map(|_| {
                            if let Some(e) = &p.browser_error {
                                a.set_notice(format!("Session started without {e}"), acx);
                            } else if p.browser.as_ref().is_some_and(|b| b.headed()) {
                                a.set_notice(
                                    "No headless browser; this Session's has a window".into(),
                                    acx,
                                );
                            }
                        })
                });
                if let Err(e) = result {
                    a.set_notice(format!("Could not start a Session: {e}"), acx);
                }
            });
        })
        .detach();
        Ok(id)
    }

    fn open_session_tab(
        &mut self,
        window: WindowId,
        prepared: &PreparedSession,
        cx: &mut Context<Self>,
    ) -> Result<TerminalId, String> {
        let window = self.open_window_or_main(window);
        let (terminal, spec) = self.spawn_session(prepared, cx)?;
        if !self.windows.add_tab(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return Err("could not add the tab".into());
        }
        self.windows.set_focused(window);
        self.after_change(cx);
        Ok(terminal)
    }

    /// The terminal of a Session, not yet in any window.
    fn spawn_session(
        &mut self,
        prepared: &PreparedSession,
        cx: &mut Context<Self>,
    ) -> Result<(TerminalId, TabSpec), String> {
        let terminal = self.spawn_spec(prepared.spawn.clone(), cx)?;
        let spec = TabSpec {
            title: prepared.title.clone(),
            program: None,
            args: Vec::new(),
            cwd: prepared.spawn.cwd.clone(),
            doc: None,
            diff: None,
            file: None,
        };
        self.session_labels.insert(terminal, prepared.title.clone());
        self.restore.agents.insert(
            terminal,
            (prepared.id.to_string(), prepared.binding.clone()),
        );
        if let Some(handle) = self.service.get(terminal) {
            prepared.attached(&handle);
        }
        if let Some(browser) = &prepared.browser {
            let watch = self.watch_pages(terminal, browser.cdp_endpoint(), cx);
            let capture = self.context.as_ref().map(|(_, s)| {
                let (session, days) = (prepared.id.to_string(), s.snapshot_prune_days());
                let end = browser.cdp_endpoint();
                crate::page_shots_view::capture(end, &self.dirs, &session, days, cx)
            });
            let link = BrowserLink {
                endpoint: browser.cdp_endpoint(),
                browser: Some(Arc::downgrade(browser)),
                headed: browser.headed(),
                content: false,
                _watch: Some(watch),
                _capture: capture,
            };
            self.browsers.insert(terminal, link);
        }
        Ok((terminal, spec))
    }

    /// Splits the focused pane with a new shell, started like any other: in the focused
    /// terminal's folder.
    ///
    /// At `if layout.terminal_ids().is_empty()`: Nothing to split yet: the new shell fills the
    /// empty pane.
    ///
    /// At `let pane = if l.pane(pane).is_some()`: The pane may have closed while the folder was
    /// looked up.
    pub fn split(&mut self, window: WindowId, axis: Axis, cx: &mut Context<Self>) {
        let Some(layout) = self.windows.layout(window) else {
            return;
        };
        if layout.terminal_ids().is_empty() {
            return self.new_tab(window, cx);
        }
        let pane = layout.focus();
        self.in_current_folder(window, cx, move |a, folder, cx| {
            let spec = TabSpec {
                cwd: Some(folder),
                ..a.default_spec()
            };
            let Some(terminal) = a.spawn_terminal(&spec, cx) else {
                return;
            };
            let tab = Tab { terminal, spec };
            let split = a.windows.layout_mut(window).and_then(|l| {
                let pane = if l.pane(pane).is_some() {
                    pane
                } else {
                    l.focus()
                };
                l.split(pane, axis, tab)
            });
            if split.is_none() {
                a.forget_terminal(terminal);
            }
            a.windows.set_focused(window);
            a.after_change(cx);
        });
    }

    /// Runs `then` with the folder a new terminal of `window` starts in: the focused terminal's
    /// current folder, else the Workspace root. Finding it reads the process list, off the UI
    /// thread.
    fn in_current_folder(
        &mut self,
        window: WindowId,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        let focused = self
            .active_terminal(window)
            .and_then(|t| self.service.get(t));
        let root = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let folder = cx
                .background_executor()
                .spawn(async move { start_folder(focused.and_then(|t| t.current_folder()), &root) })
                .await;
            let _ = this.update(cx, |a, acx| then(a, folder, acx));
        })
        .detach();
    }

    /// Closes a tab; a File tab with unsaved changes, and a terminal that still works, ask
    /// first.
    pub fn close_tab(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if self.unsaved.contains(&id) {
            self.ask_unsaved(id, cx);
            return;
        }
        if !self.ask_close_running(Target::Tab(id), cx) {
            self.close_tab_now(id, cx);
        }
    }

    pub(crate) fn close_tab_now(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if self.windows.close_tab(id) {
            self.forget_terminal(id);
            self.after_change(cx);
        }
    }

    /// The terminal or document tab shown in the focused pane of `window`.
    pub fn active_terminal(&self, window: WindowId) -> Option<TerminalId> {
        let l = self.windows.layout(window)?;
        l.pane(l.focus())
            .and_then(kiln_core::layout::Pane::active_tab)
            .map(|t| t.terminal)
    }

    pub fn close_active_tab(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if let Some(id) = self.active_terminal(window) {
            self.close_tab(id, cx);
        }
    }

    pub fn close_pane(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let Some(pane) = self.windows.layout(window).map(Layout::focus) else {
            return;
        };
        if !self.ask_unsaved_in(window, pane, cx)
            && !self.ask_close_running(Target::Pane(window, pane), cx)
        {
            self.close_pane_now(window, pane, cx);
        }
    }

    /// Asks about the first unsaved tab of `pane`; false when it has none.
    pub(crate) fn ask_unsaved_in(
        &mut self,
        window: WindowId,
        pane: PaneId,
        cx: &mut Context<Self>,
    ) -> bool {
        let unsaved = self.windows.layout(window).and_then(|l| {
            l.pane(pane)?
                .tabs
                .iter()
                .map(|t| t.terminal)
                .find(|t| self.unsaved.contains(t))
        });
        if let Some(id) = unsaved {
            self.ask_unsaved(id, cx);
        }
        unsaved.is_some()
    }

    pub(crate) fn close_pane_now(
        &mut self,
        window: WindowId,
        pane: PaneId,
        cx: &mut Context<Self>,
    ) {
        for id in self.windows.close_pane(window, pane) {
            self.forget_terminal(id);
        }
        self.after_change(cx);
    }

    /// Closes every terminal and detached window; leaves one empty main pane.
    pub fn close_all(&mut self, cx: &mut Context<Self>) {
        for id in self.windows.clear() {
            self.forget_terminal(id);
        }
        self.after_change(cx);
    }

    /// At `self.sync_browser_panels(cx);`: Moving to a hidden pane ended a maximise.
    pub fn move_focus(&mut self, window: WindowId, dir: Direction, cx: &mut Context<Self>) {
        self.windows.set_focused(window);
        if self
            .windows
            .layout_mut(window)
            .is_some_and(|l| l.move_focus(dir))
        {
            self.sync_browser_panels(cx);
            self.focus_active(cx);
            cx.notify();
        }
    }

    /// Fills `window`'s terminal area with its focused pane, or brings the split back.
    pub fn toggle_maximised(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.windows.set_focused(window);
        if self
            .windows
            .layout_mut(window)
            .is_some_and(Layout::toggle_maximised)
        {
            self.after_change(cx);
        }
    }

    pub fn cycle_tab(&mut self, window: WindowId, delta: i32, cx: &mut Context<Self>) {
        if let Some(l) = self.windows.layout_mut(window) {
            l.cycle_tab(delta);
        }
        self.windows.set_focused(window);
        self.after_change(cx);
    }

    /// Selects a tab and focuses its pane and window. A File, diff or document tab that a
    /// terminal covers moves beside it first.
    pub fn activate(&mut self, terminal: TerminalId, cx: &mut Context<Self>) {
        self.uncover(terminal);
        if let Some(w) = self.windows.window_of(terminal) {
            if let Some(l) = self.windows.layout_mut(w) {
                l.activate(terminal);
            }
            self.windows.set_focused(w);
            self.after_change(cx);
        }
    }

    pub fn focus_pane(&mut self, window: WindowId, pane: PaneId, cx: &mut Context<Self>) {
        let changed = self
            .windows
            .layout_mut(window)
            .is_some_and(|l| l.focus() != pane && l.set_focus(pane));
        let moved = self.windows.focused() != window;
        self.windows.set_focused(window);
        if changed || moved {
            cx.notify();
        }
    }

    pub fn set_ratio(
        &mut self,
        window: WindowId,
        path: &[bool],
        ratio: f32,
        cx: &mut Context<Self>,
    ) {
        if let Some(l) = self.windows.layout_mut(window) {
            l.set_ratio(path, ratio);
        }
        self.restore_changed(cx);
        cx.notify();
    }

    /// Moves a tab into a new window.
    pub fn detach(&mut self, terminal: TerminalId, cx: &mut Context<Self>) -> Option<WindowId> {
        let id = self.windows.detach(terminal);
        if id.is_none() {
            self.notice = Some("That tab is already alone in its window".to_string());
        }
        self.after_change(cx);
        id
    }

    pub fn detach_active(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if let Some(t) = self.active_terminal(window) {
            self.detach(t, cx);
        }
    }

    /// Moves a tab to another window (view move only).
    pub fn move_to_window(&mut self, terminal: TerminalId, to: WindowId, cx: &mut Context<Self>) {
        self.windows.move_to_window(terminal, to);
        self.after_change(cx);
    }

    pub fn redock(&mut self, terminal: TerminalId, cx: &mut Context<Self>) {
        self.windows.redock(terminal);
        self.after_change(cx);
    }

    pub fn redock_active(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if let Some(t) = self.active_terminal(window) {
            self.redock(t, cx);
        }
    }
}

/// At `if let Some((at, _)) = place`: A dragged-out tab opens where it was let go, its tab bar near
/// the pointer.
///
/// At `window.on_window_should_close(cx, move |_, cx|`: The title-bar X re-docks the tabs into the
/// main window instead of closing them.
///
/// At `a.sync_windows(cx);`: The model may have changed while the window opened (re-docked in the
/// meantime).
fn open_detached_window(area: Entity<TerminalArea>, id: WindowId, cx: &mut App) {
    if area.read(cx).hidden || !area.read(cx).windows.contains(id) {
        area.update(cx, |a, cx| a.window_opened(id, None, cx));
        return;
    }
    let place = area.update(cx, |a, _| a.open_at.remove(&id));
    let dims = place
        .and_then(|(_, dims)| dims)
        .unwrap_or_else(|| size(px(DETACHED_SIZE.0), px(DETACHED_SIZE.1)));
    let mut bounds = Bounds::centered(None, dims, cx);
    if let Some((at, _)) = place {
        let k = cx
            .windows()
            .first()
            .and_then(|w| w.update(cx, |_, w, _| screen_scale(w)).ok())
            .unwrap_or(1.0);
        bounds.origin = point(px(at.x / k - 60.0), px(at.y / k - 20.0));
    }
    let kept = area.update(cx, |a, _| a.kept_bounds.remove(&id));
    let title = format!("Kiln - {}", TerminalArea::window_label(id));
    let hub = area.clone();
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(kept.unwrap_or(WindowBounds::Windowed(bounds))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title.clone().into()),
                ..TitleBar::title_bar_options()
            }),
            app_owns_titlebar_drag: true,
            app_id: Some(crate::ui::APP_ID.to_owned()),
            icon: crate::ui::window_icon(),
            ..Default::default()
        },
        move |window, cx| {
            let hub2 = hub.clone();
            window.on_window_should_close(cx, move |_, cx| {
                hub2.update(cx, |a, cx| a.window_closed(id, cx));
                true
            });
            let view = cx.new(|cx| TerminalWindow::new(hub.clone(), id, window, cx));
            let frame = cx.new(|_| {
                Frame::new(view, title, move |window, cx| {
                    hub.update(cx, |a, cx| a.window_closed(id, cx));
                    window.remove_window();
                })
            });
            cx.new(|cx| Root::new(frame, window, cx))
        },
    );
    cx.spawn(async move |cx| {
        let handle = opened.await.ok().map(AnyWindowHandle::from);
        area.update(cx, |a, cx| {
            a.window_opened(id, handle, cx);
            a.sync_windows(cx);
        });
    })
    .detach();
}

/// The notice after an answer or an accepted finding, in the words of the card's delivery line.
fn resolved_notice(said: &str, delivery: Option<&crate::cards_model::DeliveryView>) -> String {
    match delivery {
        Some(d) => format!("{said}. {}.", d.label),
        None => format!("{said}."),
    }
}

/// The notice after a paste: what went to the agents.
fn sent_notice(answers: usize, findings: usize) -> String {
    let count = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("1 {what}")),
        n => Some(format!("{n} {what}s")),
    };
    let parts: Vec<String> = [
        count(answers, "answer"),
        count(findings, "accepted finding"),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!("Sent {} to the agent.", parts.join(" and "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_parses_and_has_no_duplicates() {
        for pick in [|r: &KeyRow| r.other, |r: &KeyRow| r.mac] {
            let mut seen = std::collections::HashSet::new();
            for row in KEYMAP {
                let keys = pick(row);
                assert!(
                    gpui::Keystroke::parse(keys).is_ok(),
                    "{}: bad keystroke {keys}",
                    row.action
                );
                assert!(
                    seen.insert(keys),
                    "{}: duplicate binding {keys}",
                    row.action
                );
            }
        }
    }

    #[test]
    fn path_inside_compares_whole_components() {
        let root = Path::new("/ws/notes");
        assert!(path_inside(Path::new("/ws/notes/a.md"), root));
        assert!(path_inside(Path::new("/ws/notes"), root));
        assert!(!path_inside(Path::new("/ws/notes2/a.md"), root));
        assert!(!path_inside(Path::new("/ws"), root));
        assert!(path_inside(Path::new(r"/ws\notes\sub\a.md"), root));
    }

    #[test]
    fn plain_ctrl_is_left_to_the_shell() {
        for row in KEYMAP {
            let k = row.other;
            assert!(
                !k.starts_with("ctrl-")
                    || k.starts_with("ctrl-shift-")
                    || k.starts_with("ctrl-page"),
                "{k} would steal a shell key"
            );
        }
    }
}
