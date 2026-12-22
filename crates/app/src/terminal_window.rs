//! One OS window onto the terminal hub: renders that window's pane tree (split panes with
//! tabs) from [`TerminalArea`]'s [`kiln_core::windows::Windows`] model. The main window and
//! every detached window use this same view; only the toolbar differs.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, SharedString,
    Subscription, Window, canvas, deferred, div, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, IconName, Selectable, Sizable};
use kiln_core::cards::{Card, CardKind};
use kiln_core::layout::{Axis, Direction, Layout, Node, Pane, PaneId, WindowRect};
use kiln_core::session::{Binding, SessionState};
use kiln_core::terminal::TerminalId;
use kiln_core::windows::{MAIN_WINDOW, WindowId};

use crate::browser_panel::BrowserPanel;
use crate::cards_panel::CardsPanel;
use crate::chips::Chip;
use crate::diff_view::DiffView;
use crate::doc_view::DocView;
use crate::motion::{IconSwap, expand, pulse, wipe_in};
use crate::terminal_area::{
    ClosePane, CloseTab, DetachTab, FocusDown, FocusLeft, FocusRight, FocusUp, NewTab, NextTab,
    PrevTab, RedockTab, SplitDown, SplitRight, TerminalArea, doc_target,
};
use crate::terminal_view::TerminalView;
use crate::ticker::Ticker;
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::{Pulses, hit_box};

struct Drag {
    path: Vec<bool>,
    axis: Axis,
}

