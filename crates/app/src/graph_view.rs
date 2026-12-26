//! A graph tab (60.2, `docs/UI.md`, "Graph tabs"): one Ticket on top, a row of boxes per level
//! of sub-Tickets, and the lines between them. `core` places the boxes; a [`GraphTree`] of the
//! tab's own reads the graph and fills a grown box.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::accesskit::Role;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight, Hsla, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, Point, Render,
    ScrollDelta, ScrollEvent, SharedString, Subscription, Window, canvas, div, point, prelude::*,
    px,
};
use gpui_base::{Transition, transition};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon};
use kiln_core::graph::layout::{
    self, BOX_HEIGHT, BOX_WIDTH, PULL_GAP, PULL_HEIGHT, Placement, Slot,
};
use kiln_core::graph::{EdgeKind, Graph, Node, Status};
use kiln_core::layout::Direction;
use kiln_core::ticket::TicketId;

use crate::graph_tree::{GraphTree, card_pulls, icon, word};
use crate::motion::{ease_out, expand, rubber_clamp, wipe_in};
use crate::terminal_area::TerminalArea;
use crate::tokens::motion::NORMAL;
use crate::tokens::{self, radius, space, text};

const MAX_ZOOM: f32 = 2.0;
/// The least zoom a step or the wheel goes to; **all of it** may go further.
const MIN_ZOOM: f32 = 0.25;
const ZOOM_STEP: f32 = 1.2;
/// Free space kept around the graph.
const MARGIN: f32 = 24.0;
/// How far the graph stretches past an edge.
const STRETCH: f32 = 80.0;
/// A wheel that has been still this long has ended.
const WHEEL_END: Duration = Duration::from_millis(150);
/// Pixels per line of a mouse wheel.
const WHEEL_LINE: f32 = 40.0;
const LINE_WIDTH: f32 = 1.5;
const ARROW: f32 = 7.0;

/// The least and greatest offset of `content` within `view`: all of it may be anywhere inside a
/// larger view, and a larger content may be moved until its far edge shows.
fn limits(content: f32, view: f32) -> (f32, f32) {
    let spare = view - content - 2.0 * MARGIN;
    (MARGIN + spare.min(0.0), MARGIN + spare.max(0.0))
}

/// The offset along one axis that shows the span from `start`, `size` long: unchanged when the
/// span is already inside the view or, being longer than the view, already fills it.
fn into_view(offset: f32, start: f32, size: f32, view: f32) -> f32 {
    let (near, far) = (MARGIN - start, view - MARGIN - start - size);
    offset.clamp(near.min(far), near.max(far))
}

fn shown_part(top: f32, whole: f32, frame: f32, head: f32, view: f32, inside: bool) -> (f32, f32) {
    let fits = view - 2.0 * MARGIN;
    if inside {
        let size = frame.min(fits);
        (top + frame - size, size)
    } else if whole > fits {
        (top, head)
    } else {
        (top, whole)
    }
}

/// Whether any of the span, with the free space around it, is inside the view.
fn overlaps(start: f32, size: f32, view: f32) -> bool {
    start - MARGIN < view && start + size + MARGIN > 0.0
}

/// A box where it is drawn, in the graph's own units.
#[derive(Debug, Clone, Copy)]
struct Spot {
    x: f32,
    y: f32,
    height: f32,
}

pub struct GraphView {
    ticket: TicketId,
    area: Entity<TerminalArea>,
    tree: Entity<GraphTree>,
    focus: FocusHandle,
    boxes: HashMap<TicketId, FocusHandle>,
    frames: HashMap<TicketId, FocusHandle>,
    last_focused: Option<FocusHandle>,
    placement: Placement,
    zoom: f32,
    /// Where the graph's top left is in the view; `None` until the view has been measured.
    pan: Option<(f32, f32)>,
    /// The pointer and the pan when a drag began.
    drag: Option<(Point<Pixels>, (f32, f32))>,
    take_focus: bool,
    /// Set while the graph springs back from past an edge.
    spring: bool,
    /// The wheel is turning.
    wheeling: bool,
    wheel: u64,
    wheeled: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// What each grown box has grown by, in the graph's units.
    grown: HashMap<TicketId, f32>,
    /// Boxes that have been left undrawn for being out of view: they are not new, so they come
    /// back without the mask. Besides what is in view, a draw takes the focused box with its
    /// neighbours, so that Tab has somewhere to go, and grown boxes, which would grow again.
    culled: HashSet<TicketId>,
    /// The boxes of the last draw.
    #[cfg(test)]
    drawn: Vec<TicketId>,
    _subs: [Subscription; 2],
}

