//! The terminal area of the main screen: split panes with tabs over terminals owned by
//! `kiln-core`'s [`TerminalService`]. Holds the live [`Layout`] (IDs only) and one
//! [`TerminalView`] per terminal; detaching a tab to another window (4.2) only moves a view.
//!
//! # Keymap
//!
//! Terminal key bindings use `ctrl-shift` on Windows and Linux (plain `ctrl-` is left to the
//! shell) and `cmd` on macOS. See [`KEYMAP`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, IntoElement, KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, SharedString,
    Subscription, Window, actions, canvas, div, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, Sizable};
use kiln_core::Dirs;
use kiln_core::layout::{
    Axis, Direction, LAST_LAYOUT, Layout, LayoutStore, Node, Pane, PaneId, SavedLayout, Tab,
    TabSpec,
};
use kiln_core::terminal::{GridSize, SpawnSpec, TerminalId, TerminalService, default_shell};

use crate::terminal_view::{TerminalChanged, TerminalView};

actions!(
    kiln_terminal,
    [
        NewTab, CloseTab, ClosePane, SplitRight, SplitDown, FocusLeft, FocusRight, FocusUp,
        FocusDown, NextTab, PrevTab
    ]
);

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
        action: "New tab (shell in the Workspace root)",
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
];

/// Registers the terminal key bindings. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let k = |row: usize| {
        let r = &KEYMAP[row];
        if MAC { r.mac } else { r.other }
    };
    let area = Some("TerminalArea");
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
    ]);
}

struct Drag {
    path: Vec<bool>,
    axis: Axis,
}

/// Counts for tests and `--smoke`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaSummary {
    pub panes: usize,
    pub terminals: usize,
    pub alive: usize,
}

pub struct TerminalArea {
    service: TerminalService,
    store: LayoutStore,
    layout: Layout,
    views: HashMap<TerminalId, Entity<TerminalView>>,
    subs: HashMap<TerminalId, Subscription>,
    /// Working directory of new tabs (the Workspace root).
    cwd: PathBuf,
    drag: Option<Drag>,
    split_bounds: Rc<RefCell<HashMap<Vec<bool>, Bounds<Pixels>>>>,
    name: Entity<InputState>,
    saved_names: Vec<String>,
    notice: Option<String>,
    focus: FocusHandle,
    _quit: Subscription,
}

impl TerminalArea {
    /// Creates the area and restores the `last` layout (or opens one shell tab).
    pub fn new(dirs: &Dirs, cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = LayoutStore::new(dirs);
        let service = TerminalService::new();
        let quit_service = service.clone();
        let quit = cx.on_app_quit(move |_, _| {
            quit_service.close_all();
            std::future::ready(())
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Layout name"));
        let mut this = Self {
            service,
            saved_names: store.list(),
            store,
            layout: Layout::new(),
            views: HashMap::new(),
            subs: HashMap::new(),
            cwd,
            drag: None,
            split_bounds: Rc::default(),
            name,
            notice: None,
            focus: cx.focus_handle(),
            _quit: quit,
        };
        match this.store.load(LAST_LAYOUT) {
            Ok(Some(saved)) => this.apply_saved(&saved, window, cx),
            Ok(None) => {}
            Err(e) => this.notice = Some(format!("Could not restore the last layout: {e}")),
        }
        if this.layout.terminal_ids().is_empty() {
            this.new_tab(window, cx);
        }
        this
    }

    pub fn service(&self) -> &TerminalService {
        &self.service
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn set_cwd(&mut self, cwd: PathBuf) {
        self.cwd = cwd;
    }

    pub fn summary(&self) -> AreaSummary {
        let ids = self.layout.terminal_ids();
        AreaSummary {
            panes: self.layout.pane_count(),
            terminals: ids.len(),
            alive: ids
                .iter()
                .filter(|id| self.service.get(**id).is_some_and(|t| t.is_alive()))
                .count(),
        }
    }

    pub fn terminal(&self, id: TerminalId) -> Option<kiln_core::terminal::TerminalHandle> {
        self.service.get(id)
    }

    fn default_spec(&self) -> TabSpec {
        let shell = default_shell();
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
        }
    }

    fn spawn_terminal(
        &mut self,
        spec: &TabSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let sp = SpawnSpec {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: spec.cwd.clone().or_else(|| Some(self.cwd.clone())),
            env: Vec::new(),
            size: GridSize::DEFAULT,
        };
        let id = match self.service.spawn(sp) {
            Ok(id) => id,
            Err(e) => {
                self.notice = Some(format!("Could not start a terminal: {e}"));
                return None;
            }
        };
        let handle = self.service.get(id)?;
        let view = cx.new(|cx| TerminalView::new(handle, window, cx));
        let sub = cx.subscribe(&view, |_, _, _: &TerminalChanged, cx| cx.notify());
        self.views.insert(id, view);
        self.subs.insert(id, sub);
        Some(id)
    }

    fn forget_terminal(&mut self, id: TerminalId) {
        self.views.remove(&id);
        self.subs.remove(&id);
        self.service.close(id);
    }

    fn apply_saved(&mut self, saved: &SavedLayout, window: &mut Window, cx: &mut Context<Self>) {
        let layout = Layout::instantiate(saved, |spec| self.spawn_terminal(spec, window, cx));
        self.layout = layout;
    }

    /// Persists the `last` layout, then focuses the active terminal and repaints.
    fn after_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.store.save(LAST_LAYOUT, &self.layout.to_saved()) {
            self.notice = Some(format!("Could not save the layout: {e}"));
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self
            .layout
            .pane(self.layout.focus())
            .and_then(Pane::active_tab)
            .map(|t| t.terminal);
        match active.and_then(|id| self.views.get(&id)) {
            Some(view) => view.update(cx, |v, cx| v.request_focus(cx)),
            None => window.focus(&self.focus, cx),
        }
    }

    // ---- operations ----

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self.default_spec();
        if let Some(terminal) = self.spawn_terminal(&spec, window, cx) {
            let pane = self.layout.focus();
            self.layout.add_tab(pane, Tab { terminal, spec });
            self.after_change(window, cx);
        }
    }

    pub fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let spec = self.default_spec();
        if let Some(terminal) = self.spawn_terminal(&spec, window, cx) {
            let pane = self.layout.focus();
            if self
                .layout
                .split(pane, axis, Tab { terminal, spec })
                .is_none()
            {
                self.forget_terminal(terminal);
            }
            self.after_change(window, cx);
        }
    }

