//! One OS window onto the terminal hub: renders that window's pane tree (split panes with
//! tabs) from [`TerminalArea`]'s [`kiln_core::windows::Windows`] model. The main window and
//! every detached window use this same view; only the toolbar differs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Bounds, Context, Div, DragMoveEvent, Entity, ExternalPaths,
    FocusHandle, Focusable, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, SharedString, Subscription, Window, anchored, canvas,
    deferred, div, img, point, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, IconName, Sizable, TITLE_BAR_HEIGHT};
use kiln_core::layout::{
    Axis, Direction, DropZone, Layout, MAX_RATIO, MIN_RATIO, Node, Pane, PaneId, clamp_ratio,
};
use kiln_core::settings::Side;
use kiln_core::terminal::{TermMode, TerminalHandle, TerminalId};
use kiln_core::windows::{MAIN_WINDOW, WindowId};

use crate::activity_feed::ActivityFeed;
use crate::app::DIVIDER_STRETCH;
use crate::browser_panel::BrowserPanel;
use crate::cards_panel::CardsPanel;
use crate::diff_view::DiffView;
use crate::doc_view::DocView;
use crate::file_view::FileView;
use crate::graph_view::GraphView;
use crate::motion::{grow, rubber_clamp, settle, wipe_in};
use crate::notifications::watch_input;
use crate::quick_open::{QuickOpen, QuickOpenAnywhere, QuickOpenEvent, QuickOpenPanel};
use crate::search_panel::{OpenSearch, SearchEvent, SearchPanel};
use crate::session_bar::{Launch, SessionBar, side_of};
use crate::terminal_area::{
    AreaEvent, ClosePane, CloseTab, DetachTab, DimmedPanes, FocusDown, FocusLeft, FocusRight,
    FocusSessionBar, FocusUp, GoToSession, MaximisePane, NewTab, NextTab, OpenStartBox, PaneBounds,
    PrevTab, RedockTab, SplitDown, SplitRight, TerminalArea, drag_source,
};
use crate::terminal_header::{PLACE_LINE, PlaceLine, place_line};
use crate::terminal_view::TerminalView;
use crate::ticker::Ticker;
use crate::tokens::{HIT_TARGET, radius, space, split_line, term, text};
use crate::waiting::pane_mark;

struct Drag {
    path: Vec<bool>,
    axis: Axis,
    /// How far, in pixels, the divider is stretched past its limit.
    over: f32,
}

/// The ratio to keep for a divider dragged to `pos` of a split `extent` long, and how many
/// pixels it stretches past that meanwhile.
fn split_drag(pos: f32, extent: f32) -> (f32, f32) {
    let ratio = clamp_ratio(pos / extent);
    let (min, max) = (MIN_RATIO * extent, MAX_RATIO * extent);
    let over = rubber_clamp(pos, min, max, DIVIDER_STRETCH) - pos.clamp(min, max);
    (ratio, if over.is_finite() { over } else { 0.0 })
}

/// A tab (or a Session number) being dragged, and what follows the pointer.
#[derive(Clone)]
pub(crate) struct DragTab {
    terminal: TerminalId,
    label: SharedString,
    /// Where the tab was grabbed: the ghost is drawn at the pointer.
    grab: Point<Pixels>,
}

impl DragTab {
    pub(crate) fn new(terminal: TerminalId, label: SharedString) -> Self {
        Self {
            terminal,
            label,
            grab: Point::default(),
        }
    }

    /// The `on_drag` constructor.
    pub(crate) fn ghost(&self, grab: Point<Pixels>, _: &mut Window, cx: &mut App) -> Entity<Self> {
        let drag = Self {
            grab,
            ..self.clone()
        };
        cx.new(|_| drag)
    }
}

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().pl(self.grab.x).pt(self.grab.y).child(
            div()
                .px(space::SM)
                .py(space::XS)
                .max_w(px(260.0))
                .truncate()
                .rounded(radius::MD)
                .border_1()
                .border_color(theme.primary)
                .bg(theme.secondary)
                .text_color(theme.foreground)
                .text_size(text::SMALL)
                .child(self.label.clone()),
        )
    }
}

/// Everything a render needs, copied out of the hub so no borrow of it is held while building
/// elements.
struct Snap {
    layout: Layout,
    views: HashMap<TerminalId, Entity<TerminalView>>,
    docs: HashMap<TerminalId, Entity<DocView>>,
    diffs: HashMap<TerminalId, Entity<DiffView>>,
    graphs: HashMap<TerminalId, Entity<GraphView>>,
    files: HashMap<TerminalId, Entity<FileView>>,
    /// The Session browser panels that are open.
    panels: HashMap<TerminalId, Entity<BrowserPanel>>,
    focused_window: bool,
    /// The pane and zone a dragged tab would land in.
    drop: Option<(PaneId, DropZone)>,
}

