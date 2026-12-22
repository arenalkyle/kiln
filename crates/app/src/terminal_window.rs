//! One OS window onto the terminal hub: renders that window's pane tree (split panes with
//! tabs) from [`TerminalArea`]'s [`kiln_core::windows::Windows`] model. The main window and
//! every detached window use this same view; only the toolbar differs.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, DragMoveEvent, Entity, FocusHandle, Focusable,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    SharedString, Subscription, Window, canvas, deferred, div, point, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, IconName, Selectable, Sizable};
use kiln_core::cards::{Card, CardKind};
use kiln_core::layout::{Axis, Direction, DropZone, Layout, Node, Pane, PaneId};
use kiln_core::session::{Binding, SessionState};
use kiln_core::terminal::{TermMode, TerminalHandle, TerminalId};
use kiln_core::windows::{MAIN_WINDOW, WindowId};

use crate::browser_panel::BrowserPanel;
use crate::cards_panel::CardsPanel;
use crate::chips::Chip;
use crate::diff_view::DiffView;
use crate::doc_view::DocView;
use crate::file_view::FileView;
use crate::motion::{IconSwap, expand, wipe_in};
use crate::quick_open::{QuickOpen, QuickOpenAnywhere, QuickOpenEvent, QuickOpenPanel};
use crate::session_bar::{Launch, SessionBar};
use crate::terminal_area::{
    ClosePane, CloseTab, DetachTab, FocusDown, FocusLeft, FocusRight, FocusUp, NewTab, NextTab,
    PaneBounds, PrevTab, RedockTab, SplitDown, SplitRight, TerminalArea, doc_target, drag_source,
};
use crate::terminal_view::TerminalView;
use crate::ticker::Ticker;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::hit_box;

struct Drag {
    path: Vec<bool>,
    axis: Axis,
}

/// A tab being dragged, and what follows the pointer.
#[derive(Clone)]
struct DragTab {
    terminal: TerminalId,
    label: SharedString,
    /// Where the tab was grabbed: the ghost is drawn at the pointer.
    grab: Point<Pixels>,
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
    labels: HashMap<TerminalId, String>,
    views: HashMap<TerminalId, Entity<TerminalView>>,
    docs: HashMap<TerminalId, Entity<DocView>>,
    diffs: HashMap<TerminalId, Entity<DiffView>>,
    files: HashMap<TerminalId, Entity<FileView>>,
    /// Tabs with a Session browser, and the panels that are open.
    browsers: HashSet<TerminalId>,
    panels: HashMap<TerminalId, Entity<BrowserPanel>>,
    chips: Vec<Chip>,
    expanded: Option<String>,
    expanded_has_doc: bool,
    focused_window: bool,
    /// The pane and zone a dragged tab would land in.
    drop: Option<(PaneId, DropZone)>,
    numbers: HashMap<TerminalId, u32>,
    cards: Vec<Card>,
    cards_open: bool,
    notice: Option<String>,
}

pub struct TerminalWindow {
    area: Entity<TerminalArea>,
    id: WindowId,
    focus: FocusHandle,
    drag: Option<Drag>,
    cards_panel: Entity<CardsPanel>,
    ticker: Entity<Ticker>,
    /// The Session bar of a detached window; the main window's is at the app's far left.
    bar: Option<Entity<SessionBar>>,
    split_bounds: Rc<RefCell<HashMap<Vec<bool>, Bounds<Pixels>>>>,
    pane_bounds: PaneBounds,
    /// The tab being dragged out of or within this window.
    dragging: Option<TerminalId>,
    /// The chip whose details were open last: they stay drawn while they collapse.
    last_expanded: Option<String>,
    /// The panel, what had the keyboard before it, and its events.
    quick_open: Option<(Entity<QuickOpenPanel>, Option<FocusHandle>, Subscription)>,
    _subs: Vec<Subscription>,
}

