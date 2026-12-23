//! One OS window onto the terminal hub: renders that window's pane tree (split panes with
//! tabs) from [`TerminalArea`]'s [`kiln_core::windows::Windows`] model. The main window and
//! every detached window use this same view; only the toolbar differs.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, DragMoveEvent, Entity, FocusHandle,
    Focusable, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Render, SharedString, Subscription, Window, canvas, deferred, div, img, point,
    prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Selectable, Sizable};
use kiln_core::layout::{
    Axis, Direction, DropZone, Layout, MAX_RATIO, MIN_RATIO, Node, Pane, PaneId, clamp_ratio,
};
use kiln_core::session::{Binding, SessionState};
use kiln_core::terminal::{TermMode, TerminalHandle, TerminalId};
use kiln_core::windows::{MAIN_WINDOW, WindowId};

use crate::activity_feed::ActivityFeed;
use crate::app::DIVIDER_STRETCH;
use crate::browser_panel::BrowserPanel;
use crate::cards_model::PanelTarget;
use crate::cards_panel::CardsPanel;
use crate::chips::Chip;
use crate::diff_view::DiffView;
use crate::doc_view::DocView;
use crate::file_view::FileView;
use crate::motion::{grow, rubber_clamp, settle, wipe_in};
use crate::quick_open::{QuickOpen, QuickOpenAnywhere, QuickOpenEvent, QuickOpenPanel};
use crate::session_bar::{Launch, SessionBar, kind_icon};
use crate::terminal_area::{
    ClosePane, CloseTab, DetachTab, DimmedPanes, FocusDown, FocusLeft, FocusRight, FocusUp, NewTab,
    NextTab, PaneBounds, PrevTab, RedockTab, SplitDown, SplitRight, TerminalArea, doc_target,
    drag_source,
};
use crate::terminal_header::{Header, short_folder};
use crate::terminal_view::TerminalView;
use crate::ticker::Ticker;
use crate::tokens::{HIT_TARGET, TAB_BAR, radius, space, split_line, term, text};
use crate::ui::hit_box;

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
    labels: HashMap<TerminalId, String>,
    views: HashMap<TerminalId, Entity<TerminalView>>,
    docs: HashMap<TerminalId, Entity<DocView>>,
    diffs: HashMap<TerminalId, Entity<DiffView>>,
    files: HashMap<TerminalId, Entity<FileView>>,
    /// Tabs with a Session browser, and the panels that are open.
    browsers: HashSet<TerminalId>,
    panels: HashMap<TerminalId, Entity<BrowserPanel>>,
    chips: Vec<Chip>,
    headers: HashMap<TerminalId, Header>,
    focused_window: bool,
    /// The pane and zone a dragged tab would land in.
    drop: Option<(PaneId, DropZone)>,
    numbers: HashMap<TerminalId, u32>,
    kinds: HashMap<TerminalId, Launch>,
    notice: Option<String>,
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
                let active = window.is_window_active();
                this.area.update(cx, |a, _| {
                    a.set_window_active(this.id, active);
                    if active {
                        a.window_activated(this.id);
                    }
                });
            }),
        );
        // A window that opens with the keyboard sees no change.
        if window.is_window_active() {
            area.update(cx, |a, _| a.set_window_active(id, true));
        }
        let cards_panel = cx.new(|cx| CardsPanel::new(area.clone(), id, cx));
        let ticker = cx.new(|cx| Ticker::new(area.clone(), id, cards_panel.clone(), cx));
        let feed = cx.new(|cx| ActivityFeed::new(area.clone(), id, cx));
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
            feed,
            focus: cx.focus_handle(),
            drag: None,
            split_bounds: Rc::default(),
            quick_open: None,
            _subs: subs,
        }
    }

    /// The Ticker strip of this window.
    pub fn ticker(&self) -> &Entity<Ticker> {
        &self.ticker
    }

    /// The Catch up button: the card panel on "Since you last looked".
    pub fn toggle_catch_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cards_panel.update(cx, |p, pcx| {
            p.toggle(PanelTarget::CatchUp, None, window, pcx)
        });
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
        let mut headers = HashMap::new();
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
                // Until the first poll, the folder the shell was started in.
                let header = a.header(t).cloned().unwrap_or_else(|| Header {
                    folder: v.read(cx).handle().spec().cwd.clone(),
                    ..Header::default()
                });
                headers.insert(t, header);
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
            kinds: layout
                .terminal_ids()
                .into_iter()
                .map(|t| (t, a.kind(t)))
                .collect(),
            numbers: a
                .numbers()
                .list()
                .into_iter()
                .map(|(n, t)| (t, n))
                .collect(),
            chips: a.chips(),
            headers,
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

    /// The small header above a terminal: its Session number, folder and branch and, for a
    /// Ticket Session while Tickets are on, the Ticket and its Working Doc.
    fn render_header(&self, snap: &Snap, id: TerminalId, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let header = snap.headers.get(&id).cloned().unwrap_or_default();
        let chip = snap.chips.iter().find(|c| c.terminal == id);
        let folder = header
            .folder
            .as_deref()
            .map(|f| short_folder(f, std::env::home_dir().as_deref()));
        // A row of chips, as above the panes in the visual target.
        let pill = |theme: &gpui_component::Theme| {
            div()
                .flex()
                .items_center()
                .px(space::SM)
                .h(px(22.0))
                .rounded(radius::MD)
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.foreground)
                .whitespace_nowrap()
        };
        let mut row = div()
            .id(SharedString::from(format!("header-{}", id.0)))
            .flex()
            .flex_none()
            .items_center()
            .gap(space::SM)
            .h(TAB_BAR)
            .px(space::SM)
            .overflow_hidden()
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.border)
            .text_size(text::SMALL)
            .text_color(theme.muted_foreground)
            .children(
                snap.numbers
                    .contains_key(&id)
                    .then(|| kind_icon(id, "header-kind", snap.kinds[&id], &theme)),
            )
            .children(snap.numbers.get(&id).map(|n| {
                div()
                    .flex_none()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child(n.to_string())
            }))
            .children(chip.map(|c| {
                div()
                    .flex_none()
                    .size(space::SM)
                    .rounded_full()
                    .bg(match c.state {
                        SessionState::Running => theme.success,
                        SessionState::Starting => theme.warning,
                        SessionState::Ended => theme.muted_foreground,
                    })
            }))
            .children(folder.map(|f| pill(&theme).min_w_0().child(div().truncate().child(f))))
            .children(header.branch.map(|b| {
                pill(&theme)
                    .min_w_0()
                    .max_w(px(220.0))
                    .child(div().truncate().child(format!("\u{2387} {b}")))
            }))
            .child(div().flex_1());
        // With Tickets off every chip reads as Scratch: nothing below shows.
        let Some((chip, target)) = chip.and_then(|c| Some((c, doc_target(&c.binding)?))) else {
            return row.into_any_element();
        };
        let name = if chip.title.is_empty() {
            chip.label.clone()
        } else {
            format!("{}  {}", chip.label, chip.title)
        };
        let ticket = Button::new(SharedString::from(format!("header-ticket-{}", id.0)))
            .outline()
            .xsmall()
            .h(HIT_TARGET)
            .border_color(theme.primary)
            .label(name);
        match &chip.binding {
            Binding::Ticket(ticket_id) => {
                let ticket_id = ticket_id.clone();
                row = row.child(ticket.on_click(
                    self.on::<ClickEvent>(move |a, _, acx| a.open_ticket(&ticket_id, acx)),
                ));
            }
            Binding::External { id: external, url } => {
                let (stub_id, stub_url, link) = (external.clone(), url.clone(), url.clone());
                row = row.child(ticket.on_click(self.on::<ClickEvent>(move |a, _, acx| {
                    if let Err(e) = a.open_external_stub(&stub_id, &stub_url) {
                        a.set_notice(format!("Stub: {e}"), acx);
                    }
                })));
                if crate::markdown::safe_url(&link) {
                    row = row.child(
                        Button::new(SharedString::from(format!("header-link-{}", id.0)))
                            .outline()
                            .xsmall()
                            .h(HIT_TARGET)
                            .label("Open link")
                            .on_click(move |_: &ClickEvent, _, cx| cx.open_url(&link)),
                    );
                }
            }
            Binding::Scratch => {}
        }
        let label = if header.has_doc {
            "Working Doc"
        } else {
            "Create Working Doc"
        };
        if let Some(path) = header.html_doc.clone() {
            row = row.child(
                Button::new(SharedString::from(format!("header-doc-source-{}", id.0)))
                    .outline()
                    .xsmall()
                    .h(HIT_TARGET)
                    .label("Open as file")
                    .on_click(self.on::<ClickEvent>(move |a, _, acx| {
                        if let Err(e) = a.open_file(&path, acx) {
                            a.set_notice(format!("Working Doc: {e}"), acx);
                        }
                    })),
            );
        }
        row.child(
            Button::new(SharedString::from(format!("header-doc-{}", id.0)))
                .outline()
                .xsmall()
                .h(HIT_TARGET)
                .label(label)
                .on_click(self.on::<ClickEvent>(move |a, w, acx| {
                    if let Err(e) = a.open_working_doc(w, &target, true, acx) {
                        a.set_notice(format!("Working Doc: {e}"), acx);
                    }
                })),
        )
        .into_any_element()
    }

    /// The status bar and the card panel: `(bar, under_button)`. A panel opened from a chip is
    /// part of the bar and grows up out of that chip; one opened by the Catch up button is
    /// returned separately, to hang from the top under the button.
    fn render_status(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let panel = self.cards_panel.read(cx);
        let (open, origin) = (panel.is_open(cx), panel.origin());
        let wipe = grow(
            "cards-grow",
            open,
            origin.is_some(),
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
        match (wipe, origin) {
            (Some(wipe), Some(chip)) => {
                let place = div().absolute().bottom_full();
                let place = match self.ticker.read(cx).anchor(chip) {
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
                // Stretched past its limit while dragged, springing back on release.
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

    fn render_pane(&self, snap: &Snap, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let pane_id: PaneId = pane.id;
        let focused = snap.focused_window && snap.layout.focus() == pane_id;
        let theme = cx.theme().clone();
        let mut bar = div()
            .relative()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(2.0))
            .px(px(6.0))
            .h(TAB_BAR)
            .overflow_hidden()
            .bg(theme.tab_bar);
        for (i, tab) in pane.tabs.iter().enumerate() {
            let active = i == pane.active;
            let terminal = tab.terminal;
            let label = snap.labels.get(&terminal).cloned().unwrap_or_default();
            let number = snap.numbers.get(&terminal).copied();
            let in_terminal = snap.views.contains_key(&terminal)
                && !snap.docs.contains_key(&terminal)
                && !snap.files.contains_key(&terminal)
                && !snap.diffs.contains_key(&terminal);
            // The active tab takes the colours of what it shows.
            let surface = if in_terminal {
                (gpui::rgb(term::BG).into(), gpui::rgb(term::FG).into())
            } else {
                (theme.background, theme.foreground)
            };
            bar = bar.child(self.render_tab(
                pane_id,
                terminal,
                number.map(|n| (n, snap.kinds[&terminal])),
                label,
                (active, surface),
                &theme,
            ));
        }
        let active = pane.active_tab().map(|t| t.terminal);
        // Only the very first pane of an empty window says how to start.
        let empty = if snap.layout.terminal_ids().is_empty() {
            "No terminals yet. Start Claude or a Shell from the bar on the left."
        } else {
            "No terminals in this pane"
        };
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
                    .bg(theme.tab_bar)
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
                            .child(terminal_surface(snap.views[&t].clone())),
                    )
                    .child(div().flex_none().w(relative(0.5)).h_full().child(wipe_in(
                        SharedString::from(format!("browser-wipe-{}", t.0)),
                        panel.clone(),
                    ))),
                None => div()
                    .size_full()
                    .child(terminal_surface(snap.views[&t].clone())),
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
        let header = active
            .filter(|t| snap.views.contains_key(t))
            .map(|t| self.render_header(snap, t, cx));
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
        // A pane being dropped onto shows its preview undimmed.
        let dim = preview.is_none()
            && is_dimmed(snap.layout.panes().len(), snap.layout.focus() == pane_id);
        div()
            .id(SharedString::from(format!("pane-{}", pane_id.0)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .border_1()
            // A quiet cue: the accent at low strength, and only when there is a choice.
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
            .children((!pane.tabs.is_empty()).then_some(bar))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .children(header)
                    .child(div().flex_1().min_h_0().child(body))
                    .children(preview),
            )
            .children(dim.then(|| dim_overlay(dimmed, (wid, pane_id))))
            .into_any_element()
    }

    fn render_tab(
        &self,
        pane: PaneId,
        terminal: TerminalId,
        number: Option<(u32, Launch)>,
        label: String,
        (active, (surface, ink)): (bool, (Hsla, Hsla)),
        theme: &gpui_component::Theme,
    ) -> AnyElement {
        let select = self.area.clone();
        let close = self.area.clone();
        let hover = theme.border;
        let drag = DragTab {
            terminal,
            label: match number {
                Some((n, _)) => format!("{n}  {label}").into(),
                None => label.clone().into(),
            },
            grab: Point::default(),
        };
        let (dropped, wid, accent) = (self.area.clone(), self.id, theme.primary);
        div()
            .id(SharedString::from(format!("tab-{}", terminal.0)))
            .flex()
            .items_center()
            .pl(space::MD)
            .h(HIT_TARGET)
            .max_w(px(260.0))
            .rounded_tl(radius::MD)
            .rounded_tr(radius::MD)
            .text_size(text::SMALL)
            .cursor_pointer()
            .when(active, |d| d.bg(surface).text_color(ink))
            .when(!active, |d| d.text_color(theme.muted_foreground))
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                select.update(cx, |a, acx| a.activate(terminal, acx));
            })
            .on_drag(drag, DragTab::ghost)
            // Dropped on a tab: it takes the place before this one.
            .drag_over::<DragTab>(move |style, _, _, _| style.border_l_2().border_color(accent))
            .on_drop(move |tab: &DragTab, _, cx| {
                let dragged = tab.terminal;
                dropped.update(cx, |a, acx| {
                    let target = (wid, pane, DropZone::Center);
                    a.drop_tab(dragged, target, Some(terminal), acx);
                });
            })
            .children(number.map(|(_, kind)| {
                div()
                    .flex_none()
                    .pr(space::XS)
                    .child(kind_icon(terminal, "tab-kind", kind, theme))
            }))
            .children(number.map(|(n, _)| {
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

/// The dark surface around a terminal's cells.
fn terminal_surface(view: Entity<TerminalView>) -> Div {
    div()
        .size_full()
        .px(space::MD)
        .py(space::SM)
        .bg(gpui::rgb(term::BG))
        .child(view)
}

impl Focusable for TerminalWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.snapshot(cx);
        // With no terminal to take the keyboard (none at launch), the window's keys still work.
        // A terminal or file that wants it takes it when it renders, after this.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let tree = self.render_node(&snap, snap.layout.root(), Vec::new(), window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;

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