impl GraphView {
    pub fn new(ticket: TicketId, area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        let tree = cx.new(|cx| GraphTree::new(area.clone(), cx));
        let subs = [
            cx.observe(&area, |_, _, cx| cx.notify()),
            cx.observe(&tree, |_, _, cx| cx.notify()),
        ];
        Self {
            ticket,
            area,
            tree,
            focus: cx.focus_handle(),
            boxes: HashMap::new(),
            frames: HashMap::new(),
            last_focused: None,
            placement: Placement::default(),
            zoom: 1.0,
            pan: None,
            drag: None,
            take_focus: false,
            spring: false,
            wheeling: false,
            wheel: 0,
            wheeled: false,
            bounds: Rc::default(),
            grown: HashMap::new(),
            culled: HashSet::new(),
            #[cfg(test)]
            drawn: Vec::new(),
            _subs: subs,
        }
    }

    /// Takes the keyboard at the next draw, unless a box of this graph has it.
    pub fn request_focus(&mut self, cx: &mut Context<Self>) {
        self.take_focus = true;
        cx.notify();
    }

    fn size(&self) -> (f32, f32) {
        let size = self.bounds.get().size;
        (f32::from(size.width), f32::from(size.height))
    }

    fn pan_limits(&self) -> ((f32, f32), (f32, f32)) {
        let (w, h) = self.size();
        (
            limits(self.placement.width * self.zoom, w),
            limits(self.placement.height * self.zoom, h),
        )
    }

    /// The top of the graph, centred.
    fn start(&self) -> (f32, f32) {
        let (w, _) = self.size();
        ((w - self.placement.width * self.zoom) / 2.0, MARGIN)
    }

    /// Ends a drag or a turn of the wheel: what went past an edge comes back.
    fn settle_back(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        self.wheeling = false;
        let ((left, right), (top, bottom)) = self.pan_limits();
        if let Some((x, y)) = self.pan {
            self.pan = Some((x.clamp(left, right), y.clamp(top, bottom)));
            self.spring = true;
        }
        cx.notify();
    }

