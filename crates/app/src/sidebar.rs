//! The ticket sidebar (6.1): a light list of Tickets (Todo, In Progress, Done), a
//! quick-create line and a detail view with short comments. Data comes from the SQLite index
//! (loaded off the UI thread) and is refreshed when the `tickets/` watcher, a poll of Session
//! events or one of our own writes says something changed. All writes go through `kiln-core`.
//! The grouping logic lives in [`crate::tickets_model`].

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, Pixels, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Escape as InputEscape, Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme, IconName, Selectable, Sizable};
use kiln_core::index::{Index, IndexService, ListQuery};
use kiln_core::md::Doc;
use kiln_core::session::{Binding, SessionRecord, SessionState, workspace_key_of};
use kiln_core::settings::{Repo, Settings};
use kiln_core::ticket::{
    AGENT_READY_LABEL, Priority, State, Ticket, TicketId, allow_agent_ready, create_ticket_with,
    edit_ticket, forget_unlabelled, ghost_state, is_agent_ready_label, now_utc, resolve_repo,
    switch_agent_ready,
};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::workdoc::{self, DocKind, WorkingDoc};
use kiln_core::{Dirs, Workspace};

use crate::markdown::{DocRender, render_doc};
use crate::motion::{IconSwap, busy_after, expand, pulse, wipe_in};
use crate::terminal_area::{AreaEvent, DocTarget, TerminalArea};
use crate::tickets_model::{
    Badge, BuildOptions, Group, Groups, Item, Snapshot, build, chips, flatten, format_unix,
    move_selection, parse_quick_create, relations, repo_choices, sessions_for,
};
use crate::timeline_view::TimelineView;
use crate::tokens::{HIT_TARGET, QUIET_OPACITY, radius, space, text};
use crate::ui::{Pulses, hit_box, paint_probe};
use crate::usage_line::{Subject, usage_line};
use crate::writes::{QUIT_LIMIT, Writes};

actions!(
    kiln_sidebar,
    [
        ToggleSidebar,
        FocusQuickCreate,
        FocusFilter,
        ListUp,
        ListDown,
        ListOpen,
        ListBack
    ]
);

/// Key bindings that only apply while the sidebar has focus.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", ListUp, Some("TicketList")),
        KeyBinding::new("down", ListDown, Some("TicketList")),
        KeyBinding::new("enter", ListOpen, Some("TicketList")),
        KeyBinding::new("escape", ListBack, Some("TicketsSidebar")),
    ]);
}

/// Two lines: the ID, then the title.
const ROW_HEIGHT: Pixels = px(44.0);
const COMMENTS_SHOWN: usize = 12;
/// How often the UI checks whether the watcher flagged a change (an atomic read, not file I/O).
const WATCH_CHECK: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    Quick,
    Filter,
    List,
}

/// The Ticket open in the detail view.
struct Detail {
    id: TicketId,
    path: PathBuf,
    ticket: Ticket,
    /// The title as last read from or written to the file.
    loaded_title: String,
    /// The file's title changed on disk while the title input held unsaved text.
    disk_note: bool,
    /// Asking for a one-line close reason.
    closing: bool,
    error: Option<String>,
    /// The Ticket's Working Doc when it exists now (a file or a link).
    doc: Option<WorkingDoc>,
    /// The body (without comments) parsed for the markdown view.
    body: Doc,
    /// The "Result cards" toggle (a viewing preference kept in local app data).
    result_cards: bool,
    /// The user let a Ghost work on the Ticket (the label alone does not); `None` until read.
    agent_ready: Option<bool>,
    allowed_by: Option<TicketId>,
    /// The `repo` that counts, and the Ticket that names it.
    repo: Option<(String, TicketId)>,
    /// `[[repos]]` and the pinned folders of Settings, once read.
    places: Option<(Vec<Repo>, Vec<PathBuf>)>,
    /// The repository picker is open.
    picking_repo: bool,
    /// The usage line is grown into its counts.
    usage_open: bool,
    timeline: Entity<TimelineView>,
}

fn allowed_by_line(by: &TicketId) -> String {
    format!("Allowed by {by}")
}

/// The Working Doc of `ticket` if its file exists (or it is a link).
fn existing_doc(ws: &Workspace, ticket: &Ticket) -> Option<WorkingDoc> {
    workdoc::resolve_for_ticket(ws, ticket).filter(|d| match d {
        WorkingDoc::File { path, .. } => path.is_file(),
        WorkingDoc::Url(_) => true,
    })
}

pub struct TicketsSidebar {
    ws: Workspace,
    dirs: Dirs,
    ws_key: String,
    area: Entity<TerminalArea>,
    retention_days: u32,
    snapshot: Snapshot,
    groups: Groups,
    items: Vec<Item>,
    collapsed: HashSet<Group>,
    show_all_done: bool,
    selected: Option<String>,
    detail: Option<Detail>,
    quick: Entity<InputState>,
    filter: Entity<InputState>,
    title: Entity<InputState>,
    comment: Entity<InputState>,
    label: Entity<InputState>,
    reason: Entity<InputState>,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    notice: Option<String>,
    pulses: Pulses,
    writes: Writes,
    /// Reads of the open Ticket's repository and approval started so far.
    ghost_reads: u64,
    loading: bool,
    reload: bool,
    loaded_once: bool,
    scroll_to_selected: bool,
    /// Input values to set at the next render (setting one needs the window).
    pending_values: Vec<(Entity<InputState>, String)>,
    focus_request: Option<FocusTarget>,
    dirty: Arc<AtomicBool>,
    /// Keeps the `tickets/` watcher alive.
    service: Option<IndexService>,
    _subs: Vec<Subscription>,
}

impl TicketsSidebar {
    /// Waits for the writes still queued, before this view is let go.
    pub(crate) fn drain_writes(&self) {
        self.writes.drain(QUIT_LIMIT);
    }

