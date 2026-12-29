//! Windows: syncing, focus, detaching, dragging and drop targets.

use super::*;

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

/// Default size of a detached window.
const DETACHED_SIZE: (f32, f32) = (800.0, 520.0);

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
    let place = area.update(cx, |a, _| a.window_state.open_at.remove(&id));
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
    let kept = area.update(cx, |a, _| a.window_state.kept_bounds.remove(&id));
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

#[derive(Default)]
pub(super) struct State {
    /// OS windows of detached windows (the main one is owned by the app root).
    pub(super) handles: HashMap<WindowId, AnyWindowHandle>,
    /// Detached windows whose OS window is being opened.
    pub(super) opening: HashSet<WindowId>,
    /// Where the detached windows were when Kiln's windows closed.
    pub(super) kept_bounds: HashMap<WindowId, WindowBounds>,
    /// Where to open the OS window of a tab dragged out, in screen units.
    pub(super) open_at: HashMap<WindowId, (Point<f32>, Option<Size<Pixels>>)>,
    /// Windows in the order they were last active: a stand-in for their stacking order.
    pub(super) recent: Vec<WindowId>,
    /// Where the tab being dragged would land.
    pub(super) drop_preview: Option<DropTarget>,
}

impl TerminalArea {
    /// Brings the window holding `id` to the front.
    pub(crate) fn raise_window_of(&self, id: TerminalId, cx: &mut Context<Self>) {
        self.raise_window(self.windows.window_of(id), cx);
    }

    /// Brings the window `shown_in` to the front.
    ///
    /// At `let handle = handle.or_else(||`: The main window is the only one not held here.
    pub(crate) fn raise_window(&self, shown_in: Option<WindowId>, cx: &mut Context<Self>) {
        let handle = shown_in.and_then(|w| self.window_state.handles.get(&w).copied());
        let detached: Vec<AnyWindowHandle> = self.window_state.handles.values().copied().collect();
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

    /// At `if active.is_some_and(|id| self.asked_about(id))`: The question about closing that
    /// terminal keeps the keyboard.
    pub(crate) fn focus_active(&mut self, cx: &mut Context<Self>) {
        self.focus_front(self.windows.focused(), cx);
    }

    /// Gives the keyboard to the tab in front of `window`, unless its close is being asked about.
    pub(crate) fn focus_front(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let active = self.active_terminal(window);
        if active.is_some_and(|id| self.asked_about(id)) {
            return;
        }
        if let Some(view) = active.and_then(|id| self.views.get(&id)) {
            view.update(cx, |v, cx| v.request_focus(cx));
        }
        if let Some(view) = active.and_then(|id| self.files.get(&id)) {
            view.update(cx, |v, cx| v.request_focus(cx));
        }
        if let Some(view) = active.and_then(|id| self.graphs.get(&id)) {
            view.update(cx, |v, cx| v.request_focus(cx));
        }
    }

    /// Whether the keyboard of `window`, which shows `here`, is still in a view that has moved to
    /// another window, where no key would reach this one.
    pub(crate) fn focus_moved_away(&self, here: WindowId, window: &Window, cx: &App) -> bool {
        fn held<V: Focusable>(
            views: &HashMap<TerminalId, Entity<V>>,
            gone: impl Fn(TerminalId) -> bool,
            window: &Window,
            cx: &App,
        ) -> bool {
            views
                .iter()
                .any(|(id, v)| gone(*id) && v.focus_handle(cx).contains_focused(window, cx))
        }
        let gone = |id| self.windows.window_of(id).is_some_and(|w| w != here);
        held(&self.views, gone, window, cx)
            || held(&self.files, gone, window, cx)
            || held(&self.docs, gone, window, cx)
            || held(&self.diffs, gone, window, cx)
            || held(&self.graphs, gone, window, cx)
            || held(&self.browser_panels, gone, window, cx)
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
            .window_state
            .handles
            .keys()
            .filter(|id| !wanted.contains(id))
            .copied()
            .collect();
        for id in gone {
            if let Some(handle) = self.window_state.handles.remove(&id) {
                self.set_window_active(id, false);
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
            }
        }
        for id in wanted {
            if id == MAIN_WINDOW
                || self.window_state.handles.contains_key(&id)
                || !self.window_state.opening.insert(id)
            {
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
        self.window_state.opening.remove(&id);
        let Some(h) = handle else { return };
        if self.hidden {
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            });
        } else {
            self.window_state.handles.insert(id, h);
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
        self.window_state.drop_preview = None;
        self.detail_ticket = None;
        self.notifications.no_window_active();
        self.window_state.recent.clear();
        self.pane_bounds.borrow_mut().clear();
        for (id, handle) in std::mem::take(&mut self.window_state.handles) {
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
                        a.window_state.kept_bounds.insert(id, bounds);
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
        self.window_state.handles.remove(&id);
        self.set_window_active(id, false);
        self.window_state.recent.retain(|w| *w != id);
        self.pane_bounds.borrow_mut().retain(|k, _| k.0 != id);
        let moved = self.windows.close_window(id);
        if !moved.is_empty() {
            self.set_notice(
                format!("Re-docked {} tab(s) into the main window", moved.len()),
                cx,
            );
        }
        self.after_change(cx);
    }

    pub fn window_activated(&mut self, id: WindowId) {
        self.windows.set_focused(id);
        self.window_state.recent.retain(|w| *w != id);
        self.window_state.recent.insert(0, id);
    }

    pub fn pane_bounds(&self) -> PaneBounds {
        Rc::clone(&self.pane_bounds)
    }

    pub fn drop_preview(&self) -> Option<DropTarget> {
        self.window_state.drop_preview
    }

    pub fn set_drop_preview(&mut self, target: Option<DropTarget>, cx: &mut Context<Self>) {
        if self.window_state.drop_preview != target {
            self.window_state.drop_preview = target;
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
        let detached: Vec<AnyWindowHandle> = self.window_state.handles.values().copied().collect();
        let mut order = self.window_state.recent.clone();
        order.extend(self.windows.ids());
        let stack = cx.window_stack().unwrap_or_default();
        let mut rects: Vec<(WindowId, Rect, AnyWindowHandle, f32)> = Vec::new();
        for id in order {
            if id == source.window || rects.iter().any(|r| r.0 == id) {
                continue;
            }
            let handle = self.window_state.handles.get(&id).copied().or_else(|| {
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
        self.window_state.drop_preview = None;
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
        self.window_state.drop_preview = None;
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
            self.window_state.open_at.insert(id, (screen, None));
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
        let handle = self.window_state.handles.remove(&id)?;
        let dims = handle.update(cx, |_, w, _| w.viewport_size()).ok();
        self.window_state.open_at.insert(id, (to, dims));
        self.set_window_active(id, false);
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
        self.after_change(cx);
        Some(id)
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
            graph: None,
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
    pub(super) fn open_window_or_main(&self, window: WindowId) -> WindowId {
        if self.windows.contains(window) {
            window
        } else {
            MAIN_WINDOW
        }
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
            self.set_notice("That tab is already alone in its window".to_string(), cx);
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