    /// Zooms to `zoom`, keeping what is at `at` (from the view's top left) where it is.
    fn zoom_at(&mut self, zoom: f32, at: (f32, f32), cx: &mut Context<Self>) {
        let zoom = zoom.clamp(MIN_ZOOM.min(self.zoom), MAX_ZOOM);
        let (x, y) = self.pan.unwrap_or_else(|| self.start());
        let scale = zoom / self.zoom;
        self.zoom = zoom;
        let ((left, right), (top, bottom)) = self.pan_limits();
        self.pan = Some((
            (at.0 - (at.0 - x) * scale).clamp(left, right),
            (at.1 - (at.1 - y) * scale).clamp(top, bottom),
        ));
        self.spring = false;
        self.wheeling = false;
        cx.notify();
    }

    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        let (w, h) = self.size();
        self.zoom_at(self.zoom * factor, (w / 2.0, h / 2.0), cx);
    }

    /// The whole graph in the view, at most at its own size.
    fn show_all(&mut self, cx: &mut Context<Self>) {
        let (w, h) = self.size();
        let (wide, high) = (self.placement.width, self.placement.height);
        if wide <= 0.0 || high <= 0.0 {
            return;
        }
        self.zoom = ((w - 2.0 * MARGIN) / wide)
            .min((h - 2.0 * MARGIN) / high)
            .clamp(0.02, 1.0);
        self.pan = Some(((w - wide * self.zoom) / 2.0, (h - high * self.zoom) / 2.0));
        self.spring = false;
        cx.notify();
    }

    /// Moves the graph so that the box at `at` of the placement is in the view.
    fn reveal(&mut self, at: usize, inside: bool) {
        let (Some((x, y)), Some(placed)) = (self.pan, self.placement.boxes.get(at)) else {
            return;
        };
        let (w, h) = self.size();
        let z = self.zoom;
        let grown = self.grown.get(&placed.id).copied().unwrap_or_default();
        let (top, size) = shown_part(
            placed.y * z,
            placed.height * z,
            (BOX_HEIGHT + grown) * z,
            BOX_HEIGHT * z,
            h,
            inside,
        );
        let next = (
            into_view(x, placed.x * z, BOX_WIDTH * z, w),
            into_view(y, top, size, h),
        );
        if next != (x, y) {
            self.pan = Some(next);
            self.spring = true;
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let direction = match k.key.as_str() {
            "left" => Direction::Left,
            "right" => Direction::Right,
            "up" => Direction::Up,
            "down" => Direction::Down,
            "+" | "=" => return self.handled(cx, |this, cx| this.zoom_by(ZOOM_STEP, cx)),
            "-" => return self.handled(cx, |this, cx| this.zoom_by(1.0 / ZOOM_STEP, cx)),
            "0" => return self.handled(cx, Self::show_all),
            _ => return,
        };
        cx.stop_propagation();
        let focused = self.focused(window, cx);
        let next = match focused {
            Some(from) => self.placement.step(from, direction),
            None => (!self.placement.boxes.is_empty()).then_some(0),
        };
        let Some(at) = next else { return };
        let handle = self
            .boxes
            .entry(self.placement.boxes[at].id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true));
        window.focus(handle, cx);
        self.reveal(at, false);
        cx.notify();
    }

    fn handled(&mut self, cx: &mut Context<Self>, run: impl FnOnce(&mut Self, &mut Context<Self>)) {
        cx.stop_propagation();
        run(self, cx);
    }

    /// The box with the keyboard, as an index into the placement.
    fn focused(&self, window: &Window, cx: &App) -> Option<usize> {
        self.placement.boxes.iter().position(|b| {
            self.boxes
                .get(&b.id)
                .is_some_and(|handle| handle.is_focused(window))
                || self
                    .frames
                    .get(&b.id)
                    .is_some_and(|frame| frame.contains_focused(window, cx))
        })
    }

    pub(crate) fn is_grown(&self, ticket: &TicketId, cx: &App) -> bool {
        self.tree.read(cx).is_grown(ticket)
    }

    pub(crate) fn expanded(&self, ticket: &TicketId, cx: &App) -> bool {
        self.zoom >= 1.0 && self.is_grown(ticket, cx)
    }

    /// Grows the Ticket's box, or lets it shrink back. A box grows at its own size or larger, so
    /// that what is in it can be read and pressed.
    pub fn toggle(&mut self, ticket: &TicketId, cx: &mut Context<Self>) {
        let zoomed_out = self.zoom < 1.0;
        if !zoomed_out || !self.is_grown(ticket, cx) {
            self.tree.update(cx, |t, cx| t.toggle(ticket, cx));
        }
        if zoomed_out && self.is_grown(ticket, cx) {
            let found = self.placement.boxes.iter().find(|b| b.id == *ticket);
            if let (Some(b), Some((x, y))) = (found, self.pan) {
                let at = (x + (b.x + BOX_WIDTH / 2.0) * self.zoom, y + b.y * self.zoom);
                self.zoom_at(1.0, at, cx);
            }
        }
        cx.notify();
    }

    fn scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let (dx, dy) = match ev.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(l) => (l.x * WHEEL_LINE, l.y * WHEEL_LINE),
        };
        if ev.modifiers.control || ev.modifiers.platform {
            let origin = self.bounds.get().origin;
            let at = (
                f32::from(ev.position.x - origin.x),
                f32::from(ev.position.y - origin.y),
            );
            let turn = if dy == 0.0 { dx } else { dy };
            self.zoom_at(self.zoom * ZOOM_STEP.powf(turn / WHEEL_LINE), at, cx);
            self.wheeled = true;
            return;
        }
        let (x, y) = self.pan.unwrap_or_else(|| self.start());
        let ((left, right), (top, bottom)) = self.pan_limits();
        self.pan = Some((
            (x + dx).clamp(left - STRETCH * 4.0, right + STRETCH * 4.0),
            (y + dy).clamp(top - STRETCH * 4.0, bottom + STRETCH * 4.0),
        ));
        self.spring = false;
        self.wheeling = true;
        self.wheel += 1;
        let turn = self.wheel;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WHEEL_END).await;
            let _ = this.update(cx, |this, cx| {
                if this.wheel == turn && this.drag.is_none() {
                    this.settle_back(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Starts a drag, unless the press is on a box.
    fn press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let origin = self.bounds.get().origin;
        let (x, y) = self.pan.unwrap_or_else(|| self.start());
        let at = (
            (f32::from(ev.position.x - origin.x) - x) / self.zoom,
            (f32::from(ev.position.y - origin.y) - y) / self.zoom,
        );
        let on_box = self.placement.boxes.iter().any(|b| {
            (b.x..b.x + BOX_WIDTH).contains(&at.0) && (b.y..b.y + b.height).contains(&at.1)
        });
        if !on_box {
            window.focus(&self.focus, cx);
            self.drag = Some((ev.position, (x, y)));
            self.spring = false;
        }
    }

    fn drag_to(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((from, (x, y))) = self.drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.settle_back(cx);
            return;
        }
        self.pan = Some((
            x + f32::from(ev.position.x - from.x),
            y + f32::from(ev.position.y - from.y),
        ));
        cx.notify();
    }

    fn node_box(
        &mut self,
        node: &Node,
        repo: Option<&str>,
        spot: Spot,
        at: (f32, f32),
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let z = self.zoom;
        let theme = cx.theme();
        let (muted, border, ground, ring) = (
            theme.muted_foreground,
            theme.border,
            theme.background,
            theme.ring,
        );
        let tint: Hsla = tokens::graph_status(node.status, theme);
        let id = node.id.to_string();
        let status = word(node);
        let mut name = format!("{id} {}, {status}", node.title);
        if let Some(n) = node.pull {
            let repo = repo.map(|r| format!(" in {r}")).unwrap_or_default();
            name = format!("{name}, pull request {n}{repo}");
        }
        let blockers: Vec<String> = node.blockers.iter().map(ToString::to_string).collect();
        if !blockers.is_empty() {
            name = format!("{name}, blocked by {}", blockers.join(", "));
        }
        if node.in_cycle {
            name.push_str(", in a cycle");
        }
        let handle = self
            .boxes
            .entry(node.id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let tip = SharedString::from(status);
        let ticket = node.id.clone();
        let note = if !blockers.is_empty() {
            Some(format!("Blocked by {}", blockers.join(", ")))
        } else {
            node.in_cycle.then(|| "In a cycle".to_owned())
        };
        let badge = div()
            .absolute()
            .top(px(-8.0 * z))
            .right(px(-8.0 * z))
            .size(px(22.0 * z))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(ground)
            .border_1()
            .border_color(tint)
            .child(
                Icon::empty()
                    .path(icon(node))
                    .size(px(13.0 * z))
                    .text_color(tint),
            );
        let head = div()
            .id(SharedString::from(format!("graph-box-{id}")))
            .role(Role::Button)
            .aria_label(SharedString::from(name))
            .aria_expanded(self.expanded(&node.id, cx))
            .track_focus(&handle)
            .tab_index(0)
            .flex()
            .flex_col()
            .justify_center()
            .h(px(BOX_HEIGHT * z))
            .px(px(f32::from(space::MD) * z))
            .rounded(radius::MD)
            .focus_visible(move |s| s.bg(ring.opacity(0.15)))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&ticket, cx)))
            .child(
                div()
                    .text_size(px(f32::from(text::SMALL) * z))
                    .font_weight(FontWeight::BOLD)
                    .child(id.clone()),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(f32::from(text::SMALL) * z))
                    .child(node.title.clone()),
            )
            .children(note.map(|note| {
                div()
                    .truncate()
                    .text_size(px(f32::from(text::CAPTION) * z))
                    .text_color(muted)
                    .child(note)
            }));
        let pull = node.pull.map(|n| {
            let words = match repo {
                Some(repo) => format!("{repo} #{n}"),
                None => format!("#{n}"),
            };
            div()
                .mt(px(PULL_GAP * z))
                .h(px(PULL_HEIGHT * z))
                .mx(px(f32::from(space::MD) * z))
                .px(px(f32::from(space::SM) * z))
                .flex()
                .items_center()
                .rounded(radius::MD)
                .border_1()
                .border_color(border)
                .bg(ground)
                .text_size(px(f32::from(text::CAPTION) * z))
                .text_color(muted)
                .child(div().truncate().child(words))
        });
        let details = self.details(node, z, cx);
        let framed = div()
            .rounded(radius::MD)
            .border_1()
            .border_color(tint)
            .bg(ground)
            .child(head)
            .child(details);
        let card = div().relative().child(framed).child(badge);
        let inner = div().child(card).children(pull);
        let inner = if self.culled.contains(&node.id) {
            inner.into_any_element()
        } else {
            wipe_in(SharedString::from(format!("graph-in-{id}")), inner).into_any_element()
        };
        div()
            .id(SharedString::from(format!("graph-slot-{id}")))
            .absolute()
            .left(px(at.0 + spot.x * z))
            .top(px(at.1 + spot.y * z))
            .w(px(BOX_WIDTH * z))
            .child(inner)
    }

    /// What a box has grown by, measured as it grows so that the rows below follow.
    fn details(&mut self, node: &Node, z: f32, cx: &mut Context<Self>) -> gpui::Div {
        let ticket = node.id.clone();
        let open = self.expanded(&ticket, cx);
        if !open && !self.grown.contains_key(&ticket) {
            return div();
        }
        let root = self.ticket.clone();
        let parent = node.id != root
            && self.placement.boxes.iter().enumerate().any(|(at, b)| {
                b.id == node.id && self.placement.step(at, Direction::Down).is_some()
            });
        let cards = card_pulls(self.area.read(cx));
        let content = self
            .tree
            .update(cx, |t, cx| t.details(node, &cards, parent, z, cx));
        let view = cx.entity().downgrade();
        let measured = self.grown.get(&ticket).copied().unwrap_or_default();
        let measure = canvas(
            move |bounds, _, cx| {
                let height = f32::from(bounds.size.height) / z;
                if (height - measured).abs() > 0.5 {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.grown.insert(ticket, height);
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let id = SharedString::from(format!("graph-grown-{}", node.id));
        let frame = self
            .frames
            .entry(node.id.clone())
            .or_insert_with(|| cx.focus_handle());
        div()
            .track_focus(frame)
            .relative()
            .overflow_hidden()
            .child(measure)
            .child(GrownDetails { id, open, content })
    }
}

/// [`expand`] for a place that has no window at hand.
#[derive(IntoElement)]
struct GrownDetails {
    id: SharedString,
    open: bool,
    content: gpui::AnyElement,
}

impl RenderOnce for GrownDetails {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        expand(self.id, self.open, self.content, window, cx)
    }
}

/// The lines, from the boxes as they are drawn: straight from a parent's foot to its sub-Ticket,
/// and dashed with an arrow from a blocker to what it blocks.
fn paint_lines(
    lines: &[(EdgeKind, usize, usize)],
    boxes: &[Slot],
    origin: Point<Pixels>,
    z: f32,
    (solid, dashed): (Hsla, Hsla),
    window: &mut Window,
) {
    let at = |x: f32, y: f32| point(origin.x + px(x * z), origin.y + px(y * z));
    let gap = layout::ROW_GAP;
    for &(kind, from, to) in lines {
        let (points, color): (Vec<(f32, f32)>, Hsla) = match kind {
            EdgeKind::ChildOf => {
                let (from, to) = (boxes[from], boxes[to]);
                let (a, b) = (from.x + BOX_WIDTH / 2.0, to.x + BOX_WIDTH / 2.0);
                let turn = to.y - gap / 2.0;
                (
                    vec![(a, from.y + from.height), (a, turn), (b, turn), (b, to.y)],
                    solid,
                )
            }
            EdgeKind::BlockedBy => (layout::blocker_path(boxes, from, to), dashed),
        };
        let mut path = PathBuilder::stroke(px(LINE_WIDTH));
        if kind == EdgeKind::BlockedBy {
            path = path.dash_array(&[px(6.0 * z), px(4.0 * z)]);
        }
        path.move_to(at(points[0].0, points[0].1));
        for &(x, y) in &points[1..] {
            path.line_to(at(x, y));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        if kind != EdgeKind::BlockedBy {
            continue;
        }
        let [.., before, end] = points[..] else {
            continue;
        };
        let (dx, dy) = (end.0 - before.0, end.1 - before.1);
        let long = dx.hypot(dy).max(f32::EPSILON);
        let (ux, uy) = (dx / long, dy / long);
        let mut head = PathBuilder::fill();
        head.move_to(at(end.0, end.1));
        for side in [0.5, -0.5] {
            head.line_to(at(
                end.0 - ARROW * (ux + side * uy),
                end.1 - ARROW * (uy - side * ux),
            ));
        }
        head.close();
        if let Ok(head) = head.build() {
            window.paint_path(head, color);
        }
    }
}

impl Focusable for GraphView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GraphView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tree.update(cx, |t, cx| t.read(window, cx));
        if std::mem::take(&mut self.take_focus) && self.focused(window, cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let area = self.area.read(cx);
        let cards = card_pulls(area);
        let tree = self.tree.read(cx);
        let graph: Graph = tree.graph(area, &cards);
        let repos: HashMap<TicketId, String> = graph
            .nodes
            .iter()
            .filter_map(|n| Some((n.id.clone(), tree.repo(&n.id)?.to_owned())))
            .collect();
        let read = tree.has_read();
        self.placement = layout::place(&graph, &self.ticket, |id| {
            self.grown.get(id).copied().unwrap_or_default()
        });

        let view = cx.entity().downgrade();
        let bounds = self.bounds.clone();
        let measure = canvas(
            move |new, _, cx| {
                if bounds.replace(new) != new {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let measured = self.size().0 > 0.0;
        if self.pan.is_none() && measured && !self.placement.boxes.is_empty() {
            self.pan = Some(self.start());
        }

        let hidden = self.frames.iter().find_map(|(id, frame)| {
            let lost = !self.expanded(id, cx) && frame.contains_focused(window, cx);
            lost.then(|| self.boxes.get(id).cloned()).flatten()
        });
        let wheeled = std::mem::take(&mut self.wheeled);
        if let Some(head) = hidden {
            window.focus(&head, cx);
            if wheeled {
                self.last_focused = Some(head);
            }
        }

        let focused = self.focused(window, cx);
        let handle = window.focused(cx);
        if handle != self.last_focused {
            if window.last_input_was_keyboard()
                && let Some(at) = focused
            {
                let head = self.boxes.get(&self.placement.boxes[at].id);
                let inside = !head.is_some_and(|head| head.is_focused(window));
                self.reveal(at, inside);
            }
            self.last_focused = handle;
        }

        let z = self.zoom;
        let (x, y) = self.pan.unwrap_or((MARGIN, MARGIN));
        let ((left, right), (top, bottom)) = self.pan_limits();
        let shown = if self.drag.is_some() || self.wheeling {
            (
                rubber_clamp(x, left, right, STRETCH),
                rubber_clamp(y, top, bottom, STRETCH),
            )
        } else {
            (x, y)
        };
        let back =
            Transition::new(if self.spring { NORMAL } else { Duration::ZERO }).ease(ease_out);
        let at = (
            transition("graph-pan-x", shown.0, back.clone(), window, cx),
            transition("graph-pan-y", shown.1, back, window, cx),
        );

        let glide = Transition::new(NORMAL).ease(ease_out);
        let mut spots = Vec::with_capacity(self.placement.boxes.len());
        for placed in &self.placement.boxes {
            let key = |axis: &str| SharedString::from(format!("graph-{axis}-{}", placed.id));
            spots.push(Spot {
                x: transition(key("x"), placed.x, glide.clone(), window, cx),
                y: transition(key("y"), placed.y, glide.clone(), window, cx),
                height: placed.height,
            });
        }
        let lines: Vec<(EdgeKind, usize, usize)> = self
            .placement
            .lines
            .iter()
            .map(|l| (l.kind, l.from, l.to))
            .collect();
        let slots: Vec<Slot> = self
            .placement
            .boxes
            .iter()
            .zip(&spots)
            .map(|(placed, spot)| Slot {
                level: placed.level,
                x: spot.x,
                y: spot.y,
                height: spot.height,
            })
            .collect();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let colors = (
            theme.border,
            tokens::graph_status(Status::NotStarted, theme),
        );
        let drawn = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let origin = bounds.origin + point(px(at.0), px(at.1));
                paint_lines(&lines, &slots, origin, z, colors, window);
            },
        )
        .absolute()
        .inset_0();

        let (w, h) = self.size();
        let placed = measured && self.pan.is_some();
        let mut order: Vec<(TicketId, Spot)> = Vec::new();
        let last = self.placement.boxes.len().saturating_sub(1);
        for (i, (b, spot)) in self.placement.boxes.iter().zip(spots).enumerate() {
            let seen = placed
                && overlaps(at.0 + spot.x * z, BOX_WIDTH * z, w)
                && overlaps(at.1 + spot.y * z, spot.height * z, h);
            if seen
                || focused.map_or(placed && (i == 0 || i == last), |f| f.abs_diff(i) <= 1)
                || self.grown.contains_key(&b.id)
                || self.tree.read(cx).is_grown(&b.id)
            {
                order.push((b.id.clone(), spot));
            } else if placed {
                self.culled.insert(b.id.clone());
            }
        }
        #[cfg(test)]
        {
            self.drawn = order.iter().map(|(id, _)| id.clone()).collect();
        }
        let boxes: Vec<_> = order
            .iter()
            .filter_map(|(id, spot)| {
                let node = graph.nodes.iter().find(|n| n.id == *id)?;
                Some(self.node_box(node, repos.get(id).map(String::as_str), *spot, at, cx))
            })
            .collect();
        let missing = (read && self.placement.boxes.is_empty()).then(|| {
            div()
                .p(space::LG)
                .text_size(text::SMALL)
                .text_color(muted)
                .child(format!("{} is not in this Workspace.", self.ticket))
        });
        div()
            .id("graph-view")
            .role(Role::Group)
            .aria_label(SharedString::from(format!("Graph of {}", self.ticket)))
            .key_context("GraphView")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key))
            .on_scroll(cx.listener(|this, ev, _, cx| this.scroll(ev, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|this, ev, _, cx| this.drag_to(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.is_some() {
                        this.settle_back(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.is_some() {
                        this.settle_back(cx);
                    }
                }),
            )
            .child(measure)
            .child(drawn)
            .children(boxes)
            .children(missing)
    }
}

#[cfg(test)]
impl GraphView {
    /// The boxes in the order a screen reader meets them, as `ID status`.
    pub(crate) fn reading_order(&self, cx: &App) -> Vec<String> {
        let area = self.area.read(cx);
        let graph = self.tree.read(cx).graph(area, &card_pulls(area));
        self.placement
            .boxes
            .iter()
            .filter_map(|b| graph.nodes.iter().find(|n| n.id == b.id))
            .map(|n| format!("{} {}", n.id, word(n)))
            .collect()
    }

    pub(crate) fn focused_box(&self, window: &Window, cx: &App) -> Option<String> {
        self.focused(window, cx)
            .map(|at| self.placement.boxes[at].id.to_string())
    }

    /// Where a box is in the graph's units, and what it has grown by.
    pub(crate) fn spot(&self, ticket: &TicketId) -> Option<(f32, f32, f32)> {
        let b = self.placement.boxes.iter().find(|b| b.id == *ticket)?;
        Some((
            b.x,
            b.y,
            self.grown.get(ticket).copied().unwrap_or_default(),
        ))
    }

    pub(crate) fn shows(&self, ticket: &TicketId) -> bool {
        let (Some((x, _)), Some(b)) = (
            self.pan,
            self.placement.boxes.iter().find(|b| b.id == *ticket),
        ) else {
            return false;
        };
        let left = x + b.x * self.zoom;
        left >= 0.0 && left + BOX_WIDTH * self.zoom <= self.size().0
    }

    pub(crate) fn head_focused(&self, window: &Window) -> Option<String> {
        self.boxes
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(id, _)| id.to_string())
    }

    pub(crate) fn shows_head(&self, ticket: &TicketId) -> bool {
        self.shows_span(ticket, |_| (0.0, BOX_HEIGHT))
    }

    pub(crate) fn shows_foot(&self, ticket: &TicketId) -> bool {
        self.shows_span(ticket, |grown| (BOX_HEIGHT + grown - 36.0, 36.0))
    }

    fn shows_span(&self, ticket: &TicketId, span: impl Fn(f32) -> (f32, f32)) -> bool {
        let (Some((_, y)), Some(b)) = (
            self.pan,
            self.placement.boxes.iter().find(|b| b.id == *ticket),
        ) else {
            return false;
        };
        let (from, size) = span(self.grown.get(ticket).copied().unwrap_or_default());
        let top = y + (b.y + from) * self.zoom;
        top >= 0.0 && top + size * self.zoom <= self.size().1
    }

    pub(crate) fn origin(&self) -> Point<Pixels> {
        self.bounds.get().origin
    }

    pub(crate) fn pan(&self) -> (f32, f32) {
        self.pan.unwrap_or_default()
    }

    pub(crate) fn tree(&self) -> &Entity<GraphTree> {
        &self.tree
    }

    pub(crate) fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The Tickets whose boxes the last draw drew.
    pub(crate) fn drawn(&self) -> Vec<String> {
        self.drawn.iter().map(ToString::to_string).collect()
    }

    pub(crate) fn view_width(&self) -> f32 {
        self.size().0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_graph_stays_in_view_and_a_large_one_shows_its_far_edge() {
        assert_eq!(limits(100.0, 500.0), (MARGIN, 376.0));
        assert_eq!(limits(1000.0, 500.0), (-524.0, MARGIN));
    }

    #[test]
    fn a_box_already_in_view_does_not_move_the_pan() {
        assert_eq!(into_view(100.0, 50.0, 240.0, 800.0), 100.0);
        assert_eq!(into_view(-500.0, 50.0, 240.0, 800.0), MARGIN - 50.0);
        assert_eq!(into_view(900.0, 50.0, 240.0, 800.0), 486.0);
        assert_eq!(into_view(-100.0, 0.0, 1000.0, 500.0), -100.0);
        assert_eq!(into_view(200.0, 0.0, 1000.0, 500.0), MARGIN);
    }

    #[test]
    fn the_part_of_a_box_to_show_follows_the_keyboard() {
        let show = |view, inside| shown_part(100.0, 250.0, 220.0, 68.0, view, inside);
        assert_eq!(show(500.0, false), (100.0, 250.0));
        assert_eq!(show(500.0, true), (100.0, 220.0));
        assert_eq!(show(200.0, false), (100.0, 68.0));
        assert_eq!(show(200.0, true), (168.0, 152.0));
    }

    #[test]
    fn only_a_span_near_the_view_overlaps_it() {
        assert!(overlaps(0.0, 100.0, 500.0));
        assert!(overlaps(-100.0, 100.0, 500.0));
        assert!(!overlaps(-100.0 - MARGIN, 100.0, 500.0));
        assert!(!overlaps(500.0 + MARGIN, 100.0, 500.0));
    }
}
