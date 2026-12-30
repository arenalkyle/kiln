use super::FocusTarget;
use super::ROW_HEIGHT;
use super::TicketsSidebar;
use super::WATCH_CHECK;
use super::detail_view::chip;
use super::open::load_snapshot;
use super::{ListDown, ListOpen, ListUp};
use crate::motion::IconSwap;
use crate::motion::busy_after;
use crate::motion::pulse;
use crate::tickets_model::Badge;
use crate::tickets_model::BuildOptions;
use crate::tickets_model::Group;
use crate::tickets_model::Groups;
use crate::tickets_model::Item;
use crate::tickets_model::Snapshot;
use crate::tickets_model::build;
use crate::tickets_model::chips;
use crate::tickets_model::flatten;
use crate::tickets_model::move_selection;
use crate::tickets_model::parse_quick_create;
use crate::tokens::radius;
use crate::tokens::space;
use crate::tokens::text;
use gpui::AnyElement;
use gpui::ClickEvent;
use gpui::Context;
use gpui::Entity;
use gpui::FontWeight;
use gpui::IntoElement;
use gpui::SharedString;
use gpui::div;
use gpui::prelude::*;
use gpui::uniform_list;
use gpui_component::ActiveTheme;
use gpui_component::IconName;
use gpui_component::input::Input;
use gpui_component::input::InputEvent;
use gpui_component::input::InputState;
use kiln_core::index::Index;
use kiln_core::index::IndexService;
use kiln_core::session::SessionRecord;
use kiln_core::ticket::Priority;
use kiln_core::ticket::State as TicketState;
use kiln_core::ticket::TicketId;
use kiln_core::ticket::allow_agent_ready;
use kiln_core::ticket::create_ticket_with;
use kiln_core::ticket::is_agent_ready_label;
use kiln_core::ticket::now_utc;
use std::ops::Range;
use std::sync::atomic::Ordering;

use crate::terminal_area::TerminalArea;
use gpui::ScrollStrategy;
use gpui::Subscription;
use gpui::Window;
use kiln_core::Workspace;
use kiln_core::session::workspace_key_of;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub(super) struct State {
    pub(super) ws_key: String,
    pub(super) retention_days: u32,
    pub(super) groups: Groups,
    pub(super) collapsed: HashSet<Group>,
    pub(super) show_all_done: bool,
    pub(super) loading: bool,
    pub(super) reload: bool,
    pub(super) loaded_once: bool,
    pub(super) dirty: Arc<AtomicBool>,
    /// Keeps the `tickets/` watcher alive.
    pub(super) service: Option<IndexService>,
}

impl State {
    pub(super) fn new(ws: &Workspace, retention_days: u32) -> Self {
        Self {
            ws_key: workspace_key_of(ws),
            retention_days,
            groups: Groups::default(),
            collapsed: HashSet::new(),
            show_all_done: false,
            loading: false,
            reload: false,
            loaded_once: false,
            dirty: Arc::new(AtomicBool::new(false)),
            service: None,
        }
    }
}

impl TicketsSidebar {
    pub(super) fn watch_inputs(
        inputs: [&Entity<InputState>; 6],
        subs: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for state in inputs {
            subs.push(cx.subscribe_in(
                state,
                window,
                |this: &mut Self, input, ev: &InputEvent, _, cx| this.input_event(input, ev, cx),
            ));
        }
    }

    pub(super) fn tickets_changed(&mut self, cx: &mut Context<Self>) {
        // An approval of agent-ready changes no Ticket, so the snapshot misses it.
        self.refresh_ghost(cx);
        self.refresh(cx);
    }

    pub(super) fn sessions_changed(&mut self, area: &Entity<TerminalArea>, cx: &mut Context<Self>) {
        let all = area.read(cx).sessions().to_vec();
        self.set_sessions(&all, cx);
    }

