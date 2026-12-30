//! The ticket sidebar (6.1): a light list of Tickets (Todo, In Progress, Done), a
//! quick-create line and a detail view with short comments. Data comes from the SQLite index
//! (loaded off the UI thread) and is refreshed when the `tickets/` watcher, a poll of Session
//! events or one of our own writes says something changed. All writes go through `kiln-core`.
//! The grouping logic lives in [`crate::tickets_model`].

use crate::terminal_area::AreaEvent;
use crate::terminal_area::TerminalArea;
use crate::tickets_model::Item;
use crate::tickets_model::Snapshot;
use crate::ui::Pulses;
use crate::ui::paint_probe;
use crate::writes::QUIT_LIMIT;
use crate::writes::Writes;
use detail::Detail;
use gpui::App;
use gpui::Context;
use gpui::Entity;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::IntoElement;
use gpui::KeyBinding;
use gpui::Pixels;
use gpui::Render;
use gpui::Subscription;
use gpui::UniformListScrollHandle;
use gpui::Window;
use gpui::actions;
use gpui::div;
use gpui::prelude::*;
use gpui::px;
use gpui_component::ActiveTheme;
use gpui_component::input::Escape as InputEscape;
use gpui_component::input::InputState;
use kiln_core::Dirs;
use kiln_core::Workspace;
use std::time::Duration;

mod detail;
mod detail_view;
mod edits;
mod list;
mod open;
mod repo;

pub(crate) use open::open_in_default_app;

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

pub struct TicketsSidebar {
    ws: Workspace,
    dirs: Dirs,
    area: Entity<TerminalArea>,
    list_state: list::State,
    snapshot: Snapshot,
    items: Vec<Item>,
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
    repo_state: repo::State,
    scroll_to_selected: bool,
    /// Input values to set at the next render (setting one needs the window).
    pending_values: Vec<(Entity<InputState>, String)>,
    focus_request: Option<FocusTarget>,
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
        Self::watch_inputs(
            [&quick, &filter, &title, &comment, &label, &reason],
            &mut subs,
            window,
            cx,
        );
        subs.push(cx.subscribe(&area, Self::area_event));
        subs.push(cx.on_app_quit(|this: &mut Self, _| {
            this.writes.drain(QUIT_LIMIT);
            std::future::ready(())
        }));
        let mut this = Self {
            list_state: list::State::new(&ws, retention_days),
            ws,
            dirs,
            area,
            snapshot: Snapshot::default(),
            items: Vec::new(),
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
            repo_state: repo::State::default(),
            scroll_to_selected: false,
            pending_values: Vec::new(),
            focus_request: None,
            _subs: subs,
        };
        this.start_watching(cx);
        this.refresh(cx);
        this
    }

    fn area_event(&mut self, area: Entity<TerminalArea>, ev: &AreaEvent, cx: &mut Context<Self>) {
        match ev {
            AreaEvent::TicketsChanged => self.tickets_changed(cx),
            AreaEvent::SessionsChanged => self.sessions_changed(&area, cx),
            AreaEvent::OpenTicket(id) => self.open_from_area(id, cx),
            AreaEvent::UsageRead => cx.notify(),
            AreaEvent::ShowDiff
            | AreaEvent::AskingToQuit
            | AreaEvent::ShowCard(_)
            | AreaEvent::ShowInbox
            | AreaEvent::HideWarnings(_)
            | AreaEvent::ShowSessionCard(_)
            | AreaEvent::FocusSessionBar(_)
            | AreaEvent::OpenStartBox(_)
            | AreaEvent::TogglePlan
            | AreaEvent::AddAccount
            | AreaEvent::FirstAccountBack(_)
            | AreaEvent::Folders(_)
            | AreaEvent::StatusBarText(_)
            | AreaEvent::BarChoice(_) => {}
        }
    }
}

impl Focusable for TicketsSidebar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

impl Render for TicketsSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending(window, cx);
        self.reveal_selected();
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
            .on_action(cx.listener(|this, _: &InputEscape, _, cx| this.escape(cx)))
            .child(body)
            .child(paint_probe("sidebar"));
        root = root.children(self.render_saving(cx));
        root = root.children(self.render_notice(cx));
        root
    }
}