pub struct TerminalWindow {
    area: Entity<TerminalArea>,
    id: WindowId,
    focus: FocusHandle,
    drag: Option<Drag>,
    cards_panel: Entity<CardsPanel>,
    ticker: Entity<Ticker>,
    feed: Entity<ActivityFeed>,
    /// The Session bar of a detached window; the main window's is at the app's far left.
    bar: Option<Entity<SessionBar>>,
    split_bounds: Rc<RefCell<HashMap<Vec<bool>, Bounds<Pixels>>>>,
    pane_bounds: PaneBounds,
    /// The tab being dragged out of or within this window.
    dragging: Option<TerminalId>,
    /// The panel, what had the keyboard before it, and its events.
    quick_open: Option<(Entity<QuickOpenPanel>, Option<FocusHandle>, Subscription)>,
    /// The search box, with the same.
    search: Option<(Entity<SearchPanel>, Option<FocusHandle>, Subscription)>,
    /// Where the press that closed the search box was.
    search_closed_at: Option<Point<Pixels>>,
    _subs: Vec<Subscription>,
}

impl TerminalWindow {
    /// At `if window.is_window_active()`: A window that opens with the keyboard sees no change.
    pub fn new(
        area: Entity<TerminalArea>,
        id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = vec![cx.observe(&area, |_, _, cx| cx.notify())];
        subs.push(
            cx.observe_window_activation(window, move |this, window, cx| {
                let active = window.is_window_active();
                this.area.update(cx, |a, cx| {
                    a.set_window_active(this.id, active);
                    if active {
                        a.window_activated(this.id);
                    }
                    a.window_switched(cx);
                });
            }),
        );
        if window.is_window_active() {
            area.update(cx, |a, _| a.set_window_active(id, true));
        }
        let cards_panel = cx.new(|cx| CardsPanel::new(area.clone(), id, cx));
        let feed = cx.new(|cx| ActivityFeed::new(area.clone(), id, cx));
        let ticker = cx.new(|cx| {
            Ticker::new(
                area.clone(),
                id,
                cards_panel.clone(),
                feed.clone(),
                window,
                cx,
            )
        });
        let bar = (id != MAIN_WINDOW).then(|| {
            cx.new(|cx| SessionBar::new(area.clone(), id, cards_panel.clone(), window, cx))
        });
        Self {
            bar,
            pane_bounds: area.read(cx).pane_bounds(),
            dragging: None,
            area,
            id,
            cards_panel,
            ticker,
            feed,
            focus: cx.focus_handle(),
            drag: None,
            split_bounds: Rc::default(),
            quick_open: None,
            search: None,
            search_closed_at: None,
            _subs: subs,
        }
    }

    /// The activity log of this window.
    pub fn feed(&self) -> &Entity<ActivityFeed> {
        &self.feed
    }

    /// The Ticker strip of this window.
    pub fn ticker(&self) -> &Entity<Ticker> {
        &self.ticker
    }

    /// The card panel of this window.
    pub fn cards_panel(&self) -> &Entity<CardsPanel> {
        &self.cards_panel
    }