    pub(super) fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    }

    pub(super) fn reveal_selected(&mut self) {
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
    }

    pub(super) fn render_notice(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        self.notice.as_ref().map(|n| {
            div()
                .flex_none()
                .px(space::SM)
                .py(space::XS)
                .text_size(text::SMALL)
                .text_color(cx.theme().danger)
                .border_t_1()
                .border_color(cx.theme().border)
                .child(n.clone())
        })
    }

    /// Starts the `tickets/` watcher (off the UI thread: its first sync reads every file) and the
    /// light loop that turns its flag into a refresh.
    pub(super) fn start_watching(&mut self, cx: &mut Context<Self>) {
        let (ws, dirs, dirty) = (
            self.ws.clone(),
            self.dirs.clone(),
            self.list_state.dirty.clone(),
        );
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
                Ok(service) => this.list_state.service = Some(service),
                Err(e) => {
                    this.notice = Some(format!("Not watching ticket files: {e}"));
                    cx.notify();
                }
            });
            loop {
                cx.background_executor().timer(WATCH_CHECK).await;
                let Ok(flagged) = this.update(cx, |this, _| {
                    this.list_state.dirty.swap(false, Ordering::Relaxed)
                }) else {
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
        if self.list_state.retention_days != days {
            self.list_state.retention_days = days;
            self.regroup(cx);
        }
    }

    /// Re-reads the index (syncing it first) on a background thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.list_state.loading {
            self.list_state.reload = true;
            return;
        }
        self.list_state.loading = true;
        let (ws, dirs, key) = (
            self.ws.clone(),
            self.dirs.clone(),
            self.list_state.ws_key.clone(),
        );
        cx.spawn(async move |this, cx| {
            let snap = cx
                .background_executor()
                .spawn(async move { load_snapshot(&ws, &dirs, &key).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| this.apply_snapshot(snap, cx));
        })
        .detach();
    }

    pub(super) fn apply_snapshot(
        &mut self,
        snap: Result<Snapshot, String>,
        cx: &mut Context<Self>,
    ) {
        self.list_state.loading = false;
        self.list_state.loaded_once = true;
        match snap {
            Ok(snap) => {
                self.notice = None;
                if snap.tickets != self.snapshot.tickets
                    || snap.edges != self.snapshot.edges
                    || snap.sessions != self.snapshot.sessions
                {
                    self.snapshot = snap;
                    self.regroup(cx);
                }
                // Every time: the body, with its criteria, is not in the index.
                self.reload_detail(cx);
            }
            Err(e) => self.notice = Some(format!("Could not read the ticket index: {e}")),
        }
        cx.notify();
        if std::mem::take(&mut self.list_state.reload) {
            self.refresh(cx);
        }
    }

    pub(super) fn set_sessions(&mut self, all: &[SessionRecord], cx: &mut Context<Self>) {
        let own: Vec<SessionRecord> = all
            .iter()
            .filter(|s| s.workspace == self.list_state.ws_key)
            .cloned()
            .collect();
        if own != self.snapshot.sessions {
            self.snapshot.sessions = own;
            self.regroup(cx);
        }
    }

    pub(super) fn regroup(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value().to_string();
        self.list_state.groups = build(
            &self.snapshot,
            &BuildOptions {
                filter: &filter,
                retention_days: self.list_state.retention_days,
                show_all_done: self.list_state.show_all_done,
                now: now_utc().unix_timestamp(),
            },
        );
        self.items = flatten(
            &self.list_state.groups,
            &self.list_state.collapsed,
            self.list_state.show_all_done,
        );
        cx.notify();
    }

    pub fn groups(&self) -> &Groups {
        &self.list_state.groups
    }

    pub fn loaded(&self) -> bool {
        self.list_state.loaded_once && !self.list_state.loading
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Whether the row for `id` shows the running-Session dot.
    pub fn row_running(&self, id: &str) -> bool {
        Group::ALL.iter().any(|g| {
            self.list_state
                .groups
                .rows(*g)
                .iter()
                .any(|r| r.id.eq_ignore_ascii_case(id) && r.running)
        })
    }

    pub(super) fn input_event(
        &mut self,
        input: &Entity<InputState>,
        ev: &InputEvent,
        cx: &mut Context<Self>,
    ) {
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
                    self.set_state(TicketState::Done, Some(text), cx);
                }
            }
            _ => {}
        }
    }

    pub(super) fn select_first(&mut self) {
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

    pub(super) fn move_by(&mut self, delta: i32, cx: &mut Context<Self>) {
        if let Some(ix) = move_selection(&self.items, self.selected.as_deref(), delta)
            && let Some(Item::Row(r)) = self.items.get(ix)
        {
            self.selected = Some(r.id.clone());
            self.scroll_to_selected = true;
            cx.notify();
        }
    }

    pub(super) fn toggle_group(&mut self, group: Group, cx: &mut Context<Self>) {
        if !self.list_state.collapsed.remove(&group) {
            self.list_state.collapsed.insert(group);
        }
        self.regroup(cx);
    }

    pub fn set_show_all_done(&mut self, on: bool, cx: &mut Context<Self>) {
        self.list_state.show_all_done = on;
        self.regroup(cx);
    }

    pub(super) fn set_input(&mut self, input: &Entity<InputState>, value: &str) {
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
    /// At `this.list_state.collapsed.clear();`: A collapsed group would hide the new row.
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
                    this.list_state.collapsed.clear();
                    this.refresh(cx);
                }
                Err(e) => this.notice = Some(format!("Could not create the ticket: {e}")),
            },
        );
    }

    pub(super) fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.items.len();
        let empty = count == 0 && self.list_state.loaded_once;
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
                    .child(if !self.list_state.loaded_once {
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

    pub(super) fn render_item(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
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
}