    /// At `subs.push(cx.on_app_quit(|this: &mut Self, _|`: Quitting waits for the Ticket writes
    /// still queued.
    pub fn new(
        ws: Workspace,
        dirs: Dirs,
        area: Entity<TerminalArea>,
        retention_days: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = |window: &mut Window, cx: &mut Context<Self>, hint: &'static str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let quick = input(window, cx, "New ticket title...  #label !high");
        let filter = input(window, cx, "Filter by ID, title or label");
        let title = input(window, cx, "Title");
        let comment = input(window, cx, "Add a comment...");
        let label = input(window, cx, "Add label");
        let reason = input(window, cx, "Close reason (one line)");
        let mut subs = Vec::new();
        for state in [&quick, &filter, &title, &comment, &label, &reason] {
            subs.push(cx.subscribe_in(
                state,
                window,
                |this: &mut Self, input, ev: &InputEvent, _, cx| this.input_event(input, ev, cx),
            ));
        }
        subs.push(cx.subscribe(
            &area,
            |this: &mut Self, area, ev: &AreaEvent, cx| match ev {
                AreaEvent::TicketsChanged => {
                    // An approval of agent-ready changes no Ticket, so the snapshot misses it.
                    this.refresh_ghost(cx);
                    this.refresh(cx);
                }
                AreaEvent::SessionsChanged => {
                    let all = area.read(cx).sessions().to_vec();
                    this.set_sessions(&all, cx);
                }
                AreaEvent::OpenTicket(id) => {
                    this.open_detail(id, cx);
                    if this
                        .selected
                        .as_ref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(id))
                    {
                        area.update(cx, |a, cx| a.set_cards_open(false, cx));
                    }
                }
                AreaEvent::UsageRead => cx.notify(),
                AreaEvent::ShowDiff
                | AreaEvent::AskingToQuit
                | AreaEvent::ShowCard(_)
                | AreaEvent::ShowSessionCard(_)
                | AreaEvent::FocusSessionBar(_)
                | AreaEvent::OpenStartBox(_)
                | AreaEvent::Folders(_)
                | AreaEvent::StatusBarText(_)
                | AreaEvent::BarChoice(_) => {}
            },
        ));
        subs.push(cx.on_app_quit(|this: &mut Self, _| {
            this.writes.drain(QUIT_LIMIT);
            std::future::ready(())
        }));
        let dirty = Arc::new(AtomicBool::new(false));
        let mut this = Self {
            ws_key: workspace_key_of(&ws),
            ws,
            dirs,
            area,
            retention_days,
            snapshot: Snapshot::default(),
            groups: Groups::default(),
            items: Vec::new(),
            collapsed: HashSet::new(),
            show_all_done: false,
            selected: None,
            detail: None,
            quick,
            filter,
            title,
            comment,
            label,
            reason,
            list_focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            notice: None,
            pulses: Pulses::default(),
            writes: Writes::default(),
            ghost_reads: 0,
            loading: false,
            reload: false,
            loaded_once: false,
            scroll_to_selected: false,
            pending_values: Vec::new(),
            focus_request: None,
            dirty,
            service: None,
            _subs: subs,
        };
        this.start_watching(cx);
        this.refresh(cx);
        this
    }

    /// Starts the `tickets/` watcher (off the UI thread: its first sync reads every file) and the
    /// light loop that turns its flag into a refresh.
    fn start_watching(&mut self, cx: &mut Context<Self>) {
        let (ws, dirs, dirty) = (self.ws.clone(), self.dirs.clone(), self.dirty.clone());
        cx.spawn(async move |this, cx| {
            let flag = dirty.clone();
            let started = cx
                .background_executor()
                .spawn(async move {
                    let index = Index::open(&ws, &dirs)?;
                    IndexService::start(index, move |_| flag.store(true, Ordering::Relaxed))
                })
                .await;
            let _ = this.update(cx, |this, cx| match started {
                Ok(service) => this.service = Some(service),
                Err(e) => {
                    this.notice = Some(format!("Not watching ticket files: {e}"));
                    cx.notify();
                }
            });
            loop {
                cx.background_executor().timer(WATCH_CHECK).await;
                let Ok(flagged) =
                    this.update(cx, |this, _| this.dirty.swap(false, Ordering::Relaxed))
                else {
                    break;
                };
                if flagged && this.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn set_retention_days(&mut self, days: u32, cx: &mut Context<Self>) {
        if self.retention_days != days {
            self.retention_days = days;
            self.regroup(cx);
        }
    }

    /// Re-reads the index (syncing it first) on a background thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.reload = true;
            return;
        }
        self.loading = true;
        let (ws, dirs, key) = (self.ws.clone(), self.dirs.clone(), self.ws_key.clone());
        cx.spawn(async move |this, cx| {
            let snap = cx
                .background_executor()
                .spawn(async move { load_snapshot(&ws, &dirs, &key).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| this.apply_snapshot(snap, cx));
        })
        .detach();
    }

    fn apply_snapshot(&mut self, snap: Result<Snapshot, String>, cx: &mut Context<Self>) {
        self.loading = false;
        self.loaded_once = true;
        match snap {
            Ok(snap) => {
                self.notice = None;
                if snap.tickets != self.snapshot.tickets
                    || snap.edges != self.snapshot.edges
                    || snap.sessions != self.snapshot.sessions
                {
                    self.snapshot = snap;
                    self.regroup(cx);
                    self.reload_detail(cx);
                }
            }
            Err(e) => self.notice = Some(format!("Could not read the ticket index: {e}")),
        }
        cx.notify();
        if std::mem::take(&mut self.reload) {
            self.refresh(cx);
        }
    }

    fn set_sessions(&mut self, all: &[SessionRecord], cx: &mut Context<Self>) {
        let own: Vec<SessionRecord> = all
            .iter()
            .filter(|s| s.workspace == self.ws_key)
            .cloned()
            .collect();
        if own != self.snapshot.sessions {
            self.snapshot.sessions = own;
            self.regroup(cx);
        }
    }

    fn regroup(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value().to_string();
        self.groups = build(
            &self.snapshot,
            &BuildOptions {
                filter: &filter,
                retention_days: self.retention_days,
                show_all_done: self.show_all_done,
                now: now_utc().unix_timestamp(),
            },
        );
        self.items = flatten(&self.groups, &self.collapsed, self.show_all_done);
        cx.notify();
    }

    pub fn groups(&self) -> &Groups {
        &self.groups
    }

    pub fn loaded(&self) -> bool {
        self.loaded_once && !self.loading
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn detail_id(&self) -> Option<String> {
        self.detail.as_ref().map(|d| d.id.to_string())
    }

    pub fn detail_ticket(&self) -> Option<&Ticket> {
        self.detail.as_ref().map(|d| &d.ticket)
    }

    /// The timeline of the open Ticket (tests).
    #[cfg(test)]
    pub fn timeline(&self) -> Option<&Entity<TimelineView>> {
        self.detail.as_ref().map(|d| &d.timeline)
    }

    pub fn detail_error(&self) -> Option<&str> {
        self.detail.as_ref().and_then(|d| d.error.as_deref())
    }

    /// Whether the row for `id` shows the running-Session dot.
    pub fn row_running(&self, id: &str) -> bool {
        Group::ALL.iter().any(|g| {
            self.groups
                .rows(*g)
                .iter()
                .any(|r| r.id.eq_ignore_ascii_case(id) && r.running)
        })
    }

    fn input_event(&mut self, input: &Entity<InputState>, ev: &InputEvent, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Change if input == &self.filter => self.regroup(cx),
            InputEvent::PressEnter { shift, .. } => {
                if input == &self.quick {
                    let text = self.quick.read(cx).value().to_string();
                    self.quick_create(&text, *shift, cx);
                } else if input == &self.filter {
                    self.select_first();
                    self.focus_request = Some(FocusTarget::List);
                    cx.notify();
                } else if input == &self.title {
                    let text = self.title.read(cx).value().trim().to_owned();
                    self.save_title(&text, cx);
                } else if input == &self.comment {
                    let text = self.comment.read(cx).value().trim().to_owned();
                    self.add_comment(&text, cx);
                } else if input == &self.label {
                    let text = self.label.read(cx).value().trim().to_owned();
                    self.add_label(&text, cx);
                } else if input == &self.reason {
                    let text = self.reason.read(cx).value().trim().to_owned();
                    self.set_state(State::Done, Some(text), cx);
                }
            }
            _ => {}
        }
    }

    fn select_first(&mut self) {
        if let Some(ix) = move_selection(&self.items, None, 1)
            && let Some(Item::Row(r)) = self.items.get(ix)
        {
            self.selected = Some(r.id.clone());
            self.scroll_to_selected = true;
        }
    }

    pub fn request_focus(&mut self, target: FocusTarget, cx: &mut Context<Self>) {
        self.focus_request = Some(target);
        cx.notify();
    }

    fn move_by(&mut self, delta: i32, cx: &mut Context<Self>) {
        if let Some(ix) = move_selection(&self.items, self.selected.as_deref(), delta)
            && let Some(Item::Row(r)) = self.items.get(ix)
        {
            self.selected = Some(r.id.clone());
            self.scroll_to_selected = true;
            cx.notify();
        }
    }

    fn toggle_group(&mut self, group: Group, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&group) {
            self.collapsed.insert(group);
        }
        self.regroup(cx);
    }

    pub fn set_show_all_done(&mut self, on: bool, cx: &mut Context<Self>) {
        self.show_all_done = on;
        self.regroup(cx);
    }

    fn set_input(&mut self, input: &Entity<InputState>, value: &str) {
        self.pending_values.push((input.clone(), value.to_owned()));
    }

    /// Creates a Ticket from a quick-create line (`Title #label !high`). With `as_child` it
    /// becomes a child of the open (or else selected) Ticket. The new Ticket is selected.
    ///
    /// At `self.notice = Some("Still saving the last ticket; …`: The selection still names the
    /// Ticket before the one being written.
    ///
    /// At `if this.quick.read(cx).value().trim() == typed`: Not when the next line is already being
    /// typed.
    ///
    /// At `this.collapsed.clear();`: A collapsed group would hide the new row.
    pub fn quick_create(&mut self, text: &str, as_child: bool, cx: &mut Context<Self>) {
        let Some(parsed) = parse_quick_create(text) else {
            self.notice = Some("Type a title first.".into());
            cx.notify();
            return;
        };
        if as_child && self.detail.is_none() && self.writes.pending("create") {
            self.notice = Some("Still saving the last ticket; try again.".into());
            cx.notify();
            return;
        }
        let parent = if as_child {
            let id = self
                .detail
                .as_ref()
                .map(|d| d.id.to_string())
                .or_else(|| self.selected.clone());
            match id.map(|i| TicketId::parse(&i)) {
                Some(Ok(p)) => Some(p),
                _ => {
                    self.notice = Some("Select a ticket to create a child of it.".into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let op = format!("{parent:?} {}", text.trim());
        let (ws, typed) = (self.ws.clone(), text.trim().to_owned());
        let dirs = self.dirs.clone();
        self.write(
            "create",
            &op,
            cx,
            move || {
                let ticket = create_ticket_with(&ws, parsed.title, parent.as_ref(), |t| {
                    t.labels = parsed.labels;
                    t.priority = parsed.priority;
                })?;
                if ticket.labels.iter().any(|l| is_agent_ready_label(l)) {
                    allow_agent_ready(&dirs, &ws, &ticket)?;
                }
                Ok::<_, kiln_core::Error>(ticket)
            },
            move |this, created, cx| match created {
                Ok(t) => {
                    this.notice = None;
                    this.pulses.fire(format!("row:{}", t.id));
                    this.selected = Some(t.id.to_string());
                    this.scroll_to_selected = true;
                    if this.quick.read(cx).value().trim() == typed {
                        let quick = this.quick.clone();
                        this.set_input(&quick, "");
                    }
                    if !this.filter.read(cx).value().is_empty() {
                        let filter = this.filter.clone();
                        this.set_input(&filter, "");
                    }
                    this.collapsed.clear();
                    this.refresh(cx);
                }
                Err(e) => this.notice = Some(format!("Could not create the ticket: {e}")),
            },
        );
    }

    /// Runs `work` off the UI thread after the writes asked before it, then `done` here. A
    /// repeat of the latest write still waiting for `target` does nothing.
    fn write<T: Send + 'static>(
        &mut self,
        target: &str,
        op: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let Some(turn) = self.writes.begin(target, op) else {
            return;
        };
        let id = turn.id;
        let job = cx.background_spawn(turn.run(work));
        cx.spawn(async move |this, cx| {
            let out = job.await;
            let _ = this.update(cx, |this, cx| {
                this.writes.finish(id);
                done(this, out, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens the detail view of the Ticket `id` (a no-op when the index does not know it).
    ///
    /// At `let timeline = match &self.detail`: The same Ticket opened again keeps its timeline as
    /// it was.
    pub fn open_detail(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(found) = self
            .snapshot
            .tickets
            .iter()
            .find(|t| t.id.to_string().eq_ignore_ascii_case(id))
        else {
            return;
        };
        let (tid, path) = (found.id.clone(), found.path.clone());
        let tid_text = tid.to_string();
        if self.detail.as_ref().is_none_or(|d| d.id != tid) {
            self.pulses = Pulses::default();
        }
        match Ticket::read(&path) {
            Ok(ticket) => {
                self.selected = Some(tid.to_string());
                let title = ticket.title.clone();
                let timeline = match &self.detail {
                    Some(d) if d.id == tid => d.timeline.clone(),
                    _ => cx.new(|_| {
                        TimelineView::new(
                            self.ws.clone(),
                            self.dirs.clone(),
                            self.area.clone(),
                            tid_text.clone(),
                        )
                    }),
                };
                self.detail = Some(Detail {
                    timeline,
                    id: tid,
                    path,
                    loaded_title: title.clone(),
                    doc: existing_doc(&self.ws, &ticket),
                    body: Doc::parse(&body_text(ticket.body())),
                    result_cards: kiln_core::ticket_prefs::TicketPrefs::load(&self.dirs)
                        .result_cards(&self.ws, &tid_text),
                    agent_ready: None,
                    allowed_by: None,
                    repo: None,
                    places: None,
                    picking_repo: false,
                    usage_open: false,
                    ticket,
                    disk_note: false,
                    closing: false,
                    error: None,
                });
                let open = tid_text.clone();
                self.area
                    .update(cx, |a, acx| a.set_detail_ticket(Some(open), acx));
                for i in [
                    self.comment.clone(),
                    self.label.clone(),
                    self.reason.clone(),
                ] {
                    self.set_input(&i, "");
                }
                let t = self.title.clone();
                self.set_input(&t, &title);
                self.focus_request = Some(FocusTarget::List);
                self.refresh_ghost(cx);
                self.read_places(cx);
            }
            Err(e) => self.notice = Some(format!("Could not open {id}: {e}")),
        }
        cx.notify();
    }

    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        if self.detail.take().is_some() {
            self.area
                .update(cx, |a, acx| a.set_detail_ticket(None, acx));
            self.scroll_to_selected = true;
            self.focus_request = Some(FocusTarget::List);
            cx.notify();
        }
    }

    /// Re-reads the open Ticket after the index changed. Unsaved title text is kept; when the
    /// file's title also changed, the detail shows a "changed on disk" note.
    fn reload_detail(&mut self, cx: &mut Context<Self>) {
        self.refresh_ghost(cx);
        let typed = self.title.read(cx).value().to_string();
        let Some(d) = &mut self.detail else { return };
        let fresh = match Ticket::read(&d.path) {
            Ok(t) => t,
            Err(e) => {
                d.error = Some(format!("Could not re-read the file: {e}"));
                return;
            }
        };
        if fresh.render().ok() == d.ticket.render().ok() {
            return;
        }
        d.doc = existing_doc(&self.ws, &fresh);
        d.body = Doc::parse(&body_text(fresh.body()));
        let title_changed = fresh.title != d.loaded_title;
        let untouched = typed == d.loaded_title;
        d.loaded_title = fresh.title.clone();
        let new_title = fresh.title.clone();
        d.ticket = fresh;
        d.error = None;
        self.refresh_ghost(cx);
        let Some(d) = &mut self.detail else { return };
        if title_changed {
            d.disk_note = !untouched;
            if untouched {
                let input = self.title.clone();
                self.set_input(&input, &new_title);
            }
        }
    }

    /// Applies `change` to the open Ticket through core (round-trip safe) off the UI thread,
    /// then syncs the index. On success the detail element `done` pulses and `after` runs.
    ///
    /// At `(Err(e), None) => this.notice = …`: Another Ticket is open by now: say so where it can
    /// be seen.
    fn edit(
        &mut self,
        done: &'static str,
        op: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Ticket) -> kiln_core::Result<()> + Send + 'static,
        after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        self.edit_then(done, op, cx, change, |_, _, _| Ok(()), after);
    }

    /// [`Self::edit`], with `record` run on the written Ticket in the same background job.
    fn edit_then(
        &mut self,
        done: &'static str,
        op: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Ticket) -> kiln_core::Result<()> + Send + 'static,
        record: impl FnOnce(&Dirs, &Workspace, &Ticket) -> kiln_core::Result<()> + Send + 'static,
        after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(d) = &self.detail else { return };
        let (ws, path, id) = (self.ws.clone(), d.path.clone(), d.id.to_string());
        let written = path.clone();
        let dirs = self.dirs.clone();
        self.write(
            &id.clone(),
            &format!("{done} {op}"),
            cx,
            move || {
                let ticket = edit_ticket(&ws, &path, change)?;
                record(&dirs, &ws, &ticket)?;
                Ok::<_, kiln_core::Error>(ticket)
            },
            move |this, result, cx| {
                let open = this.detail.as_mut().filter(|d| d.path == written);
                match (result, open) {
                    (Ok(t), open) => {
                        if let Some(d) = open {
                            d.loaded_title = t.title.clone();
                            d.ticket = t;
                            d.error = None;
                            this.refresh_ghost(cx);
                            this.pulses.fire(done);
                            after(this, cx);
                        }
                        this.refresh(cx);
                    }
                    (Err(e), Some(d)) => {
                        d.error = Some(e.to_string());
                        this.refresh(cx);
                    }
                    (Err(e), None) => this.notice = Some(format!("Could not save {id}: {e}")),
                }
            },
        );
    }

    pub fn save_title(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            if let Some(d) = &mut self.detail {
                d.error = Some("The title cannot be empty.".into());
            }
            cx.notify();
            return;
        }
        let title = text.to_owned();
        self.edit(
            "title",
            text,
            cx,
            move |t| {
                t.title = title;
                Ok(())
            },
            |this, _| {
                if let Some(d) = &mut this.detail {
                    d.disk_note = false;
                }
            },
        );
    }

    pub fn add_comment(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let (comment, sent) = (text.to_owned(), text.to_owned());
        self.edit(
            "comments",
            text,
            cx,
            move |t| t.add_comment(now_utc(), "user", &comment),
            move |this, cx| {
                if this.comment.read(cx).value().trim() == sent {
                    let c = this.comment.clone();
                    this.set_input(&c, "");
                }
            },
        );
    }

    pub fn add_label(&mut self, text: &str, cx: &mut Context<Self>) {
        let label = text
            .trim_start_matches('#')
            .split_whitespace()
            .next()
            .unwrap_or("");
        if label.is_empty() {
            return;
        }
        if is_agent_ready_label(label) {
            self.set_agent_ready(true, cx);
            let l = self.label.clone();
            self.set_input(&l, "");
            return;
        }
        let label = label.to_owned();
        self.edit(
            "labels",
            &format!("+{label}"),
            cx,
            move |t| {
                if !t.labels.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
                    t.labels.push(label);
                }
                Ok(())
            },
            |_, _| {},
        );
        let l = self.label.clone();
        self.set_input(&l, "");
    }

    pub fn remove_label(&mut self, label: &str, cx: &mut Context<Self>) {
        if is_agent_ready_label(label) {
            self.set_agent_ready(false, cx);
            return;
        }
        let label = label.to_owned();
        self.edit(
            "labels",
            &format!("-{label}"),
            cx,
            move |t| {
                t.labels.retain(|l| *l != label);
                Ok(())
            },
            |_, _| {},
        );
    }

    /// The "agent-ready" switch: the label and the user's yes, set or taken back together.
    pub fn set_agent_ready(&mut self, on: bool, cx: &mut Context<Self>) {
        self.edit_then(
            "agent-ready",
            &on.to_string(),
            cx,
            move |t| {
                if !on {
                    t.labels.retain(|l| !is_agent_ready_label(l));
                } else if !t.labels.iter().any(|l| is_agent_ready_label(l)) {
                    t.labels.push(AGENT_READY_LABEL.to_owned());
                }
                Ok(())
            },
            move |dirs, ws, t| switch_agent_ready(dirs, ws, t, on),
            |_, _| {},
        );
    }

    /// Whether the open Ticket may be worked on by a Ghost.
    #[cfg(test)]
    pub fn agent_ready(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| d.agent_ready == Some(true))
    }

    #[cfg(test)]
    pub fn allowed_by_line(&self) -> Option<String> {
        self.detail
            .as_ref()?
            .allowed_by
            .as_ref()
            .map(allowed_by_line)
    }

    /// Sets the open Ticket's own `repo`; `None` leaves it to the parents.
    pub fn set_repo(&mut self, repo: Option<String>, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.detail {
            d.picking_repo = false;
        }
        self.edit(
            "repo",
            &format!("{repo:?}"),
            cx,
            move |t| {
                t.repo = repo;
                Ok(())
            },
            |_, _| {},
        );
    }

    /// The `repo` that counts for the open Ticket, and the Ticket that names it.
    #[cfg(test)]
    pub fn repo(&self) -> Option<(String, TicketId)> {
        self.detail.as_ref().and_then(|d| d.repo.clone())
    }

    /// Reads again what the open Ticket's switch and repository picker show, off the UI thread.
    /// Only the latest read is shown.
    pub(crate) fn refresh_ghost(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.detail else { return };
        let (dirs, ws, ticket) = (self.dirs.clone(), self.ws.clone(), d.ticket.clone());
        self.ghost_reads += 1;
        let read = self.ghost_reads;
        let job = cx.background_spawn(async move { ghost_state(&dirs, &ws, &ticket) });
        cx.spawn(async move |this, cx| {
            let state = job.await;
            let _ = this.update(cx, |this, cx| {
                if read != this.ghost_reads {
                    return;
                }
                if let Some(d) = &mut this.detail {
                    d.agent_ready = Some(state.allowed);
                    d.allowed_by = state.by.filter(|by| *by != d.id);
                    d.repo = state.repo;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads the repositories and pinned folders of Settings, off the UI thread.
    fn read_places(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.detail.as_ref().map(|d| d.id.clone()) else {
            return;
        };
        let dirs = self.dirs.clone();
        let job = cx.background_spawn(async move {
            Settings::load_from(&dirs).map(|s| (s.repos, s.pinned_folders))
        });
        cx.spawn(async move |this, cx| {
            let places = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(d) = this.detail.as_mut().filter(|d| d.id == id) {
                    d.places = places.ok();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The repository line of the detail view, with its picker grown below it.
    fn render_repo(&self, d: &Detail, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let shown = match &d.repo {
            Some((repo, from)) if *from != d.id => format!("{repo} (from {from})"),
            Some((repo, _)) => repo.clone(),
            None => "none".to_owned(),
        };
        let unknown = match (&d.repo, &d.places) {
            (Some((repo, _)), Some((repos, _))) => resolve_repo(repos, repo).err(),
            _ => None,
        };
        let choices = d.places.as_ref().map_or_else(Vec::new, |(repos, pinned)| {
            let sessions = &self.snapshot.sessions;
            repo_choices(repos, pinned, sessions, self.dirs.data_dir())
        });
        let mut list = div().flex().flex_col().items_start().gap(space::XS);
        if d.ticket.repo.is_some() {
            list = list.child(
                Button::new("repo-clear")
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label("Use the parent's (clear)")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_repo(None, cx))),
            );
        }
        if choices.is_empty() {
            list = list.child(
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child("No repositories, pinned or recent folders yet."),
            );
        }
        for (i, (label, value)) in choices.into_iter().enumerate() {
            let selected = d.ticket.repo.as_ref() == Some(&value);
            list = list.child(
                Button::new(("repo-choice", i))
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label(label)
                    .selected(selected)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_repo(Some(value.clone()), cx);
                    })),
            );
        }
        pulsing(&self.pulses, "repo", &theme, div())
            .flex()
            .flex_col()
            .items_start()
            .gap(space::XS)
            .child(
                Button::new("repo")
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label(format!("Repository: {shown}"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let Some(d) = &mut this.detail else { return };
                        d.picking_repo = !d.picking_repo;
                        if d.picking_repo {
                            this.read_places(cx);
                        }
                        cx.notify();
                    })),
            )
            .children(unknown.map(|why| {
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.warning)
                    .child(format!("Warning: {why}"))
            }))
            .child(expand("repo-picker", d.picking_repo, list, window, cx))
            .into_any_element()
    }

    pub fn set_priority(&mut self, p: Option<Priority>, cx: &mut Context<Self>) {
        self.edit(
            "priority",
            &format!("{p:?}"),
            cx,
            move |t| {
                t.priority = p;
                Ok(())
            },
            |_, _| {},
        );
    }

    /// Changes the state. Done takes an optional one-line `reason` and stamps `closed`; any
    /// other state clears both (as `kiln tickets set-state` does).
    pub fn set_state(&mut self, state: State, reason: Option<String>, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.detail {
            d.closing = false;
        }
        self.edit(
            "state",
            &format!("{state:?} {reason:?}"),
            cx,
            move |t| {
                t.state = state;
                if state == State::Done {
                    t.closed.get_or_insert_with(now_utc);
                    if let Some(r) = reason.filter(|r| !r.is_empty()) {
                        t.close_reason = Some(r);
                    }
                } else {
                    t.closed = None;
                    t.close_reason = None;
                }
                Ok(())
            },
            |this, _| {
                let r = this.reason.clone();
                this.set_input(&r, "");
            },
        );
        cx.notify();
    }

    /// The Done button: asks for a close reason first.
    /// Turns the "Result cards" toggle of the open Ticket on or off.
    ///
    /// At `d.result_cards = on;`: The checkbox follows the click; a failed save puts it back.
    pub fn set_result_cards(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        d.result_cards = on;
        let (dirs, ws, id) = (self.dirs.clone(), self.ws.clone(), d.id.to_string());
        let written = d.id.clone();
        self.write(
            &format!("prefs {id}"),
            &on.to_string(),
            cx,
            move || kiln_core::ticket_prefs::set_result_cards(&dirs, &ws, &id, on),
            move |this, result, _| {
                let Some(d) = this.detail.as_mut().filter(|d| d.id == written) else {
                    return;
                };
                match result {
                    Ok(()) => {
                        d.error = None;
                        this.pulses.fire("result-cards");
                    }
                    Err(e) => {
                        d.result_cards = !on;
                        d.error = Some(format!("Could not save the preference: {e}"));
                    }
                }
            },
        );
        cx.notify();
    }

    /// Whether a Ticket write is unfinished.
    pub fn saving(&self) -> bool {
        self.writes.busy()
    }

    pub fn result_cards(&self) -> bool {
        self.detail.as_ref().is_some_and(|d| d.result_cards)
    }

    pub fn begin_close(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.detail
            && d.ticket.state != State::Done
        {
            d.closing = true;
            cx.notify();
        }
    }

    /// Starts a Session bound to the open Ticket (the New Session path of the terminal area).
    pub fn start_session(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.detail.as_ref().map(|d| d.id.to_string()) else {
            return;
        };
        let result = self.area.update(cx, |a, acx| {
            a.start_session(MAIN_WINDOW, Binding::Ticket(id), acx)
        });
        if let Some(d) = &mut self.detail {
            d.error = result
                .err()
                .map(|e| format!("Could not start a Session: {e}"));
        }
        cx.notify();
    }

    /// Opens the Ticket's Working Doc in a doc tab, the webview or the browser; with `create`,
    /// makes it first when it does not exist.
    fn open_working_doc(&mut self, create: bool, cx: &mut Context<Self>) {
        let Some(id) = self.detail.as_ref().map(|d| d.id.to_string()) else {
            return;
        };
        let result = self.area.update(cx, |a, acx| {
            a.open_working_doc(MAIN_WINDOW, &DocTarget::Ticket(id), create, acx)
        });
        if let Some(d) = &mut self.detail {
            d.error = result.err().map(|e| format!("Working Doc: {e}"));
            d.doc = existing_doc(&self.ws, &d.ticket);
        }
        cx.notify();
    }

    /// Shows the source of an HTML Working Doc in a File tab.
    fn open_doc_as_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        let result = self.area.update(cx, |a, acx| a.open_file(path, acx));
        if let Some(d) = &mut self.detail {
            d.error = result.err().map(|e| format!("Working Doc: {e}"));
        }
        cx.notify();
    }

    fn open_in_editor(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        d.error = open_in_default_app(&d.path)
            .err()
            .map(|e| format!("Could not open the file: {e}"));
        cx.notify();
    }
}

/// Reads everything the sidebar shows from the index (syncing it first).
fn load_snapshot(ws: &Workspace, dirs: &Dirs, ws_key: &str) -> kiln_core::Result<Snapshot> {
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    let tickets = index.list(&ListQuery::default())?;
    forget_unlabelled(dirs, ws, &tickets)?;
    Ok(Snapshot {
        tickets,
        edges: index.blocking_edges()?,
        sessions: index
            .sessions()?
            .into_iter()
            .filter(|s| s.workspace == ws_key)
            .collect(),
    })
}

/// The program and arguments that open `path` with the system's default application.
pub fn open_command(path: &Path) -> (&'static str, Vec<String>) {
    let p = path.display().to_string();
    #[cfg(windows)]
    {
        ("cmd", vec!["/C".into(), "start".into(), String::new(), p])
    }
    #[cfg(target_os = "macos")]
    {
        ("open", vec![p])
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        ("xdg-open", vec![p])
    }
}

/// `cmd` reads `&` and friends in an unquoted path as its own syntax; a Windows file name cannot
/// hold a quote, so quoting it is enough.
///
/// At `cmd.creation_flags(0x0800_0000);`: CREATE_NO_WINDOW
///
/// At `std::thread::spawn(move ||`: Reap the launcher so it does not linger as a zombie.
pub(crate) fn open_in_default_app(path: &Path) -> Result<(), String> {
    let (program, args) = open_command(path);
    let mut cmd = Command::new(program);
    #[cfg(not(windows))]
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let file = args.last().map(String::as_str).unwrap_or_default();
        cmd.raw_arg(format!("/C start \"\" \"{file}\""));
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{program}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

impl Focusable for TicketsSidebar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

/// The body without its `## Comments` section, trimmed.
fn body_text(body: &str) -> String {
    let mut out = String::new();
    for line in body.split_inclusive('\n') {
        if line.trim_end() == "## Comments" {
            break;
        }
        out.push_str(line);
    }
    out.trim().to_owned()
}

impl Render for TicketsSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for (input, value) in std::mem::take(&mut self.pending_values) {
            input.update(cx, |s, cx| s.set_value(value, window, cx));
        }
        if let Some(target) = self.focus_request.take() {
            match target {
                FocusTarget::Quick => self.quick.update(cx, |s, cx| s.focus(window, cx)),
                FocusTarget::Filter => self.filter.update(cx, |s, cx| s.focus(window, cx)),
                FocusTarget::List => window.focus(&self.list_focus, cx),
            }
        }
        if self.scroll_to_selected && self.detail.is_none() {
            self.scroll_to_selected = false;
            if let Some(sel) = &self.selected
                && let Some(ix) = self
                    .items
                    .iter()
                    .position(|i| matches!(i, Item::Row(r) if r.id.eq_ignore_ascii_case(sel)))
            {
                self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            }
        }
        let body = if self.detail.is_some() {
            self.render_detail(window, cx)
        } else {
            self.render_list(cx).into_any_element()
        };
        let mut root = div()
            .id("tickets-sidebar")
            .relative()
            .key_context("TicketsSidebar")
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &ListBack, _, cx| this.close_detail(cx)))
            .on_action(cx.listener(|this, _: &InputEscape, _, cx| {
                if this.detail.is_some() {
                    this.close_detail(cx);
                } else {
                    this.focus_request = Some(FocusTarget::List);
                    cx.notify();
                }
            }))
            .child(body)
            .child(paint_probe("sidebar"));
        if self.writes.busy() {
            root = root.child(busy_after(
                div()
                    .flex_none()
                    .px(space::SM)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(cx.theme().muted_foreground)
                    .child("Saving\u{2026}"),
                "sidebar-saving",
            ));
        }
        if let Some(n) = &self.notice {
            root = root.child(
                div()
                    .flex_none()
                    .px(space::SM)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(cx.theme().danger)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(n.clone()),
            );
        }
        root
    }
}

fn heading(label: &'static str, theme: &gpui_component::Theme) -> gpui::Div {
    div()
        .pt(space::XS)
        .text_size(text::CAPTION)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(label.to_uppercase())
}

fn chip(label: &str, theme: &gpui_component::Theme) -> gpui::Div {
    div()
        .flex_none()
        .px(space::XS)
        .rounded(radius::SM)
        .bg(theme.secondary)
        .text_size(text::CAPTION)
        .text_color(theme.muted_foreground)
        .child(label.to_owned())
}

/// A `relative()` row of the detail that pulses `key` after a success.
fn pulsing(
    pulses: &Pulses,
    key: &'static str,
    theme: &gpui_component::Theme,
    row: gpui::Div,
) -> gpui::Div {
    row.relative()
        .children(pulse(key, pulses.count(key), theme.primary))
}

impl TicketsSidebar {
    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.items.len();
        let empty = count == 0 && self.loaded_once;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(space::XS)
                    .p(space::SM)
                    .child(
                        div()
                            .px(space::XS)
                            .text_size(text::SMALL)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child("Tickets"),
                    )
                    .child(Input::new(&self.quick))
                    .child(Input::new(&self.filter)),
            )
            .child(
                div()
                    .id("tickets-list")
                    .key_context("TicketList")
                    .track_focus(&self.list_focus)
                    .on_action(cx.listener(|this, _: &ListUp, _, cx| this.move_by(-1, cx)))
                    .on_action(cx.listener(|this, _: &ListDown, _, cx| this.move_by(1, cx)))
                    .on_action(cx.listener(|this, _: &ListOpen, _, cx| {
                        if let Some(id) = this.selected.clone() {
                            this.open_detail(&id, cx);
                        }
                    }))
                    .flex_1()
                    .min_h_0()
                    .child(if !self.loaded_once {
                        busy_after(
                            div()
                                .p(space::MD)
                                .text_size(text::SMALL)
                                .text_color(theme.muted_foreground)
                                .child("Loading tickets\u{2026}"),
                            "tickets-busy",
                        )
                        .into_any_element()
                    } else if empty {
                        div()
                            .p(space::MD)
                            .text_size(text::BODY)
                            .text_color(theme.muted_foreground)
                            .child("No tickets. Type a title above and press Enter.")
                            .into_any_element()
                    } else {
                        uniform_list(
                            "tickets",
                            count,
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.map(|ix| this.render_item(ix, cx)).collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full()
                        .into_any_element()
                    }),
            )
    }

    fn render_item(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let base = div()
            .w_full()
            .h(ROW_HEIGHT)
            .flex()
            .flex_none()
            .items_center()
            .gap(space::XS);
        match &self.items[ix] {
            Item::Header {
                group,
                count,
                collapsed,
                hidden,
                show_all,
            } => {
                let group = *group;
                let mut h = base
                    .id(("group", ix))
                    .px(space::SM)
                    .cursor_pointer()
                    .text_size(text::CAPTION)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_group(group, cx);
                    }))
                    .child(
                        IconSwap::new(
                            SharedString::from(format!("group-icon-{}", group.title())),
                            if *collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            },
                        )
                        .color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(format!("{} ({count})", group.title()).to_uppercase()),
                    );
                if group == Group::Done && (*hidden > 0 || *show_all) {
                    let on = !*show_all;
                    h = h.child(
                        div()
                            .id("done-show-all")
                            .h_full()
                            .flex()
                            .items_center()
                            .px(space::SM)
                            .rounded(radius::SM)
                            .hover(|s| s.bg(theme.list_hover))
                            .text_color(theme.primary)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_show_all_done(on, cx);
                                cx.stop_propagation();
                            }))
                            .child(if *show_all {
                                "recent only".to_owned()
                            } else {
                                format!("show all (+{hidden})")
                            }),
                    );
                }
                h.into_any_element()
            }
            Item::Row(r) => {
                let group_done = self.items[..ix]
                    .iter()
                    .rev()
                    .find_map(|i| match i {
                        Item::Header { group, .. } => Some(*group == Group::Done),
                        Item::Row(_) => None,
                    })
                    .unwrap_or(false);
                let selected = self
                    .selected
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&r.id));
                let id = r.id.clone();
                let (mark, mark_color) = match r.priority {
                    Some(Priority::Urgent) => ("!!", theme.danger),
                    Some(Priority::High) => ("!", theme.warning),
                    Some(Priority::Medium) => ("-", theme.muted_foreground),
                    Some(Priority::Low) => (".", theme.muted_foreground),
                    None => (" ", theme.muted_foreground),
                };
                let (shown, more) = chips(&r.labels);
                let pulse_key = format!("row:{}", r.id);
                let dot = if r.running {
                    theme.primary
                } else if group_done {
                    theme.success
                } else {
                    theme.muted_foreground.opacity(0.5)
                };
                let mut top = div()
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(text::CAPTION)
                    .text_color(theme.muted_foreground)
                    .child(div().flex_none().size(space::SM).rounded_full().bg(dot))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme.mono_font_family.clone())
                            .child(r.id.clone()),
                    )
                    .children(
                        (!mark.trim().is_empty())
                            .then(|| div().flex_none().text_color(mark_color).child(mark)),
                    );
                if let Some(badge) = r.badge() {
                    top = top.child(
                        chip(badge.title(), &theme)
                            .when(badge == Badge::Blocked, |d| d.text_color(theme.warning)),
                    );
                }
                if !r.blocked_by.is_empty() {
                    top = top.child(
                        div()
                            .flex_none()
                            .child(format!("by {}", r.blocked_by.join(", "))),
                    );
                }
                for l in shown {
                    top = top.child(chip(l, &theme));
                }
                if more > 0 {
                    top = top.child(chip(&format!("+{more}"), &theme));
                }
                let row = base
                    .id(("row", ix))
                    .relative()
                    .flex_col()
                    .items_stretch()
                    .justify_center()
                    .gap_0()
                    .children(pulse(
                        "row-pulse",
                        self.pulses.count(&pulse_key),
                        theme.primary,
                    ))
                    .pl(space::SM + space::MD * f32::from(r.depth))
                    .pr(space::SM)
                    .rounded(radius::MD)
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.list_active))
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_detail(&id, cx);
                    }))
                    .child(top)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .pl(space::MD)
                            .text_size(text::SMALL)
                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(r.title.clone()),
                    );
                row.into_any_element()
            }
        }
    }

    /// At `let subject = Subject::Ticket(d.id.to_string());`: What its Sessions used, as of the
    /// last poll.
    ///
    /// At `s = s.child`: Running Sessions lead; ended ones stay quiet.
    fn render_detail(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(d) = &self.detail else {
            return div().into_any_element();
        };
        let t = &d.ticket;
        let rel = relations(&self.snapshot, &d.id);
        let mut col = div()
            .id("ticket-detail")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(space::SM)
            .p(space::SM);

        let mut title = pulsing(&self.pulses, "title", &theme, div())
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(Input::new(&self.title));
        if d.disk_note {
            title = title.child(
                div()
                    .text_xs()
                    .text_color(theme.warning)
                    .child("Title changed on disk; your text is kept. Enter saves it."),
            );
        }
        col = col.child(title);

        let mut states = pulsing(&self.pulses, "state", &theme, div())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS);
        for (state, label) in [
            (State::NotStarted, "Todo"),
            (State::InProgress, "In Progress"),
            (State::Done, "Done"),
        ] {
            states = states.child(
                Button::new(label)
                    .small()
                    .h(HIT_TARGET)
                    .ghost()
                    .label(label)
                    .selected(t.state == state)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if state == State::Done {
                            this.begin_close(cx);
                        } else {
                            this.set_state(state, None, cx);
                        }
                    })),
            );
        }
        col = col.child(states);
        let reason = div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(Input::new(&self.reason))
            .child(
                div()
                    .flex()
                    .gap(space::SM)
                    .child(
                        Button::new("close-confirm")
                            .small()
                            .h(HIT_TARGET)
                            .primary()
                            .label("Close ticket")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let r = this.reason.read(cx).value().trim().to_owned();
                                this.set_state(State::Done, Some(r), cx);
                            })),
                    )
                    .child(
                        Button::new("close-cancel")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(d) = &mut this.detail {
                                    d.closing = false;
                                }
                                cx.notify();
                            })),
                    ),
            );
        let mut close = div().flex().flex_col();
        close = close.child(expand("close-reason", d.closing, reason, window, cx));
        if !d.closing
            && let Some(r) = &t.close_reason
        {
            close = close.child(
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(format!("Closed: {r}")),
            );
        }
        col = col.child(close);

        let mut prio = pulsing(&self.pulses, "priority", &theme, div())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS);
        prio = prio.child(
            div()
                .w(px(60.0))
                .text_size(text::SMALL)
                .text_color(theme.muted_foreground)
                .child("Priority"),
        );
        for (p, label) in [
            (None, "none"),
            (Some(Priority::Low), "low"),
            (Some(Priority::Medium), "medium"),
            (Some(Priority::High), "high"),
            (Some(Priority::Urgent), "urgent"),
        ] {
            prio = prio.child(
                Button::new(SharedString::from(format!("prio-{label}")))
                    .xsmall()
                    .h(HIT_TARGET)
                    .min_w(HIT_TARGET)
                    .ghost()
                    .label(label)
                    .selected(t.priority == p)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_priority(p, cx);
                    })),
            );
        }
        col = col.child(prio);

        let labelled = t.labels.iter().any(|l| is_agent_ready_label(l));
        col = col.child(
            pulsing(&self.pulses, "agent-ready", &theme, div())
                .flex()
                .flex_col()
                .child(
                    div()
                        .min_h(HIT_TARGET)
                        .flex()
                        .items_center()
                        .gap(space::XS)
                        .child(
                            Switch::new("agent-ready")
                                .label("agent-ready: a Ghost may work on this")
                                .checked(d.agent_ready == Some(true))
                                .on_click(cx.listener(|this, on: &bool, _, cx| {
                                    this.set_agent_ready(*on, cx);
                                })),
                        )
                        .children(d.allowed_by.as_ref().map(|by| {
                            div()
                                .text_size(text::SMALL)
                                .text_color(theme.muted_foreground)
                                .child(allowed_by_line(by))
                        })),
                )
                .children((labelled && d.agent_ready == Some(false)).then(|| {
                    div()
                        .text_size(text::SMALL)
                        .text_color(theme.muted_foreground)
                        .child(
                            "Labelled, but not allowed for this repository and folder. Switch \
                             it on to allow it.",
                        )
                })),
        );
        col = col.child(self.render_repo(d, window, cx));

        col = col.child(
            pulsing(&self.pulses, "result-cards", &theme, div()).child(
                Checkbox::new("result-cards")
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label("Result cards")
                    .checked(d.result_cards)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_result_cards(*checked, cx);
                    })),
            ),
        );

        let mut labels = pulsing(&self.pulses, "labels", &theme, div())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS);
        for l in &t.labels {
            let name = l.clone();
            labels = labels.child(
                div()
                    .id(SharedString::from(format!("label-{l}")))
                    .h(HIT_TARGET)
                    .flex()
                    .items_center()
                    .px(space::SM)
                    .rounded(radius::SM)
                    .bg(theme.secondary)
                    .text_size(text::SMALL)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.remove_label(&name, cx);
                    }))
                    .child(format!("{l} x")),
            );
        }
        col = col
            .child(labels)
            .child(div().w(px(150.0)).child(Input::new(&self.label)));

        let groups: [(&'static str, Vec<String>); 5] = [
            ("Blocks", t.blocks.iter().map(ToString::to_string).collect()),
            ("Blocked by", rel.blocked_by),
            ("Parent", t.parent.iter().map(ToString::to_string).collect()),
            ("Children", rel.children),
            (
                "Found from",
                t.discovered_from.iter().map(ToString::to_string).collect(),
            ),
        ];
        for (label, ids) in groups {
            if ids.is_empty() {
                continue;
            }
            let mut r = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(space::XS)
                .child(
                    div()
                        .w(px(70.0))
                        .flex_none()
                        .text_size(text::SMALL)
                        .text_color(theme.muted_foreground)
                        .child(label),
                );
            for id in ids {
                r = r.child(self.relation_link(label, &id, cx));
            }
            col = col.child(r);
        }

        col = col.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(space::XS)
                .child(
                    Button::new("start-session")
                        .small()
                        .h(HIT_TARGET)
                        .primary()
                        .label("Start Session")
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.start_session(cx)),
                        ),
                )
                .child(
                    Button::new("working-doc")
                        .small()
                        .h(HIT_TARGET)
                        .ghost()
                        .label(if d.doc.is_some() {
                            "Working Doc"
                        } else {
                            "Create Working Doc"
                        })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            let create = this.detail.as_ref().is_some_and(|d| d.doc.is_none());
                            this.open_working_doc(create, cx);
                        })),
                )
                .children(match &d.doc {
                    Some(WorkingDoc::File {
                        path,
                        kind: DocKind::Html,
                    }) => {
                        let path = path.clone();
                        Some(
                            Button::new("working-doc-source")
                                .small()
                                .h(HIT_TARGET)
                                .ghost()
                                .label("Open as file")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.open_doc_as_file(&path, cx)
                                })),
                        )
                    }
                    _ => None,
                })
                .child(
                    Button::new("open-editor")
                        .small()
                        .h(HIT_TARGET)
                        .ghost()
                        .label("Open in editor")
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.open_in_editor(cx)),
                        ),
                ),
        );
        if let Some(e) = &d.error {
            col = col.child(
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.danger)
                    .child(e.clone()),
            );
        }

        let subject = Subject::Ticket(d.id.to_string());
        if let Some(total) = self.area.read(cx).usage_totals().get(&subject).cloned() {
            let toggle = cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(d) = &mut this.detail {
                    d.usage_open = !d.usage_open;
                }
                cx.notify();
            });
            col = col.child(usage_line(
                "detail-usage",
                &subject,
                &total,
                None,
                d.usage_open,
                toggle,
                window,
                cx,
            ));
        }

        col = col.child(d.timeline.clone());

        let sessions = sessions_for(&self.snapshot.sessions, &d.id.to_string());
        if !sessions.is_empty() {
            let mut s = div()
                .flex()
                .flex_col()
                .gap(space::XS)
                .child(heading("Sessions", &theme));
            for rec in sessions.iter().take(5) {
                let state = match rec.state {
                    SessionState::Starting => "starting",
                    SessionState::Running => "running",
                    SessionState::Ended => "ended",
                };
                s = s.child(
                    div()
                        .text_size(text::SMALL)
                        .text_color(theme.muted_foreground)
                        .when(rec.state == SessionState::Ended, |d| {
                            d.opacity(QUIET_OPACITY)
                        })
                        .child(format!(
                            "{state}, started {}",
                            format_unix(rec.started_at.unix_timestamp())
                        )),
                );
            }
            col = col.child(s);
        }

        if !d.body.blocks.is_empty() {
            let mut r = DocRender {
                theme: &theme,
                id: "detail-body",
                link_clicked: Rc::default(),
                on_action: None,
                on_link: None,
                on_diagram: None,
                editing: None,
                dir: d.path.parent(),
                selectable: false,
            };
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(heading("Description", &theme))
                    .child(render_doc(&d.body, &mut r)),
            );
        }

        let mut comments = pulsing(&self.pulses, "comments", &theme, div())
            .flex()
            .flex_col()
            .gap(space::SM)
            .child(heading("Comments", &theme));
        let skip = t.comments.len().saturating_sub(COMMENTS_SHOWN);
        for c in t.comments.iter().skip(skip) {
            comments = comments.child(
                div()
                    .text_size(text::BODY)
                    .child(
                        div()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{}, {}",
                                c.author,
                                format_unix(c.at.unix_timestamp())
                            )),
                    )
                    .child(c.text.clone()),
            );
        }
        col = col.child(comments).child(Input::new(&self.comment));

        let detail = div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::SM)
                    .px(space::SM)
                    .py(space::XS)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("detail-back")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Back")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.close_detail(cx)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(text::SMALL)
                            .font_family(theme.mono_font_family.clone())
                            .child(d.id.to_string()),
                    ),
            )
            .child(col.overflow_y_scrollbar().scroll_bounce(true));
        wipe_in(SharedString::from(format!("detail-{}", d.id)), detail).into_any_element()
    }

    /// A Ticket ID in the detail: clickable when the index knows it.
    fn relation_link(&self, kind: &str, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let known = self
            .snapshot
            .tickets
            .iter()
            .any(|k| k.id.to_string().eq_ignore_ascii_case(id));
        if !known {
            return div()
                .px(space::XS)
                .text_size(text::BODY)
                .text_color(theme.muted_foreground)
                .child(id.to_owned())
                .into_any_element();
        }
        let name = id.to_owned();
        hit_box()
            .id(SharedString::from(format!("rel-{kind}-{id}")))
            .px(space::XS)
            .rounded(radius::SM)
            .cursor_pointer()
            .text_size(text::BODY)
            .text_color(theme.primary)
            .hover(|s| s.bg(theme.list_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_detail(&name, cx);
            }))
            .child(id.to_owned())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_text_drops_the_comments_section() {
        assert_eq!(
            body_text("Text\n\nmore\n\n## Comments\n- x\n"),
            "Text\n\nmore"
        );
        assert_eq!(body_text("\n"), "");
        assert_eq!(body_text("only"), "only");
        assert_eq!(body_text("## Comments\n- x\n"), "");
    }

    #[test]
    fn open_command_names_the_platform_opener() {
        let (program, args) = open_command(Path::new("t/kiln-1.md"));
        let expected = if cfg!(windows) {
            "cmd"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        assert_eq!(program, expected);
        assert_eq!(args.last().map(String::as_str), Some("t/kiln-1.md"));
    }
}