impl TerminalWindow {
    pub fn new(
        area: Entity<TerminalArea>,
        id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = vec![cx.observe(&area, |_, _, cx| cx.notify())];
        subs.push(
            cx.observe_window_activation(window, move |this, window, cx| {
                if window.is_window_active() {
                    this.area.update(cx, |a, _| a.window_activated(this.id));
                }
            }),
        );
        let cards_panel = cx.new(|cx| CardsPanel::new(area.clone(), cx));
        let ticker = cx.new(|cx| Ticker::new(area.clone(), cards_panel.clone(), cx));
        let bar =
            (id != MAIN_WINDOW).then(|| cx.new(|cx| SessionBar::new(area.clone(), id, window, cx)));
        Self {
            bar,
            pane_bounds: area.read(cx).pane_bounds(),
            dragging: None,
            area,
            id,
            cards_panel,
            ticker,
            focus: cx.focus_handle(),
            drag: None,
            split_bounds: Rc::default(),
            last_expanded: None,
            quick_open: None,
            _subs: subs,
        }
    }

    /// The Ticker strip of this window.
    pub fn ticker(&self) -> &Entity<Ticker> {
        &self.ticker
    }

    /// The cards popover of this window.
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
    fn quick_open(&mut self, anywhere: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((panel, ..)) = &self.quick_open {
            let terminal = panel.read(cx).terminal.clone();
            if let Some(t) = terminal {
                t.write_user(&[0x10]);
            }
            self.close_quick_open(true, window, cx);
            return;
        }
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
        // Not a terminal in front: the folder of the file or document shown, else Kiln's.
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

    /// A click/mouse handler that runs `f` on the hub.
    fn on<E: 'static>(
        &self,
        f: impl Fn(&mut TerminalArea, WindowId, &mut Context<TerminalArea>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let area = self.area.clone();
        let id = self.id;
        move |_, _, cx| {
            area.update(cx, |a, acx| f(a, id, acx));
        }
    }

    fn snapshot(&self, cx: &App) -> Snap {
        let a = self.area.read(cx);
        let layout = a
            .windows()
            .layout(self.id)
            .cloned()
            .unwrap_or_else(Layout::new);
        let mut labels = HashMap::new();
        let mut views = HashMap::new();
        let mut docs = HashMap::new();
        let mut diffs = HashMap::new();
        let mut files = HashMap::new();
        let mut browsers = HashSet::new();
        let mut panels = HashMap::new();
        for t in layout.terminal_ids() {
            if a.has_browser(t) {
                browsers.insert(t);
            }
            if let Some(p) = a.browser_panel(t) {
                panels.insert(t, p.clone());
            }
            if let Some(tab) = layout.tab(t) {
                labels.insert(t, a.tab_label(tab));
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
            numbers: a
                .numbers()
                .list()
                .into_iter()
                .map(|(n, t)| (t, n))
                .collect(),
            cards: a.cards().to_vec(),
            cards_open: a.cards_open(),
            chips: a.chips(),
            expanded: a.expanded_chip().map(str::to_owned),
            expanded_has_doc: a.expanded_has_doc(),
            notice: a.notice().map(str::to_string),
            layout,
            labels,
            views,
            docs,
            diffs,
            files,
            browsers,
            panels,
        }
    }

    // ---- divider dragging ----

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
        let ratio = (pos - origin).as_f32() / extent.as_f32();
        let path = drag.path.clone();
        self.with_area(cx, |a, id, acx| a.set_ratio(id, &path, ratio, acx));
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    // ---- tab dragging ----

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

    // ---- rendering ----

    fn render_toolbar(&self, snap: &Snap, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = div()
            .flex()
            .flex_none()
            // Narrow windows get a second row instead of clipping controls.
            .flex_wrap()
            .items_center()
            .gap(space::XS)
            .px(space::SM)
            .py(space::XS)
            .border_b_1()
            .border_color(cx.theme().border);
        let open: Vec<&Card> = snap.cards.iter().filter(|c| c.is_open()).collect();
        let decisions = open.iter().filter(|c| c.kind == CardKind::Decision).count();
        let label = match (open.len(), decisions) {
            (0, _) => "Cards".to_owned(),
            (n, 0) => format!("{n} card{}", if n == 1 { "" } else { "s" }),
            (n, d) => format!("{n} card{} ({d} to decide)", if n == 1 { "" } else { "s" }),
        };
        bar = bar.child(
            div().ml_auto().child(
                Button::new("term-cards")
                    .small()
                    .label(label)
                    .selected(snap.cards_open)
                    .on_click(self.on::<ClickEvent>(|a, _, acx| a.toggle_cards(acx))),
            ),
        );
        bar.into_any_element()
    }

    /// The header bar: one chip per running Session, and the expanded chip's details.
    fn render_chips(
        &mut self,
        snap: &Snap,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if snap.chips.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let mut row = div().flex().flex_wrap().items_center().gap(space::XS);
        for chip in &snap.chips {
            row = row.child(self.render_chip(chip, snap.expanded.as_deref(), &theme));
        }
        let mut bar = div()
            .id("header-chips")
            .flex()
            .flex_none()
            .flex_col()
            .px(space::SM)
            .py(space::XS)
            .border_b_1()
            .border_color(theme.border)
            .child(row);
        if snap.expanded.is_some() {
            self.last_expanded.clone_from(&snap.expanded);
        }
        let shown = snap
            .chips
            .iter()
            .find(|c| Some(c.session.as_str()) == self.last_expanded.as_deref());
        // Rendered even while nothing is open, so that the first expansion animates too.
        let details = match shown {
            Some(chip) => self.render_chip_details(chip, snap.expanded_has_doc, cx),
            None => div().into_any_element(),
        };
        let open = snap.expanded.is_some() && shown.is_some();
        bar = bar.child(expand("chip-details", open, details, window, cx));
        Some(bar.into_any_element())
    }

    fn render_chip(
        &self,
        chip: &Chip,
        expanded: Option<&str>,
        theme: &gpui_component::Theme,
    ) -> AnyElement {
        let open = expanded == Some(chip.session.as_str());
        let (focus, toggle) = (self.area.clone(), self.area.clone());
        let (c, session) = (chip.clone(), chip.session.clone());
        let hover = theme.border;
        div()
            .id(SharedString::from(format!("chip-{}", chip.session)))
            .flex()
            .items_center()
            .gap(space::XS)
            .pl(space::SM)
            .h(HIT_TARGET)
            .rounded(radius::MD)
            .border_1()
            .border_color(if open { theme.primary } else { theme.border })
            .bg(theme.secondary)
            .text_size(text::SMALL)
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                focus.update(cx, |a, acx| a.focus_chip(&c, acx));
            })
            .child(
                div()
                    .flex_none()
                    .size(space::SM)
                    .rounded_full()
                    .bg(match chip.state {
                        SessionState::Running => theme.success,
                        SessionState::Starting => theme.warning,
                        SessionState::Ended => theme.muted_foreground,
                    }),
            )
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(chip.label.clone()),
            )
            .when(!chip.title.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(chip.title.clone()),
                )
            })
            .child(
                hit_box()
                    .id(SharedString::from(format!("chip-more-{}", chip.session)))
                    .rounded(radius::SM)
                    .hover(move |d| d.bg(hover))
                    .child(
                        IconSwap::new(
                            SharedString::from(format!("chip-icon-{}", chip.session)),
                            if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                        )
                        .color(theme.muted_foreground),
                    )
                    .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                        toggle.update(cx, |a, acx| a.toggle_chip(&session, acx));
                        cx.stop_propagation();
                    }),
            )
            .into_any_element()
    }

    fn render_chip_details(
        &self,
        chip: &Chip,
        has_doc: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mut facts = vec![format!("state: {}", chip.state.as_str())];
        facts.extend(chip.repo.as_ref().map(|r| format!("repo: {r}")));
        facts.extend(chip.worktree.as_ref().map(|w| format!("worktree: {w}")));
        facts.extend(chip.branch.as_ref().map(|b| format!("branch: {b}")));
        let mut buttons = div().flex().flex_wrap().items_center().gap(space::XS);
        if let Some(target) = doc_target(&chip.binding) {
            let label = if has_doc {
                "Working Doc"
            } else {
                "Create Working Doc"
            };
            buttons = buttons.child(
                Button::new("chip-working-doc")
                    .small()
                    .label(label)
                    .on_click(self.on::<ClickEvent>(move |a, w, acx| {
                        if let Err(e) = a.open_working_doc(w, &target, true, acx) {
                            a.set_notice(format!("Working Doc: {e}"), acx);
                        } else {
                            a.refresh_expanded(acx);
                        }
                    })),
            );
        }
        match &chip.binding {
            Binding::Ticket(id) => {
                let id = id.clone();
                buttons = buttons.child(
                    Button::new("chip-open-ticket")
                        .small()
                        .label("Open ticket")
                        .on_click(self.on::<ClickEvent>(move |a, _, acx| a.open_ticket(&id, acx))),
                );
            }
            Binding::External { id, url } => {
                let (stub_id, stub_url, link) = (id.clone(), url.clone(), url.clone());
                buttons = buttons.child(
                    Button::new("chip-open-stub")
                        .small()
                        .label("Open stub")
                        .on_click(self.on::<ClickEvent>(move |a, _, acx| {
                            if let Err(e) = a.open_external_stub(&stub_id, &stub_url) {
                                a.set_notice(format!("Stub: {e}"), acx);
                            }
                        })),
                );
                if crate::markdown::safe_url(&link) {
                    buttons = buttons.child(
                        Button::new("chip-open-link")
                            .small()
                            .label("Open link")
                            .on_click(move |_: &ClickEvent, _, cx| cx.open_url(&link)),
                    );
                }
            }
            Binding::Scratch => {}
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::MD)
            .pt(space::XS)
            .child(
                div()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(facts.join("  |  ")),
            )
            .child(buttons)
            .into_any_element()
    }

    fn render_node(
        &self,
        snap: &Snap,
        node: &Node,
        path: Vec<bool>,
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
                    .child(self.render_node(snap, &s.first, first_path, cx));
                let second = div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_node(snap, &s.second, second_path, cx));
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

    fn render_pane(&self, snap: &Snap, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let pane_id: PaneId = pane.id;
        let focused = snap.focused_window && snap.layout.focus() == pane_id;
        let theme = cx.theme().clone();
        let mut bar = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(HIT_TARGET)
            .overflow_hidden()
            .bg(theme.secondary)
            .border_b_1()
            .border_color(theme.border);
        for (i, tab) in pane.tabs.iter().enumerate() {
            let active = i == pane.active;
            let terminal = tab.terminal;
            let label = snap.labels.get(&terminal).cloned().unwrap_or_default();
            let number = snap.numbers.get(&terminal).copied();
            bar = bar.child(self.render_tab(pane_id, terminal, number, label, active, &theme));
        }
        let active = pane.active_tab().map(|t| t.terminal);
        if let Some(t) = active.filter(|t| snap.browsers.contains(t)) {
            let area = self.area.clone();
            bar = bar.child(
                // Pinned over the right end, so that many tabs cannot push it out of sight.
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .px(space::XS)
                    .bg(theme.secondary)
                    .child(
                        Button::new(SharedString::from(format!("browser-{}", t.0)))
                            .ghost()
                            .small()
                            .h(HIT_TARGET)
                            .label("Browser")
                            .selected(snap.panels.contains_key(&t))
                            .on_click(move |_: &ClickEvent, _, cx| {
                                area.update(cx, |a, acx| a.toggle_browser_panel(t, acx));
                            }),
                    ),
            );
        }
        let body = match active {
            Some(t) if snap.docs.contains_key(&t) => div().size_full().child(snap.docs[&t].clone()),
            Some(t) if snap.files.contains_key(&t) => {
                div().size_full().child(snap.files[&t].clone())
            }
            Some(t) if snap.diffs.contains_key(&t) => {
                div().size_full().child(snap.diffs[&t].clone())
            }
            Some(t) if snap.views.contains_key(&t) => match snap.panels.get(&t) {
                // The terminal and, beside it, the Session's browser.
                Some(panel) => div()
                    .size_full()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(snap.views[&t].clone()),
                    )
                    .child(div().flex_none().w(relative(0.5)).h_full().child(wipe_in(
                        SharedString::from(format!("browser-wipe-{}", t.0)),
                        panel.clone(),
                    ))),
                None => div().size_full().child(snap.views[&t].clone()),
            },
            _ => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(text::BODY)
                .text_color(theme.muted_foreground)
                .child("No terminals in this pane"),
        };
        let wid = self.id;
        let area = self.area.clone();
        let bounds = self.pane_bounds.clone();
        let measure = canvas(
            move |b, _, _| {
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
        div()
            .id(SharedString::from(format!("pane-{}", pane_id.0)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .border_1()
            // A quiet cue: the accent at low strength, not the full ember.
            .border_color(if focused {
                theme.primary.opacity(0.4)
            } else {
                theme.border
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
            .child(bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .children(preview),
            )
            .into_any_element()
    }

    fn render_tab(
        &self,
        pane: PaneId,
        terminal: TerminalId,
        number: Option<u32>,
        label: String,
        active: bool,
        theme: &gpui_component::Theme,
    ) -> AnyElement {
        let select = self.area.clone();
        let close = self.area.clone();
        let hover = theme.border;
        let drag = DragTab {
            terminal,
            label: match number {
                Some(n) => format!("{n}  {label}").into(),
                None => label.clone().into(),
            },
            grab: Point::default(),
        };
        let (dropped, wid, accent) = (self.area.clone(), self.id, theme.primary);
        div()
            .id(SharedString::from(format!("tab-{}", terminal.0)))
            .flex()
            .items_center()
            .pl(space::SM)
            .h_full()
            .max_w(px(260.0))
            .text_size(text::SMALL)
            .cursor_pointer()
            .border_r_1()
            .border_color(theme.border)
            .when(active, |d| d.bg(theme.background))
            .when(!active, |d| d.text_color(theme.muted_foreground))
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                select.update(cx, |a, acx| a.activate(terminal, acx));
            })
            .on_drag(drag, |drag, grab, _, cx| {
                let drag = DragTab {
                    grab,
                    ..drag.clone()
                };
                cx.new(|_| drag)
            })
            // Dropped on a tab: it takes the place before this one.
            .drag_over::<DragTab>(move |style, _, _, _| style.border_l_2().border_color(accent))
            .on_drop(move |tab: &DragTab, _, cx| {
                let dragged = tab.terminal;
                dropped.update(cx, |a, acx| {
                    let target = (wid, pane, DropZone::Center);
                    a.drop_tab(dragged, target, Some(terminal), acx);
                });
            })
            .children(number.map(|n| {
                div()
                    .flex_none()
                    .pr(space::XS)
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(n.to_string())
            }))
            .child(div().min_w_0().truncate().pr(space::SM).child(label))
            .child(
                // Closing ends the program: kept away from the tab itself.
                hit_box()
                    .id(SharedString::from(format!("tab-close-{}", terminal.0)))
                    .ml(space::DESTRUCTIVE)
                    .rounded(radius::SM)
                    .cursor_pointer()
                    .hover(|d| d.bg(hover))
                    .child("x")
                    .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                        close.update(cx, |a, acx| a.close_tab(terminal, acx));
                        cx.stop_propagation();
                    }),
            )
            .into_any_element()
    }
}