    fn with_area(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TerminalArea, WindowId, &mut Context<TerminalArea>),
    ) {
        let id = self.id;
        self.area.update(cx, |a, acx| f(a, id, acx));
    }

    /// Opens quick-open for the tab in front. Unless `anywhere`, a full-screen program that
    /// has the keyboard keeps the key. A second press while it is open sends Ctrl+P on.
    ///
    /// At `let fallback = tab`: Not a terminal in front: the folder of the file or document shown,
    /// else Kiln's.
    fn quick_open(&mut self, anywhere: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((panel, ..)) = &self.quick_open {
            let terminal = panel.read(cx).terminal.clone();
            if let Some(t) = terminal {
                t.write_user(&[0x10]);
            }
            self.close_quick_open(true, window, cx);
            return;
        }
        self.close_search(true, window, cx);
        let area = self.area.read(cx);
        let tab = area
            .windows()
            .layout(self.id)
            .and_then(|l| l.pane(l.focus())?.active_tab().cloned());
        let view = tab.as_ref().and_then(|t| area.view(t.terminal));
        let in_terminal = view.is_some_and(|v| v.focus_handle(cx).is_focused(window));
        let terminal = view.map(|v| v.read(cx).handle().clone());
        let full_screen = |t: &TerminalHandle| {
            t.with_model(|m| {
                m.mode()
                    .intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE)
            })
        };
        if !anywhere && in_terminal && terminal.as_ref().is_some_and(full_screen) {
            cx.propagate();
            return;
        }
        let fallback = tab
            .as_ref()
            .and_then(|t| t.spec.file.as_ref().or(t.spec.doc.as_ref()))
            .and_then(|f| f.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| area.cwd().to_path_buf());
        let before = window.focused(cx);
        let panel = cx.new(|cx| QuickOpenPanel::new(terminal, fallback, window, cx));
        let events = |this: &mut Self,
                      _: &Entity<QuickOpenPanel>,
                      ev: &QuickOpenEvent,
                      window: &mut Window,
                      cx: &mut Context<Self>| match ev {
            QuickOpenEvent::Open(target) => {
                this.close_quick_open(false, window, cx);
                let id = this.id;
                this.area.update(cx, |a, acx| {
                    a.window_activated(id);
                    a.open_at(target, acx);
                });
            }
            QuickOpenEvent::Dismiss(refocus) => this.close_quick_open(*refocus, window, cx),
        };
        let sub = cx.subscribe_in(&panel, window, events);
        self.quick_open = Some((panel, before, sub));
        cx.notify();
    }

    fn close_quick_open(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, before, _)) = self.quick_open.take() else {
            return;
        };
        if refocus && let Some(before) = before {
            window.focus(&before, cx);
        }
        cx.notify();
    }

    /// The search box of this window, when it is open.
    pub fn search(&self) -> Option<&Entity<SearchPanel>> {
        self.search.as_ref().map(|(panel, ..)| panel)
    }

    /// The title bar's Search button, pressed at `at`: the press that just closed the box
    /// does not open it again.
    pub fn press_search(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_closed_at.take() != Some(at) {
            self.toggle_search(window, cx);
        }
    }

    /// The card panel, the activity log, the check log or the usage table of this window is up.
    fn panel_open(&self, cx: &App) -> bool {
        let ticker = self.ticker.read(cx);
        self.cards_panel.read(cx).is_open(cx)
            || self.feed.read(cx).is_open()
            || ticker.checks_panel().read(cx).is_open()
            || ticker.usage_panel().read(cx).is_open()
            || ticker.processes_panel().read(cx).is_open()
    }

    /// The search box is never open together with those.
    fn close_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cards_panel.read(cx).is_open(cx) {
            self.area.update(cx, |a, acx| a.set_cards_open(false, acx));
        }
        if self.feed.read(cx).is_open() {
            self.feed.update(cx, |f, cx| f.dismiss(window, cx));
        }
        let ticker = self.ticker.read(cx);
        let (checks, usage) = (ticker.checks_panel().clone(), ticker.usage_panel().clone());
        let processes = ticker.processes_panel().clone();
        if processes.read(cx).is_open() {
            processes.update(cx, |p, cx| p.dismiss(window, cx));
        }
        if checks.read(cx).is_open() {
            checks.update(cx, |p, cx| p.dismiss(window, cx));
        }
        if usage.read(cx).is_open() {
            usage.update(cx, |p, cx| p.dismiss(window, cx));
        }
    }

    /// Opens the search box, or closes it when it is open.
    ///
    /// At `this.close_search(at.y <= TITLE_BAR_HEIGHT, …`: A press on the title bar takes no focus
    /// of its own.
    pub fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            self.close_search(true, window, cx);
            return;
        }
        self.close_quick_open(true, window, cx);
        self.close_panels(window, cx);
        let before = window.focused(cx);
        let a = self.area.read(cx);
        let Some(ws) = a.workspace().cloned() else {
            return;
        };
        let (dirs, area) = (a.dirs().clone(), self.area.clone());
        let panel = cx.new(|cx| SearchPanel::new(area, (ws, dirs), window, cx));
        let events = |this: &mut Self,
                      panel: &Entity<SearchPanel>,
                      ev: &SearchEvent,
                      window: &mut Window,
                      cx: &mut Context<Self>| match ev {
            SearchEvent::Pick(session) => this.go_to_session(panel, session, window, cx),
            SearchEvent::Dismiss(refocus) => this.close_search(*refocus, window, cx),
            SearchEvent::Outside(at) => {
                this.search_closed_at = Some(*at);
                this.close_search(at.y <= TITLE_BAR_HEIGHT, window, cx);
            }
        };
        let sub = cx.subscribe_in(&panel, window, events);
        self.search = Some((panel, before, sub));
        cx.notify();
    }

    /// A living Session's terminal, else its card in the Sessions view.
    fn go_to_session(
        &mut self,
        panel: &Entity<SearchPanel>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.area.read(cx);
        let Some(living) = area.living_terminal(session) else {
            panel.update(cx, SearchPanel::gone);
            return;
        };
        self.close_search(true, window, cx);
        match living {
            Some(terminal) => self.area.update(cx, |a, acx| {
                a.set_cards_open(false, acx);
                a.activate(terminal, acx);
                a.raise_window_of(terminal, acx);
            }),
            None => {
                self.area.update(cx, |a, _| a.ask_session(session));
                self.cards_panel
                    .update(cx, |p, pcx| p.show_asked(session.to_owned(), pcx));
            }
        }
    }

    fn close_search(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, before, _)) = self.search.take() else {
            return;
        };
        if refocus && let Some(before) = before {
            window.focus(&before, cx);
        }
        cx.notify();
    }

    fn snapshot(&self, cx: &App) -> Snap {
        let a = self.area.read(cx);
        let layout = a
            .windows()
            .layout(self.id)
            .cloned()
            .unwrap_or_else(Layout::new);
        let mut views = HashMap::new();
        let mut docs = HashMap::new();
        let mut diffs = HashMap::new();
        let mut graphs = HashMap::new();
        let mut files = HashMap::new();
        let mut panels = HashMap::new();
        for t in layout.terminal_ids() {
            if let Some(p) = a.browser_panel(t) {
                panels.insert(t, p.clone());
            }
            if let Some(v) = a.view(t) {
                views.insert(t, v.clone());
            }
            if let Some(d) = a.doc_view(t) {
                docs.insert(t, d.clone());
            }
            if let Some(d) = a.diff_view(t) {
                diffs.insert(t, d.clone());
            }
            if let Some(g) = a.graph_view(t) {
                graphs.insert(t, g.clone());
            }
            if let Some(f) = a.file_view(t) {
                files.insert(t, f.clone());
            }
        }
        Snap {
            focused_window: a.windows().focused() == self.id,
            drop: a
                .drop_preview()
                .filter(|(w, ..)| *w == self.id && cx.has_active_drag())
                .map(|(_, pane, zone)| (pane, zone)),
            layout,
            views,
            docs,
            diffs,
            graphs,
            files,
            panels,
        }
    }

    fn drag_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag_end(cx);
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
        let (ratio, over) = split_drag((pos - origin).as_f32(), extent.as_f32());
        let path = drag.path.clone();
        if let Some(drag) = &mut self.drag {
            drag.over = over;
        }
        self.with_area(cx, |a, id, acx| a.set_ratio(id, &path, ratio, acx));
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn tab_drag_move(
        &mut self,
        ev: &DragMoveEvent<DragTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dragging = Some(ev.drag(cx).terminal);
        let at = ev.event.position;
        let inside = Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()).contains(&at);
        if inside {
            self.with_area(cx, |a, id, acx| {
                let target = a.target_in(id, at);
                a.set_drop_preview(target, acx);
            });
        } else {
            let source = drag_source(self.id, at, window, cx);
            self.with_area(cx, |a, _, acx| a.preview_outside(source, acx));
        }
    }

    /// The button went up somewhere no pane took the tab: outside the window it moves there.
    fn tab_drag_end(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminal) = self.dragging.take() else {
            return;
        };
        let inside =
            Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()).contains(&ev.position);
        if !inside && cx.has_active_drag() {
            let source = drag_source(self.id, ev.position, window, cx);
            self.with_area(cx, |a, _, acx| {
                a.drag_out(terminal, source, acx);
            });
        } else {
            self.with_area(cx, |a, _, acx| a.set_drop_preview(None, acx));
        }
    }

    /// The status bar and the card panel: `(bar, under_button)`. A panel opened from a chip is
    /// part of the bar and grows up out of that chip; one opened without a chip is returned
    /// separately, to hang from the top.
    fn render_status(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let width = self
            .cards_panel
            .update(cx, |p, pcx| p.settle_width(window, pcx));
        let panel = self.cards_panel.read(cx);
        let (open, origin) = (panel.is_open(cx), panel.origin());
        let wipe = grow(
            "cards-grow",
            open,
            origin.is_some_and(|o| o != crate::session_bar::SESSION_CARD),
            self.cards_panel.clone(),
            window,
            cx,
        );
        let mut bar = div()
            .relative()
            .flex_none()
            .w_full()
            .child(self.ticker.clone());
        let mut under_button = None;
        let pressed_at = self.cards_panel.read(cx).pressed_at();
        match (wipe, origin) {
            (Some(wipe), Some(crate::session_bar::SESSION_CARD)) if pressed_at.is_some() => {
                let at = pressed_at.unwrap_or_default();
                let corner = match side_of(&self.area, cx) {
                    Side::Left => Anchor::TopLeft,
                    Side::Right => Anchor::TopRight,
                };
                let place = anchored()
                    .anchor(corner)
                    .position(at)
                    .snap_to_window()
                    .child(wipe);
                under_button = Some(deferred(place).into_any_element());
            }
            (Some(wipe), Some(chip)) => {
                let place = div().absolute().bottom_full();
                let place = match self.ticker.read(cx).anchor(chip, width) {
                    Some(x) => place.left(px(x)),
                    None => place.right(space::SM),
                };
                bar = bar.child(deferred(place.child(wipe)));
            }
            (Some(wipe), None) => {
                let place = div().absolute().top(space::SM).right(space::SM);
                under_button = Some(deferred(place.child(wipe)).into_any_element());
            }
            (None, _) => {}
        }
        (bar.into_any_element(), under_button)
    }

    /// At `let target = self`: Stretched past its limit while dragged, springing back on release.
    fn render_node(
        &self,
        snap: &Snap,
        node: &Node,
        path: Vec<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            Node::Pane(p) => self.render_pane(snap, p, cx),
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
                    .bg(split_line(cx.theme().is_dark()))
                    .when(row, |d| d.w(px(4.0)).h_full().cursor_col_resize())
                    .when(!row, |d| d.h(px(4.0)).w_full().cursor_row_resize())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.drag = Some(Drag {
                                path: drag_path.clone(),
                                axis,
                                over: 0.0,
                            });
                            cx.stop_propagation();
                        }),
                    );
                let target = self
                    .drag
                    .as_ref()
                    .filter(|d| d.path == path)
                    .map_or(0.0, |d| d.over);
                let over = settle(
                    SharedString::from(format!("split-stretch-{path:?}")),
                    target,
                    window,
                    cx,
                );
                let extent = self.split_bounds.borrow().get(&path).map_or(0.0, |b| {
                    if row { b.size.width } else { b.size.height }.as_f32()
                });
                let ratio = if extent > 1.0 {
                    (s.ratio + over / extent).clamp(0.0, 1.0)
                } else {
                    s.ratio
                };
                let first = div()
                    .flex_none()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .when(row, |d| d.w(relative(ratio)).h_full())
                    .when(!row, |d| d.h(relative(ratio)).w_full())
                    .child(self.render_node(snap, &s.first, first_path, window, cx));
                let second = div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_node(snap, &s.second, second_path, window, cx));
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

    /// At `let empty = if …`: Only the very first pane of an empty window says how to start.
    ///
    /// At `Some(panel) => div()`: The terminal and, beside it, the Session's browser.
    ///
    /// At `let dim = preview.is_none()`: A pane being dropped onto shows its preview undimmed.
    ///
    /// At `let place = active`: A terminal in front has its folder above it, whatever else the pane
    /// shows does not.
    ///
    /// At `let waiting = …`: A terminal in front says what its Session waits for, over the shade of
    /// an unfocused pane.
    ///
    /// At `let top = if maximised`: Below the restore button, which reaches under the folder line.
    ///
    /// At `let (restore_row, restore_over) = match (restore, …`: The button sits at the right of
    /// the folder line's row; a pane without that line gets a row for it.
    ///
    /// At `.border_color(if focused && …`: A quiet cue: the accent at low strength, and only when
    /// there is a choice.
    ///
    /// At `div()`: Under the banner, so the button stays on the folder line.
    fn render_pane(&self, snap: &Snap, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let pane_id: PaneId = pane.id;
        let focused = snap.focused_window && snap.layout.focus() == pane_id;
        let theme = cx.theme().clone();
        let active = pane.active_tab().map(|t| t.terminal);
        let empty = if !snap.layout.terminal_ids().is_empty() {
            "No terminals in this pane"
        } else if side_of(&self.area, cx) == Side::Right {
            "No terminals yet. Start Claude or a Shell from the bar on the right."
        } else {
            "No terminals yet. Start Claude or a Shell from the bar on the left."
        };
        let body = match active {
            Some(t) if snap.docs.contains_key(&t) => div().size_full().child(snap.docs[&t].clone()),
            Some(t) if snap.files.contains_key(&t) => {
                div().size_full().child(snap.files[&t].clone())
            }
            Some(t) if snap.diffs.contains_key(&t) => {
                div().size_full().child(snap.diffs[&t].clone())
            }
            Some(t) if snap.graphs.contains_key(&t) => {
                div().size_full().child(snap.graphs[&t].clone())
            }
            Some(t) if snap.views.contains_key(&t) => match snap.panels.get(&t) {
                Some(panel) => div()
                    .size_full()
                    .flex()
                    .child(div().flex_1().min_w_0().h_full().child(terminal_surface(
                        self.area.clone(),
                        self.id,
                        pane_id,
                        snap.views[&t].clone(),
                    )))
                    .child(div().flex_none().w(relative(0.5)).h_full().child(wipe_in(
                        SharedString::from(format!("browser-wipe-{}", t.0)),
                        panel.clone(),
                    ))),
                None => div().size_full().child(terminal_surface(
                    self.area.clone(),
                    self.id,
                    pane_id,
                    snap.views[&t].clone(),
                )),
            },
            _ => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(space::MD)
                .p(space::LG)
                .text_size(text::BODY)
                .text_color(theme.muted_foreground)
                .child(img(crate::assets::LOGO).size(px(72.0)))
                .child(empty),
        };
        let wid = self.id;
        let area = self.area.clone();
        let bounds = self.pane_bounds.clone();
        let dimmed = self.area.read(cx).dimmed_panes();
        let undim = dimmed.clone();
        let measure = canvas(
            move |b, _, _| {
                undim.borrow_mut().remove(&(wid, pane_id));
                bounds.borrow_mut().insert((wid, pane_id), b);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let dropped = self.area.clone();
        let preview = snap.drop.filter(|(p, _)| *p == pane_id).map(|(_, zone)| {
            let r = zone.preview();
            wipe_in(
                SharedString::from(format!("drop-{}-{zone:?}", pane_id.0)),
                div()
                    .absolute()
                    .left(relative(r.x))
                    .top(relative(r.y))
                    .w(relative(r.w))
                    .h(relative(r.h))
                    .border_2()
                    .border_color(theme.primary)
                    .bg(theme.primary.opacity(0.15)),
            )
        });
        let dim = preview.is_none()
            && is_dimmed(snap.layout.panes().len(), snap.layout.focus() == pane_id);
        let maximised = snap.layout.maximised() == Some(pane_id);
        let restore =
            maximised.then(|| restore_button(self.area.clone(), wid, snap.layout.pane_count() - 1));
        let place = active
            .filter(|t| {
                snap.views.contains_key(t)
                    && !snap.docs.contains_key(t)
                    && !snap.files.contains_key(t)
                    && !snap.diffs.contains_key(t)
            })
            .map(|t| {
                let home = std::env::home_dir();
                let area = self.area.read(cx);
                let line = place_line(area.header(t), home.as_deref()).with_plan(area.plan(t));
                let toggle = (wid == MAIN_WINDOW).then(|| (self.area.clone(), pane_id));
                render_place_line(t, line, theme.muted_foreground, toggle)
            });
        let waiting = place.is_some().then_some(active).flatten().and_then(|t| {
            let w = self.area.read(cx).waiting_for(t)?;
            let beside = if snap.panels.contains_key(&t) {
                0.5
            } else {
                0.0
            };
            let top = if maximised {
                HIT_TARGET.as_f32()
            } else {
                PLACE_LINE
            };
            Some(pane_mark(w, theme.is_dark(), top, beside))
        });
        let (restore_row, restore_over) = match (restore, place.is_some()) {
            (Some(button), true) => (None, Some(div().absolute().top_0().right_0().child(button))),
            (Some(button), false) => (
                Some(div().flex_none().flex().justify_end().child(button)),
                None,
            ),
            (None, _) => (None, None),
        };
        let place_space = place.is_some().then(|| div().flex_none().h(px(PLACE_LINE)));
        let place = place.map(|line| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .when(maximised, |d| d.pr(HIT_TARGET))
                .child(line)
        });
        div()
            .id(SharedString::from(format!("pane-{}", pane_id.0)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .border_1()
            .border_color(if focused && snap.layout.panes().len() > 1 {
                theme.primary.opacity(0.5)
            } else {
                gpui::transparent_black()
            })
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                area.update(cx, |a, acx| a.focus_pane(wid, pane_id, acx));
            })
            .on_drop(move |tab: &DragTab, window, cx| {
                let (at, terminal) = (window.mouse_position(), tab.terminal);
                dropped.update(cx, |a, acx| {
                    if let Some(target) = a.target_in(wid, at) {
                        a.drop_tab(terminal, target, None, acx);
                    }
                });
            })
            .child(measure)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .children(crate::close_prompt::banner(
                        &self.area,
                        wid,
                        Some(pane_id),
                        cx,
                    ))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .children(restore_row)
                            .children(place_space)
                            .child(div().flex_1().min_h_0().child(body))
                            .children(place)
                            .children(restore_over),
                    )
                    .children(preview),
            )
            .children(dim.then(|| dim_overlay(dimmed, (wid, pane_id))))
            .children(waiting)
            .into_any_element()
    }
}

