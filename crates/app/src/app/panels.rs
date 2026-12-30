use std::cell::Cell;
use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, Stateful, Window, div, prelude::*, px,
};
use gpui_component::ActiveTheme;
use kiln_core::Dirs;
#[cfg(test)]
use kiln_core::settings::PanelSides;
use kiln_core::settings::Side;
use kiln_core::ui_state::{
    PanelWidths, SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MIN_WIDTH, load_panel_order, save_panel_order,
};

use super::{AppView, DIVIDER_STRETCH};
use crate::diff_sidebar::DiffSidebar;
use crate::motion::{rubber_clamp, settle, wipe_in_from_side};
use crate::panel_sides::{
    Column, Columns, Panel, Share, arrange, closed, dragged, dragged_width, even, fits, full_page,
    limit, opened, opening_order,
};
use crate::ui::{paint_probe, screen};

const KEY_STEP: f32 = 16.0;

pub(super) struct State {
    pub(super) panel_widths: PanelWidths,
    pub(super) drag: Option<Drag>,
    pub(super) handle_focus: [FocusHandle; 6],
    /// Tickets, diff, Todo, Ghosts, Plan and Settings, the one opened longest ago first.
    pub(super) panel_order: Vec<Panel>,
    /// What holds each of them, by [`slot`], to see whether one that gives way has the keyboard.
    pub(super) panel_focus: [FocusHandle; 6],
    /// Keeps the Settings column from giving way.
    pub(super) settings_unsaved: bool,
    /// The panels drawn last.
    pub(super) drawn_panels: Vec<Panel>,
    /// The main window's width as last drawn; endless before that.
    pub(super) window_width: f32,
    /// The Session bar's width as last drawn.
    pub(super) bar_width: Rc<Cell<f32>>,
}

impl State {
    pub(super) fn new(dirs: &Dirs, cx: &mut Context<AppView>) -> Self {
        let panel_order = opening_order(&load_panel_order(dirs));
        let panel_widths = PanelWidths::load(dirs);
        Self {
            panel_widths,
            drag: None,
            handle_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            panel_order,
            panel_focus: std::array::from_fn(|_| cx.focus_handle()),
            settings_unsaved: false,
            drawn_panels: Vec::new(),
            window_width: f32::INFINITY,
            bar_width: Rc::new(Cell::new(0.0)),
        }
    }
}

pub(super) struct Drag {
    pub(super) panel: Panel,
    pub(super) over: f32,
}

fn place(columns: &Columns, panel: Panel) -> Option<(Side, f32, Option<Panel>)> {
    [Side::Left, Side::Right].into_iter().find_map(|side| {
        let list = columns.side(side);
        let at = list.iter().position(|c| c.panel == panel)?;
        let outer = list[..at].iter().map(|c| c.width + c.panel.divider()).sum();
        Some((side, outer, list.get(at + 1).map(|c| c.panel)))
    })
}

/// Where a panel's focus handle is in `AppView::panel_focus`.
pub(super) fn slot(panel: Panel) -> usize {
    match panel {
        Panel::Diff => 1,
        Panel::Todo => 2,
        Panel::Ghosts => 3,
        Panel::Settings => 4,
        Panel::Plan => 5,
        _ => 0,
    }
}

impl AppView {
    pub fn diff_panel(&self) -> Option<&Entity<DiffSidebar>> {
        self.diff_panel.as_ref()
    }