impl Focusable for TerminalWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.snapshot(cx);
        let toolbar = self.render_toolbar(&snap, cx);
        let tree = self.render_node(&snap, snap.layout.root(), Vec::new(), cx);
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
            .on_action(cx.listener(|this, _: &DetachTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.detach_active(w, acx));
            }))
            .on_action(cx.listener(|this, _: &RedockTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.redock_active(w, acx));
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.drag_move(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.drag_end(cx);
                    this.tab_drag_end(ev, window, cx);
                }),
            )
            // Released outside this view, which includes outside the OS window.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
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
            .child(toolbar)
            .children(self.render_chips(&snap, window, cx))
            .child(div().flex_1().min_h_0().child(tree))
            .child(self.ticker.clone());
        if let Some(n) = &snap.notice {
            col = col.child(
                div()
                    .flex_none()
                    .px(space::SM)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(cx.theme().muted_foreground)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(n.clone()),
            );
        }
        if snap.cards_open {
            // The cards popover hangs under the badge at the toolbar's right end.
            col = col.child(deferred(
                div()
                    .absolute()
                    .top(px(38.0))
                    .right(space::SM)
                    .child(wipe_in("cards-wipe", self.cards_panel.clone())),
            ));
        }
        if let Some((panel, ..)) = &self.quick_open {
            col = col.child(deferred(
                div()
                    .absolute()
                    .top(space::MD)
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(panel.clone()),
            ));
        }
        match &self.bar {
            Some(bar) => div()
                .size_full()
                .flex()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(bar.clone())
                .child(div().flex_1().min_w_0().h_full().child(col))
                .into_any_element(),
            None => col.into_any_element(),
        }
    }
}