/// "Restore the split", with how many panes come back.
fn restore_label(hidden: usize) -> String {
    let panes = if hidden == 1 { "pane" } else { "panes" };
    format!("Restore the split ({hidden} more {panes})")
}

/// At `div().occlude().child`: `occlude`: a press here must not start a selection in the terminal
/// it reaches over.
fn restore_button(area: Entity<TerminalArea>, window: WindowId, hidden: usize) -> Div {
    div().occlude().child(
        Button::new("restore-split")
            .ghost()
            .small()
            .w(HIT_TARGET)
            .h(HIT_TARGET)
            .icon(IconName::WindowRestore)
            .tooltip(restore_label(hidden))
            .on_click(move |_, _, cx| {
                area.update(cx, |a, acx| a.toggle_maximised(window, acx));
            }),
    )
}

/// Where the plan marker of each terminal was last drawn.
#[cfg(test)]
pub(crate) mod marker {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use gpui::{Bounds, Pixels};

    thread_local! {
        pub(crate) static BOUNDS: RefCell<HashMap<u64, (String, Bounds<Pixels>)>> =
            RefCell::default();
    }
}

/// The plan marker; a button with `toggle`, else text.
fn plan_marker(
    terminal: TerminalId,
    text: String,
    toggle: Option<(Entity<TerminalArea>, PaneId)>,
) -> impl IntoElement {
    let height = px(PLACE_LINE);
    #[cfg(test)]
    let probe = {
        let text = text.clone();
        gpui::canvas(
            move |bounds, _, _| {
                marker::BOUNDS.with(|b| b.borrow_mut().insert(terminal.0, (text, bounds)));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    };
    let part = div()
        .relative()
        .flex_none()
        .h(if toggle.is_some() { HIT_TARGET } else { height })
        .line_height(height)
        .whitespace_nowrap();
    #[cfg(test)]
    let part = part.child(probe);
    let Some((area, pane)) = toggle else {
        return part.child(text);
    };
    // `occlude` hides the press from the pane and its terminal, so it hands over the focus here.
    let pressed = area.clone();
    part.occlude()
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
            pressed.update(cx, |a, acx| {
                a.focus_pane(MAIN_WINDOW, pane, acx);
                a.focus_front(MAIN_WINDOW, acx);
            });
        })
        .child(
            Button::new(SharedString::from(format!("plan-marker-{}", terminal.0)))
                .ghost()
                .xsmall()
                .h(HIT_TARGET)
                .pb(HIT_TARGET - height)
                .label(text)
                .on_click(move |_, _, cx| {
                    area.update(cx, |_, cx| cx.emit(AreaEvent::TogglePlan));
                }),
        )
}