    /// At `let _ = self.diff_state.save(&self.dirs);`: A convenience only: a failed write loses the
    /// remembered state.
    pub fn set_diff_panel_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if !collapsed {
            self.bump(Panel::Diff, cx);
        }
        if self.diff_state.collapsed != collapsed {
            let present = self.diff_panel.is_some();
            if present {
                self.reshare(Panel::Diff, !collapsed);
            }
            self.diff_state.collapsed = collapsed;
            let _ = self.diff_state.save(&self.dirs);
            if let Some(p) = &self.diff_panel {
                p.update(cx, |p, cx| p.set_visible(!collapsed, cx));
            }
            if present {
                self.save_widths(cx);
            }
            cx.notify();
        }
    }

    pub fn toggle_diff_panel(&mut self, cx: &mut Context<Self>) {
        self.set_diff_panel_collapsed(self.shown(Panel::Diff), cx);
    }

    /// Makes `panel` the newest, so that another gives way to it in a narrow window.
    pub(super) fn bump(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if self.panels.panel_order.last() == Some(&panel) {
            return;
        }
        self.panels.panel_order.retain(|p| *p != panel);
        self.panels.panel_order.push(panel);
        let names: Vec<_> = self.panels.panel_order.iter().map(|p| p.name()).collect();
        let _ = save_panel_order(&self.dirs, &names);
        cx.notify();
    }

    fn is_open(&self, panel: Panel) -> bool {
        match panel {
            Panel::Tickets => self.sidebar.is_some() && !self.sidebar_state.collapsed,
            Panel::Diff => self.diff_panel.is_some() && !self.diff_state.collapsed,
            Panel::Todo => self.todo_panel.is_some() && self.todo_open,
            Panel::Ghosts => self.ghosts_panel.is_some() && self.ghosts_open,
            Panel::Plan => self.plan_panel.is_some() && self.plan_open,
            Panel::Settings => self.settings_view.is_some() && !self.no_room_for_settings(),
            Panel::Sessions => false,
        }
    }

    pub(super) fn no_room_for_settings(&self) -> bool {
        full_page(self.panels.window_width, self.bar().unwrap_or(0.0))
    }

    /// Whether Settings takes the whole window; a question in or above the terminals shows them.
    pub(super) fn settings_full_page(&self, cx: &App) -> bool {
        self.settings_view.is_some()
            && self.no_room_for_settings()
            && !self.terminals.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.asking_to_quit() || a.asking_unsaved_in_main(cx)
            })
    }

    fn share_of(&self, panel: Panel) -> Share {
        let (width, had) = self
            .panels
            .panel_widths
            .0
            .get(panel.name())
            .copied()
            .unwrap_or((SIDEBAR_DEFAULT_WIDTH, SIDEBAR_DEFAULT_WIDTH));
        Share { width, had }
    }

    fn open_shares(&self) -> Vec<(Panel, Share)> {
        let mut order = self.panels.panel_order.clone();
        if self.panels.settings_unsaved {
            order.sort_by_key(|&panel| panel == Panel::Settings);
        }
        order
            .into_iter()
            .filter(|&panel| self.is_open(panel))
            .map(|panel| (panel, self.share_of(panel)))
            .collect()
    }

    fn shown_shares(&self, columns: &Columns) -> Vec<(Panel, Share)> {
        let mut shares = self.open_shares();
        shares.retain(|(panel, _)| columns.contains(*panel));
        shares
    }

    fn keep(&mut self, shares: &[(Panel, Share)]) {
        for (panel, share) in shares {
            let pair = (share.width, share.had);
            self.panels
                .panel_widths
                .0
                .insert(panel.name().to_owned(), pair);
        }
    }

    fn bar(&self) -> Option<f32> {
        self.session_bar
            .is_some()
            .then(|| self.panels.bar_width.get())
    }

    fn limit_for(&self, panels: usize) -> f32 {
        limit(self.panels.window_width, self.bar().unwrap_or(0.0), panels)
    }

    pub(super) fn reshare(&mut self, panel: Panel, open: bool) {
        let shares = if open {
            let others = self.open_shares();
            let bar = self.bar().unwrap_or(0.0);
            let count = fits(self.panels.window_width, bar, others.len() + 1);
            let saved = self.share_of(panel).had;
            opened(&others, panel, saved, self.limit_for(count))
        } else {
            closed(&self.shown_shares(&self.columns()), panel)
        };
        self.keep(&shares);
    }

    pub(super) fn save_widths(&mut self, cx: &mut Context<Self>) {
        let widths = self.panels.panel_widths.clone();
        let Some(turn) = self.writes.begin("panel-widths", &format!("{widths:?}")) else {
            return;
        };
        let id = turn.id;
        let dirs = self.dirs.clone();
        let job = cx.background_spawn(turn.run(move || widths.save(&dirs)));
        cx.spawn(async move |this, cx| {
            let _ = job.await;
            let _ = this.update(cx, |this, _| this.writes.finish(id));
        })
        .detach();
    }

    /// The columns of the main window beside the terminals.
    pub(super) fn columns(&self) -> Columns {
        arrange(
            self.panel_sides(),
            self.bar(),
            &self.open_shares(),
            self.panels.window_width,
        )
    }

    #[cfg(test)]
    pub fn settings_fills_window(&self, cx: &App) -> bool {
        self.settings_full_page(cx)
    }

    #[cfg(test)]
    pub fn columns_for_test(&self) -> Columns {
        self.columns()
    }

    #[cfg(test)]
    pub fn handle_focus_for_test(&self, panel: Panel) -> FocusHandle {
        self.panels.handle_focus[slot(panel)].clone()
    }

    /// `[panel_sides]` as if saved in Settings.
    #[cfg(test)]
    pub fn set_panel_sides(
        &mut self,
        sides: PanelSides,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.clone();
        next.panel_sides = sides;
        self.settings_saved(next, window, cx);
    }

    /// Whether `panel` is open and there is room for it.
    pub(crate) fn shown(&self, panel: Panel) -> bool {
        self.columns().contains(panel)
    }

    /// A panel closed for room is as hidden as a closed one, so it stops polling at the open rate.
    pub(super) fn sync_visible(&self, columns: &Columns, cx: &mut Context<Self>) {
        if let Some(diff) = &self.diff_panel {
            let seen = columns.contains(Panel::Diff);
            diff.update(cx, |p, cx| p.set_visible(seen, cx));
        }
        if let Some(todo) = &self.todo_panel {
            let seen = columns.contains(Panel::Todo);
            if todo.read(cx).is_visible() != seen {
                todo.update(cx, |p, cx| p.set_visible(seen, cx));
            }
        }
        self.sync_sidebar_hidden(columns, cx);
    }

    /// Tells the terminal area whether the Tickets panel is off screen, closed or out of room.
    /// Without a panel it follows the remembered collapsed state.
    pub(super) fn sync_sidebar_hidden(&self, columns: &Columns, cx: &mut Context<Self>) {
        if let Some(area) = &self.terminals {
            let hidden = match self.sidebar {
                Some(_) => !columns.contains(Panel::Tickets),
                None => self.sidebar_state.collapsed,
            };
            area.update(cx, |a, _| a.set_sidebar_hidden(hidden));
        }
    }

    /// One panel with its resize handle and border on the side of the terminals.
    pub(super) fn column(
        &self,
        column: Column,
        side: Side,
        stretch: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let width = column.width + stretch;
        let panel = column.panel;
        let parts = match panel {
            Panel::Tickets => self.tickets_column(panel, width, side, cx),
            Panel::Diff => self.diff_column(panel, width, side, cx),
            Panel::Todo => self.todo_column(panel, width, side, cx),
            Panel::Sessions => return self.sessions_column(cx),
            Panel::Ghosts => self.ghosts_column(panel, width, side, cx),
            Panel::Plan => self.plan_column(panel, width, side, cx),
            Panel::Settings => self.settings_column(panel, width, side, cx),
        };
        let Some((slot, handle)) = parts else {
            return Vec::new();
        };
        self.with_resize(panel, slot, handle, side, cx)
    }

    fn slot_box(&self, panel: Panel, width: f32) -> Div {
        div()
            .flex_none()
            .h_full()
            .w(px(width))
            .track_focus(&self.panels.panel_focus[slot(panel)])
    }

    fn bordered_box(&self, panel: Panel, width: f32, side: Side, cx: &Context<Self>) -> Div {
        let left = side == Side::Left;
        let border = cx.theme().border;
        let slot = self.slot_box(panel, width).border_color(border);
        if left {
            slot.border_r_1()
        } else {
            slot.border_l_1()
        }
    }

    fn resize_handle(
        &self,
        id: &'static str,
        name: &'static str,
        panel: Panel,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let handle_focus = self.panels.handle_focus.get(slot(panel));
        let ring = cx.theme().ring;
        div()
            .id(id)
            .role(Role::Splitter)
            .aria_label(name)
            .when_some(handle_focus, |d, focus| d.track_focus(focus))
            .flex_none()
            .h_full()
            .w(px(panel.divider()))
            .bg(cx.theme().background)
            .focus_visible(move |d| d.bg(ring))
            .cursor_col_resize()
    }

    fn tickets_column(
        &self,
        panel: Panel,
        width: f32,
        side: Side,
        cx: &Context<Self>,
    ) -> Option<(Div, Stateful<Div>)> {
        let Some(sidebar) = &self.sidebar else {
            return None;
        };
        let handle = self
            .resize_handle("sidebar-divider", "Resize Tickets", panel, cx)
            .border_color(cx.theme().border);
        let left = side == Side::Left;
        let handle = if left {
            handle.border_l_1()
        } else {
            handle.border_r_1()
        };
        Some((self.slot_box(panel, width).child(sidebar.clone()), handle))
    }

    fn diff_column(
        &self,
        panel: Panel,
        width: f32,
        side: Side,
        cx: &Context<Self>,
    ) -> Option<(Div, Stateful<Div>)> {
        let Some(diff) = &self.diff_panel else {
            return None;
        };
        let handle = self.resize_handle("diff-divider", "Resize Diff", panel, cx);
        Some((
            self.bordered_box(panel, width, side, cx)
                .child(diff.clone()),
            handle,
        ))
    }

    fn todo_column(
        &self,
        panel: Panel,
        width: f32,
        side: Side,
        cx: &Context<Self>,
    ) -> Option<(Div, Stateful<Div>)> {
        let Some(todo) = &self.todo_panel else {
            return None;
        };
        let handle = self.resize_handle("todo-divider", "Resize Todo", panel, cx);
        Some((
            self.bordered_box(panel, width, side, cx)
                .child(todo.clone()),
            handle,
        ))
    }

    fn sessions_column(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(bar) = &self.session_bar else {
            return Vec::new();
        };
        let (seen, view) = (self.panels.bar_width.clone(), cx.entity());
        let measured = div()
            .flex_none()
            .h_full()
            .on_children_prepainted(move |bounds, _, cx| {
                let now = bounds.first().map_or(0.0, |b| b.size.width.as_f32());
                if seen.replace(now) != now {
                    let view = view.clone();
                    cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
                }
            })
            .child(bar.clone());
        vec![measured.into_any_element()]
    }

    fn ghosts_column(
        &self,
        panel: Panel,
        width: f32,
        side: Side,
        cx: &Context<Self>,
    ) -> Option<(Div, Stateful<Div>)> {
        let Some(ghosts) = &self.ghosts_panel else {
            return None;
        };
        let handle = self.resize_handle("ghosts-divider", "Resize Ghosts", panel, cx);
        Some((
            self.bordered_box(panel, width, side, cx)
                .child(ghosts.clone()),
            handle,
        ))
    }

    fn plan_column(
        &self,
        panel: Panel,
        width: f32,
        side: Side,
        cx: &Context<Self>,
    ) -> Option<(Div, Stateful<Div>)> {
        let plan = self.plan_panel.clone()?;
        let handle = self.resize_handle("plan-divider", "Resize Plan", panel, cx);
        Some((
            self.bordered_box(panel, width, side, cx).child(plan),
            handle,
        ))
    }

    fn settings_column(
        &self,
        panel: Panel,
        width: f32,
        side: Side,
        cx: &Context<Self>,
    ) -> Option<(Div, Stateful<Div>)> {
        let view = self.settings_view.clone()?;
        let handle = self.resize_handle("settings-divider", "Resize Settings", panel, cx);
        Some((
            self.bordered_box(panel, width, side, cx)
                .child(wipe_in_from_side(
                    "settings-reveal",
                    side == Side::Right,
                    view,
                )),
            handle,
        ))
    }

    fn with_resize(
        &self,
        resized: Panel,
        slot: Div,
        handle: Stateful<Div>,
        side: Side,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let left = side == Side::Left;
        let panel = slot.into_any_element();
        let handle = handle
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if ev.click_count == 2 {
                        this.share_evenly(cx);
                    } else {
                        this.panels.drag = Some(Drag {
                            panel: resized,
                            over: 0.0,
                        });
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                this.handle_key(resized, ev, cx);
            }))
            .into_any_element();
        if left {
            vec![panel, handle]
        } else {
            vec![handle, panel]
        }
    }

    pub(super) fn lay_out(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Columns, [f32; 6]) {
        let stretches = [
            Panel::Tickets,
            Panel::Diff,
            Panel::Todo,
            Panel::Ghosts,
            Panel::Settings,
            Panel::Plan,
        ]
        .map(|panel| {
            let held = self.panels.drag.as_ref().filter(|d| d.panel == panel);
            let over = held.map_or(0.0, |d| d.over);
            settle(("panel-stretch", slot(panel)), over, window, cx)
        });
        self.panels.window_width = window.viewport_size().width.as_f32();
        self.panels.settings_unsaved = self
            .settings_view
            .as_ref()
            .is_some_and(|page| page.read(cx).unsaved(cx) > 0);
        let columns = self.columns();
        let full = self.settings_full_page(cx);
        if let Some(page) = &self.settings_view {
            let column = columns.all().find(|c| c.panel == Panel::Settings);
            let drawn = full || column.is_some();
            let width = column.map_or(self.panels.window_width, |c| c.width);
            page.update(cx, |p, _| p.set_room(width, full, drawn));
        }
        let drawn: Vec<Panel> = columns.all().map(|c| c.panel).collect();
        let gave_way = self.panels.drawn_panels.iter().any(|&p| {
            !drawn.contains(&p)
                && p != Panel::Sessions
                && !(full && p == Panel::Settings)
                && (self.panels.panel_focus[slot(p)].contains_focused(window, cx)
                    || self.panels.handle_focus[slot(p)].is_focused(window))
        });
        if gave_way {
            self.focus_terminal(window, cx);
        }
        self.panels.drawn_panels = drawn;
        self.sync_visible(&columns, cx);
        (columns, stretches)
    }

    pub(super) fn main_body(
        &self,
        columns: &Columns,
        stretches: [f32; 6],
        cx: &mut Context<Self>,
    ) -> Div {
        let stretch = |list: &[Column], at: usize| {
            let own = |c: &Column| match c.panel {
                Panel::Sessions => 0.0,
                panel => stretches[slot(panel)],
            };
            own(&list[at]) - at.checked_sub(1).map_or(0.0, |outer| own(&list[outer]))
        };
        let mut body = screen(cx);
        let mut main = div().flex().flex_1().min_h_0();
        for (at, &column) in columns.left.iter().enumerate() {
            let over = stretch(&columns.left, at);
            main = main.children(self.column(column, Side::Left, over, cx));
        }
        if let Some(t) = &self.main_terminals {
            main = main.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .children(self.restore_bar.clone())
                    .child(div().flex_1().min_h_0().child(t.clone())),
            );
        }
        for (at, &column) in columns.right.iter().enumerate().rev() {
            let over = stretch(&columns.right, at);
            main = main.children(self.column(column, Side::Right, over, cx));
        }
        body = body.child(main);
        body.child(paint_probe("main"))
    }

    pub(super) fn drag_panel(
        &mut self,
        ev: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.panels.drag.as_ref().map(|d| d.panel) else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.end_drag(cx);
            return;
        }
        let columns = self.columns();
        let Some((side, outer, neighbour)) = place(&columns, panel) else {
            return;
        };
        let window_width = window.viewport_size().width.as_f32();
        let raw = dragged_width(side, ev.position.x.as_f32(), window_width, outer);
        let over = self.resize(&columns, panel, neighbour, raw);
        if let Some(drag) = &mut self.panels.drag {
            drag.over = over;
        }
        cx.notify();
    }

    fn resize(
        &mut self,
        columns: &Columns,
        panel: Panel,
        neighbour: Option<Panel>,
        raw: f32,
    ) -> f32 {
        let shown = self.shown_shares(columns);
        let limit = self.limit_for(shown.len());
        let width_of = |shares: &[(Panel, Share)]| {
            let found = shares.iter().find(|(p, _)| *p == panel);
            found.map_or(SIDEBAR_MIN_WIDTH, |(_, s)| s.width)
        };
        let most = width_of(&dragged(&shown, panel, neighbour, f32::MAX, limit));
        let (width, over) = stretched(raw, most);
        self.keep(&dragged(&shown, panel, neighbour, width, limit));
        over
    }

    pub(super) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.panels.drag.take().is_some() {
            self.save_widths(cx);
            cx.notify();
        }
    }

    fn share_evenly(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown_shares(&self.columns());
        let shares = even(&shown, self.limit_for(shown.len()));
        self.keep(&shares);
        self.save_widths(cx);
        cx.notify();
    }

    fn handle_key(&mut self, panel: Panel, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let step = match ev.keystroke.key.as_str() {
            "left" => -KEY_STEP,
            "right" => KEY_STEP,
            "enter" => {
                cx.stop_propagation();
                self.share_evenly(cx);
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let columns = self.columns();
        let Some((side, _, neighbour)) = place(&columns, panel) else {
            return;
        };
        let width = columns
            .side(side)
            .iter()
            .find(|c| c.panel == panel)
            .map_or(SIDEBAR_MIN_WIDTH, |c| c.width);
        let grow = if side == Side::Left { step } else { -step };
        self.resize(&columns, panel, neighbour, width + grow);
        self.save_widths(cx);
        cx.notify();
    }
}

/// The width to keep for a divider dragged to `raw`, and how far it stretches past it meanwhile.
/// `max` is the most the panel can take.
fn stretched(raw: f32, max: f32) -> (f32, f32) {
    let max = max.max(SIDEBAR_MIN_WIDTH);
    let width = raw.clamp(SIDEBAR_MIN_WIDTH, max);
    let stretched = rubber_clamp(raw, SIDEBAR_MIN_WIDTH, max, DIVIDER_STRETCH);
    (
        width,
        if raw.is_finite() {
            stretched - width
        } else {
            0.0
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_divider_stretches_past_its_limits_and_keeps_the_limit() {
        let stretched_freely = |raw| stretched(raw, f32::INFINITY);
        assert_eq!(stretched_freely(300.0), (300.0, 0.0));
        assert_eq!(stretched_freely(5000.0), (5000.0, 0.0));
        let (width, over) = stretched_freely(SIDEBAR_MIN_WIDTH - 50.0);
        assert_eq!(width, SIDEBAR_MIN_WIDTH);
        assert!(over < 0.0 && over > -50.0);
        let (width, over) = stretched(500.0, 400.0);
        assert_eq!(width, 400.0);
        assert!(over > 0.0, "it stretches past the terminals' room");
    }
}