    pub fn close_tab(&mut self, id: TerminalId, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout.close_tab(id) {
            self.forget_terminal(id);
            self.after_change(window, cx);
        }
    }

    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self
            .layout
            .pane(self.layout.focus())
            .and_then(Pane::active_tab)
            .map(|t| t.terminal);
        if let Some(id) = active {
            self.close_tab(id, window, cx);
        }
    }

    pub fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for id in self.layout.close_pane(self.layout.focus()) {
            self.forget_terminal(id);
        }
        self.after_change(window, cx);
    }

    /// Closes every terminal and leaves one empty pane.
    pub fn close_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for id in self.layout.terminal_ids() {
            self.forget_terminal(id);
        }
        self.layout = Layout::new();
        self.after_change(window, cx);
    }

    pub fn move_focus(&mut self, dir: Direction, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout.move_focus(dir) {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    pub fn cycle_tab(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.layout.cycle_tab(delta);
        self.after_change(window, cx);
    }

    pub fn save_layout(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        match self.store.save(name, &self.layout.to_saved()) {
            Ok(()) => {
                self.notice = Some(format!("Saved layout \"{name}\""));
                self.saved_names = self.store.list();
            }
            Err(e) => self.notice = Some(format!("Could not save the layout: {e}")),
        }
        cx.notify();
    }

    /// Closes all terminals and spawns the named layout's tabs fresh.
    pub fn load_layout(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let saved = match self.store.load(name) {
            Ok(Some(s)) => s,
            Ok(None) => {
                self.notice = Some(format!("No layout named \"{name}\""));
                cx.notify();
                return;
            }
            Err(e) => {
                self.notice = Some(format!("Could not load the layout: {e}"));
                cx.notify();
                return;
            }
        };
        for id in self.layout.terminal_ids() {
            self.forget_terminal(id);
        }
        self.apply_saved(&saved, window, cx);
        self.notice = Some(format!("Loaded layout \"{name}\""));
        self.after_change(window, cx);
    }

    // ---- divider dragging ----

    fn drag_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let Some(b) = self.split_bounds.borrow().get(&drag.path).copied() else {
            return;
        };
        let (pos, origin, extent) = match drag.axis {
            Axis::Row => (ev.position.x, b.origin.x, b.size.width),
            Axis::Column => (ev.position.y, b.origin.y, b.size.height),
        };
        if extent.as_f32() <= 1.0 {
            return;
        }
        let ratio = (pos - origin).as_f32() / extent.as_f32();
        let path = drag.path.clone();
        self.layout.set_ratio(&path, ratio);
        cx.notify();
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            if let Err(e) = self.store.save(LAST_LAYOUT, &self.layout.to_saved()) {
                self.notice = Some(format!("Could not save the layout: {e}"));
            }
            cx.notify();
        }
    }

    // ---- rendering ----

    fn tab_label(&self, tab: &Tab) -> String {
        let handle = self.service.get(tab.terminal);
        let title = handle
            .as_ref()
            .and_then(|h| h.title())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| tab.spec.title.clone());
        match handle.and_then(|h| h.exit_status()) {
            Some(code) => format!("{title} (exited {code})"),
            None => title,
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut saved = div().flex().items_center().gap_1();
        for name in self.saved_names.iter().take(8) {
            let n = name.clone();
            saved = saved.child(
                Button::new(SharedString::from(format!("layout-{name}")))
                    .small()
                    .ghost()
                    .label(name.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.load_layout(&n, window, cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("term-new-tab")
                    .small()
                    .label("New tab")
                    .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx))),
            )
            .child(
                Button::new("term-split-right")
                    .small()
                    .label("Split right")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split(Axis::Row, window, cx);
                    })),
            )
            .child(
                Button::new("term-split-down")
                    .small()
                    .label("Split down")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split(Axis::Column, window, cx);
                    })),
            )
            .child(div().flex_1().min_w_0().child(saved))
            .child(div().w(px(150.0)).child(Input::new(&self.name)))
            .child(
                Button::new("term-save-layout")
                    .small()
                    .label("Save layout")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let name = this.name.read(cx).value().to_string();
                        this.save_layout(&name, cx);
                    })),
            )
    }

    fn render_node(&self, node: &Node, path: Vec<bool>, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Node::Pane(p) => self.render_pane(p, cx),
            Node::Split(s) => {
                let row = s.axis == Axis::Row;
                let mut first_path = path.clone();
                first_path.push(false);
                let mut second_path = path.clone();
                second_path.push(true);
                let bounds = self.split_bounds.clone();
                let key = path.clone();
                let measure = canvas(
                    move |b, _, _| {
                        bounds.borrow_mut().insert(key.clone(), b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full();
                let drag_path = path.clone();
                let axis = s.axis;
                let id = SharedString::from(format!("divider-{path:?}"));
                let divider = div()
                    .id(id)
                    .flex_none()
                    .bg(cx.theme().border)
                    .when(row, |d| d.w(px(4.0)).h_full().cursor_col_resize())
                    .when(!row, |d| d.h(px(4.0)).w_full().cursor_row_resize())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.drag = Some(Drag {
                                path: drag_path.clone(),
                                axis,
                            });
                            cx.stop_propagation();
                        }),
                    );
                let first = div()
                    .flex_none()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .when(row, |d| d.w(relative(s.ratio)).h_full())
                    .when(!row, |d| d.h(relative(s.ratio)).w_full())
                    .child(self.render_node(&s.first, first_path, cx));
                let second = div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_node(&s.second, second_path, cx));
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .when(!row, |d| d.flex_col())
                    .child(measure)
                    .child(first)
                    .child(divider)
                    .child(second)
                    .into_any_element()
            }
        }
    }

    fn render_pane(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let pane_id: PaneId = pane.id;
        let focused = self.layout.focus() == pane_id;
        let theme = cx.theme().clone();
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.0))
            .overflow_hidden()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border);
        for (i, tab) in pane.tabs.iter().enumerate() {
            let active = i == pane.active;
            let terminal = tab.terminal;
            let label = self.tab_label(tab);
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("tab-{}", terminal.0)))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h_full()
                    .max_w(px(220.0))
                    .text_sm()
                    .cursor_pointer()
                    .border_r_1()
                    .border_color(theme.border)
                    .when(active, |d| d.bg(theme.background))
                    .when(!active, |d| d.text_color(theme.muted_foreground))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            this.layout.activate(terminal);
                            this.after_change(window, cx);
                        }),
                    )
                    .child(div().truncate().child(label))
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-close-{}", terminal.0)))
                            .px_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|d| d.bg(theme.border))
                            .child("x")
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                    this.close_tab(terminal, window, cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    ),
            );
        }
        let body = match pane.active_tab().and_then(|t| self.views.get(&t.terminal)) {
            Some(view) => div().size_full().child(view.clone()),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child("No terminals in this pane"),
        };
        div()
            .id(SharedString::from(format!("pane-{}", pane_id.0)))
            .size_full()
            .flex()
            .flex_col()
            .border_1()
            .border_color(if focused { theme.primary } else { theme.border })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    if this.layout.focus() != pane_id && this.layout.set_focus(pane_id) {
                        cx.notify();
                    }
                }),
            )
            .child(bar)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