/// The folder, the branch, then the plan marker. It wraps into its own clipped second line, so
/// what has no room beside the folder is gone before the folder is cut.
///
/// The clipped box is `HIT_TARGET` high so the marker's target reaches under the line; the row gap
/// keeps the second line outside it. The tooltip stays on the line itself. The caller draws the box
/// after the terminal, over it, and leaves `PLACE_LINE` free for it.
fn render_place_line(
    terminal: TerminalId,
    line: PlaceLine,
    color: Hsla,
    toggle: Option<(Entity<TerminalArea>, PaneId)>,
) -> impl IntoElement {
    let height = px(PLACE_LINE);
    let part = move |text: String| div().h(height).line_height(height).child(text);
    let tooltip = line.tooltip;
    div()
        .h(HIT_TARGET)
        .flex()
        .flex_wrap()
        .content_start()
        .overflow_hidden()
        .gap_x(space::SM)
        .gap_y(HIT_TARGET - height)
        .px(space::MD)
        .text_size(text::CAPTION)
        .text_color(color)
        .when_some(tooltip, |d, tip| {
            d.child(
                div()
                    .id(SharedString::from(format!("place-{}", terminal.0)))
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(height)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
            )
        })
        .children(
            line.folder
                .map(|f| part(f).max_w_full().min_w_0().truncate()),
        )
        .children(line.branch.map(|b| part(b).flex_none().whitespace_nowrap()))
        .children(line.plan.map(|text| plan_marker(terminal, text, toggle)))
}