/// Everything a render needs, copied out of the hub so no borrow of it is held while building
/// elements.
struct Snap {
    layout: Layout,
    labels: HashMap<TerminalId, String>,
    views: HashMap<TerminalId, Entity<TerminalView>>,
    docs: HashMap<TerminalId, Entity<DocView>>,
    diffs: HashMap<TerminalId, Entity<DiffView>>,
    /// Tabs with a Session browser, and the panels that are open.
    browsers: HashSet<TerminalId>,
    panels: HashMap<TerminalId, Entity<BrowserPanel>>,
    chips: Vec<Chip>,
    expanded: Option<String>,
    expanded_has_doc: bool,
    focused_window: bool,
    others: Vec<(WindowId, String)>,
    saved_names: Vec<String>,
    name: Entity<InputState>,
    session_input: Entity<InputState>,
    session_prompt: bool,
    use_worktree: bool,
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
    split_bounds: Rc<RefCell<HashMap<Vec<bool>, Bounds<Pixels>>>>,
    /// The chip whose details were open last: they stay drawn while they collapse.
    last_expanded: Option<String>,
    pulses: Pulses,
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
        subs.push(cx.observe_window_bounds(window, move |this, window, cx| {
            this.record_bounds(window, cx);
        }));
        let cards_panel = cx.new(|cx| CardsPanel::new(area.clone(), cx));
        let ticker = cx.new(|cx| Ticker::new(area.clone(), cards_panel.clone(), cx));
        let mut this = Self {
            area,
            id,
            cards_panel,
            ticker,
            focus: cx.focus_handle(),
            drag: None,
            split_bounds: Rc::default(),
            last_expanded: None,
            pulses: Pulses::default(),
            _subs: subs,
        };
        this.record_bounds(window, cx);
        this
    }

    /// The Ticker strip of this window.
    pub fn ticker(&self) -> &Entity<Ticker> {
        &self.ticker
    }

    /// The cards popover of this window.
    pub fn cards_panel(&self) -> &Entity<CardsPanel> {
        &self.cards_panel
    }

    fn record_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.id == MAIN_WINDOW {
            return;
        }
        let b = window.bounds();
        let rect = WindowRect {
            x: b.origin.x.as_f32(),
            y: b.origin.y.as_f32(),
            w: b.size.width.as_f32(),
            h: b.size.height.as_f32(),
        };
        let id = self.id;
        self.area.update(cx, |a, _| a.record_bounds(id, rect));
    }

    fn with_area(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TerminalArea, WindowId, &mut Context<TerminalArea>),
    ) {
        let id = self.id;
        self.area.update(cx, |a, acx| f(a, id, acx));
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
        }
        Snap {
            focused_window: a.windows().focused() == self.id,
            others: a
                .windows()
                .ids()
                .into_iter()
                .filter(|w| *w != self.id)
                .map(|w| (w, TerminalArea::window_label(w)))
                .collect(),
            saved_names: a.saved_names().to_vec(),
            name: a.name_input().clone(),
            session_input: a.session_input().clone(),
            session_prompt: a.session_prompt_open(),
            use_worktree: a.use_worktree(),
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
            self.area.update(cx, |a, acx| a.divider_released(acx));
        }
    }

    // ---- rendering ----

    fn render_toolbar(&self, snap: &Snap, cx: &mut Context<Self>) -> AnyElement {
        let main = self.id == MAIN_WINDOW;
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
            .border_color(cx.theme().border)
            .child(
                Button::new("term-new-tab")
                    .small()
                    .ghost()
                    .label("New tab")
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.new_tab(w, acx))),
            )
            .child(
                Button::new("term-new-session")
                    .small()
                    .primary()
                    .label("New Session...")
                    .on_click(self.on::<ClickEvent>(|a, _, acx| a.toggle_session_prompt(acx))),
            )
            .child(
                Button::new("term-split-right")
                    .small()
                    .ghost()
                    .label("Split right")
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.split(w, Axis::Row, acx))),
            )
            .child(
                Button::new("term-split-down")
                    .small()
                    .ghost()
                    .label("Split down")
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.split(w, Axis::Column, acx))),
            )
            .child(
                Button::new("term-detach")
                    .small()
                    .ghost()
                    .label("Detach")
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.detach_active(w, acx))),
            );
        if snap.session_prompt {
            bar = bar
                .child(wipe_in(
                    "term-session-wipe",
                    div()
                        .w(px(220.0))
                        .flex_none()
                        .child(Input::new(&snap.session_input)),
                ))
                .child(
                    Checkbox::new("term-use-worktree")
                        .label("Use worktree")
                        .checked(snap.use_worktree)
                        .on_click(self.on::<bool>(|a, _, acx| {
                            let on = !a.use_worktree();
                            a.set_use_worktree(on, acx);
                        })),
                )
                .child(
                    Button::new("term-start-session")
                        .small()
                        .label("Start")
                        .on_click(
                            self.on::<ClickEvent>(|a, w, acx| a.submit_session_prompt(w, acx)),
                        ),
                );
        }
        // "Move to window": one button per other window ("Main" re-docks).
        for (target, label) in &snap.others {
            let target = *target;
            bar = bar.child(
                Button::new(SharedString::from(format!("term-move-{}", target.0)))
                    .small()
                    .ghost()
                    .label(format!("Move to {label}"))
                    .on_click(self.on::<ClickEvent>(move |a, w, acx| {
                        let active = a
                            .windows()
                            .layout(w)
                            .and_then(|l| l.pane(l.focus()).and_then(Pane::active_tab))
                            .map(|t| t.terminal);
                        if let Some(t) = active {
                            a.move_to_window(t, target, acx);
                        }
                    })),
            );
        }
        if main {
            let mut saved = div().flex().flex_wrap().items_center().gap_1();
            for name in snap.saved_names.iter().take(8) {
                let n = name.clone();
                saved = saved.child(
                    Button::new(SharedString::from(format!("layout-{name}")))
                        .small()
                        .ghost()
                        .label(name.clone())
                        .on_click(self.on::<ClickEvent>(move |a, _, acx| a.load_layout(&n, acx))),
                );
            }
            let name_input = snap.name.clone();
            bar = bar
                .child(div().flex_1().child(saved))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(112.0))
                        .max_w(px(150.0))
                        .child(Input::new(&snap.name)),
                )
                .child(
                    div()
                        .relative()
                        .child(
                            Button::new("term-save-layout")
                                .small()
                                .ghost()
                                .label("Save layout")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let name = name_input.read(cx).value().to_string();
                                    if this.area.update(cx, |a, acx| a.save_layout(&name, acx)) {
                                        this.pulses.fire("save-layout");
                                        cx.notify();
                                    }
                                })),
                        )
                        .children(pulse(
                            "save-layout-pulse",
                            self.pulses.count("save-layout"),
                            cx.theme().success,
                        )),
                );
        }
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
            .when(chip.shared, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("chip-warn-{}", chip.session)))
                        .text_color(theme.warning)
                        .child("\u{26A0}"),
                )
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
        if chip.shared {
            facts.push("shares its checkout with another Session".to_owned());
        }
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
            bar = bar.child(self.render_tab(terminal, label, active, &theme));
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
        div()
            .id(SharedString::from(format!("pane-{}", pane_id.0)))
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
            .child(bar)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn render_tab(
        &self,
        terminal: TerminalId,
        label: String,
        active: bool,
        theme: &gpui_component::Theme,
    ) -> AnyElement {
        let select = self.area.clone();
        let detach = self.area.clone();
        let close = self.area.clone();
        let hover = theme.border;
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
            .child(div().min_w_0().truncate().pr(space::SM).child(label))
            .child(
                hit_box()
                    .id(SharedString::from(format!("tab-detach-{}", terminal.0)))
                    .px(space::XS)
                    .rounded(radius::SM)
                    .text_size(text::CAPTION)
                    .cursor_pointer()
                    .hover(|d| d.bg(hover))
                    .child("detach")
                    .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                        detach.update(cx, |a, acx| {
                            a.detach(terminal, acx);
                        });
                        cx.stop_propagation();
                    }),
            )
            .child(
                // Closing ends the program: kept away from detach.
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
            .on_action(cx.listener(|this, _: &NewTab, _, cx| {
                this.with_area(cx, |a, w, acx| a.new_tab(w, acx));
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
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.drag_end(cx)),
            )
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
        col
    }
}