impl Focusable for TerminalArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = div()
            .id("terminal-area")
            .key_context("TerminalArea")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NewTab, w, cx| this.new_tab(w, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| this.close_active_tab(w, cx)))
            .on_action(cx.listener(|this, _: &ClosePane, w, cx| this.close_pane(w, cx)))
            .on_action(cx.listener(|this, _: &SplitRight, w, cx| this.split(Axis::Row, w, cx)))
            .on_action(cx.listener(|this, _: &SplitDown, w, cx| this.split(Axis::Column, w, cx)))
            .on_action(cx.listener(|this, _: &FocusLeft, w, cx| {
                this.move_focus(Direction::Left, w, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusRight, w, cx| {
                this.move_focus(Direction::Right, w, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusUp, w, cx| {
                this.move_focus(Direction::Up, w, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusDown, w, cx| {
                this.move_focus(Direction::Down, w, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, w, cx| this.cycle_tab(1, w, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, w, cx| this.cycle_tab(-1, w, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.drag_move(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.drag_end(cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(cx))
            .child(div().flex_1().min_h_0().child(self.render_node(
                self.layout.root(),
                Vec::new(),
                cx,
            )));
        if let Some(n) = &self.notice {
            col = col.child(
                div()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(n.clone()),
            );
        }
        col
    }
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