/// How much a pane without the focus is darkened.
const DIM: f32 = 0.4;

/// A pane is darkened when it shares its window with others and does not have the focus.
fn is_dimmed(panes: usize, focused: bool) -> bool {
    panes > 1 && !focused
}

/// The shade over an unfocused pane. No handlers and no `occlude`: clicks and the wheel go
/// through to what it covers.
fn dim_overlay(dimmed: DimmedPanes, key: (WindowId, PaneId)) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(gpui::black().opacity(DIM))
        .child(
            canvas(
                move |_, _, _| {
                    dimmed.borrow_mut().insert(key);
                },
                |_, _, _, _| {},
            )
            .size_full(),
        )
}

/// The dark surface around a terminal's cells. Files dragged over it wear the accent border,
/// and dropped on it they are typed into this terminal.
///
/// At `let frame = div()`: The border is an overlay, so the terminal's size does not change while a
/// file is over it.
fn terminal_surface(
    area: Entity<TerminalArea>,
    window_id: WindowId,
    pane: PaneId,
    view: Entity<TerminalView>,
) -> Div {
    let dropped = view.clone();
    let frame = div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border_2()
        .border_color(gpui::transparent_black())
        .drag_over::<ExternalPaths>(|s, _, _, cx| s.border_color(cx.theme().primary));
    div()
        .size_full()
        .px(space::MD)
        .py(space::SM)
        .bg(gpui::rgb(term::BG))
        .child(view)
        .child(frame)
        .on_drop(move |paths: &ExternalPaths, window, cx| {
            drop_on_pane(&area, window_id, pane, &dropped, paths.paths(), window, cx);
        })
}

/// Files dropped on the terminal in `pane`: the pane takes the focus, as on a click, and its
/// terminal types their paths.
pub(crate) fn drop_on_pane(
    area: &Entity<TerminalArea>,
    window_id: WindowId,
    pane: PaneId,
    view: &Entity<TerminalView>,
    files: &[PathBuf],
    window: &mut Window,
    cx: &mut App,
) {
    area.update(cx, |a, cx| a.focus_pane(window_id, pane, cx));
    view.update(cx, |v, cx| v.drop_files(files, window, cx));
}

impl Focusable for TerminalWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalWindow {
    /// At `window.defer(cx, move |window, cx| …`: After the frame, so a terminal that asked for the
    /// keyboard does not take it back.
    ///
    /// At `let typing = panel.read(cx).has_focus(window, cx);`: A panel that has not taken the
    /// keyboard yet must not remember the box's.
    ///
    /// At `if window.focused(cx).is_none()`: With no terminal to take the keyboard (none at
    /// launch), the window's keys still work. A terminal or file that wants it takes it when it
    /// renders, after this.
    ///
    /// At `let tree = match …`: A maximised pane stands in for the whole tree: the hidden terminals
    /// are not laid out, so they keep their size.
    ///
    /// At `.on_mouse_up_out`: Released outside this view, which includes outside the OS window.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.area.read(cx).note_prompt_focus(self.id, window);
        if let Some(focus) = self.area.read(cx).prompt_to_focus(self.id) {
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        if let Some(panel) = self.search()
            && self.panel_open(cx)
        {
            let typing = panel.read(cx).has_focus(window, cx);
            self.close_search(typing, window, cx);
        }
        let snap = self.snapshot(cx);
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        } else if self.area.read(cx).focus_moved_away(self.id, window, cx) {
            window.focus(&self.focus, cx);
            let area = self.area.clone();
            let id = self.id;
            area.update(cx, |a, cx| a.focus_front(id, cx));
        }
        let tree = match snap.layout.maximised().and_then(|m| snap.layout.pane(m)) {
            Some(pane) => self.render_pane(&snap, pane, cx),
            None => self.render_node(&snap, snap.layout.root(), Vec::new(), window, cx),
        };
        let (status, under_button) = self.render_status(window, cx);
        let mut col = div()
            .id(SharedString::from(format!("terminal-window-{}", self.id.0)))
            .key_context("TerminalArea")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &QuickOpen, window, cx| {
                this.quick_open(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &QuickOpenAnywhere, window, cx| {
                this.quick_open(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| {
                this.toggle_search(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.start(w, Launch::Shell, None, acx));
            }))
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.close_active_tab(w, acx));
            }))
            .on_action(cx.listener(|this, _: &ClosePane, _, cx| {
                this.with_area(cx, |a, w, acx| a.close_pane(w, acx));
            }))
            .on_action(cx.listener(|this, _: &SplitRight, _, cx| {
                this.with_area(cx, |a, w, acx| a.split(w, Axis::Row, acx));
            }))
            .on_action(cx.listener(|this, _: &SplitDown, _, cx| {
                this.with_area(cx, |a, w, acx| a.split(w, Axis::Column, acx));
            }))
            .on_action(cx.listener(|this, _: &FocusLeft, _, cx| {
                this.with_area(cx, |a, w, acx| a.move_focus(w, Direction::Left, acx));
            }))
            .on_action(cx.listener(|this, _: &FocusRight, _, cx| {
                this.with_area(cx, |a, w, acx| a.move_focus(w, Direction::Right, acx));
            }))
            .on_action(cx.listener(|this, _: &FocusUp, _, cx| {
                this.with_area(cx, |a, w, acx| a.move_focus(w, Direction::Up, acx));
            }))
            .on_action(cx.listener(|this, _: &FocusDown, _, cx| {
                this.with_area(cx, |a, w, acx| a.move_focus(w, Direction::Down, acx));
            }))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.cycle_tab(w, 1, acx));
            }))
            .on_action(cx.listener(|this, _: &PrevTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.cycle_tab(w, -1, acx));
            }))
            .on_action(cx.listener(|this, _: &MaximisePane, _, cx| {
                this.with_area(cx, |a, w, acx| a.toggle_maximised(w, acx));
            }))
            .on_action(cx.listener(|this, _: &DetachTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.detach_active(w, acx));
            }))
            .on_action(cx.listener(|this, _: &RedockTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.redock_active(w, acx));
            }))
            .on_action(cx.listener(|this, go: &GoToSession, _, cx| {
                this.with_area(cx, |a, _, acx| a.go_to_session(go.0, acx));
            }))
            .on_action(cx.listener(|this, _: &FocusSessionBar, _, cx| {
                this.with_area(cx, |_, w, acx| acx.emit(AreaEvent::FocusSessionBar(w)));
            }))
            .on_action(cx.listener(|this, _: &OpenStartBox, _, cx| {
                this.with_area(cx, |_, w, acx| acx.emit(AreaEvent::OpenStartBox(w)));
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.drag_move(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.drag_end(cx);
                    this.tab_drag_end(ev, window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.drag_end(cx);
                    this.tab_drag_end(ev, window, cx);
                }),
            )
            .on_drag_move::<DragTab>(cx.listener(Self::tab_drag_move))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .children(crate::close_prompt::banner(&self.area, self.id, None, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(tree)
                    .child(self.feed.clone()),
            )
            .child(status)
            .children(under_button);
        let boxed = self
            .quick_open
            .as_ref()
            .map(|(p, ..)| p.clone().into_any_element())
            .or_else(|| {
                self.search
                    .as_ref()
                    .map(|(p, ..)| p.clone().into_any_element())
            });
        if let Some(panel) = boxed {
            col = col.child(deferred(
                div()
                    .absolute()
                    .top(space::MD)
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(panel),
            ));
        }
        let viewer = self
            .cards_panel
            .update(cx, |p, pcx| p.render_viewer(window, pcx));
        col = col.children(viewer.map(|v| deferred(v).with_priority(1)));
        match &self.bar {
            Some(bar) => {
                let right = side_of(&self.area, cx) == Side::Right;
                let root = div()
                    .size_full()
                    .flex()
                    .when(right, |d| d.flex_row_reverse())
                    .bg(cx.theme().background)
                    .text_color(cx.theme().foreground)
                    .child(bar.clone())
                    .child(div().flex_1().min_w_0().h_full().child(col));
                watch_input(root, &self.area).into_any_element()
            }
            None => watch_input(col, &self.area).into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restore_button_counts_the_hidden_panes() {
        assert_eq!(super::restore_label(1), "Restore the split (1 more pane)");
        assert_eq!(super::restore_label(2), "Restore the split (2 more panes)");
    }

    #[test]
    fn only_the_unfocused_panes_of_a_split_are_darkened() {
        assert!(!is_dimmed(1, true));
        assert!(!is_dimmed(1, false), "a single pane never is");
        assert!(!is_dimmed(2, true));
        assert!(is_dimmed(2, false));
    }

    #[test]
    fn a_divider_stretches_past_its_limits_and_keeps_the_limit() {
        assert_eq!(split_drag(500.0, 1000.0), (0.5, 0.0));
        let (ratio, over) = split_drag(1200.0, 1000.0);
        assert_eq!(ratio, MAX_RATIO);
        assert!(over > 0.0 && over < DIVIDER_STRETCH);
        let (ratio, over) = split_drag(-50.0, 1000.0);
        assert_eq!(ratio, MIN_RATIO);
        assert!(over < 0.0 && over > -DIVIDER_STRETCH);
    }
}
