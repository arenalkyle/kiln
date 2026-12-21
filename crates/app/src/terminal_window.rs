//! One OS window onto the terminal hub: renders that window's pane tree (split panes with
//! tabs) from [`TerminalArea`]'s [`kiln_core::windows::Windows`] model. The main window and
//! every detached window use this same view; only the toolbar differs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, SharedString,
    Subscription, Window, canvas, div, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme, Sizable};
use kiln_core::cards::Card;
use kiln_core::layout::{Axis, Direction, Layout, Node, Pane, PaneId, WindowRect};
use kiln_core::terminal::TerminalId;
use kiln_core::windows::{MAIN_WINDOW, WindowId};

use crate::terminal_area::{
    ClosePane, CloseTab, DetachTab, FocusDown, FocusLeft, FocusRight, FocusUp, NewTab, NextTab,
    PrevTab, RedockTab, SplitDown, SplitRight, TerminalArea,
};
use crate::terminal_view::TerminalView;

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
    focused_window: bool,
    others: Vec<(WindowId, String)>,
    saved_names: Vec<String>,
    name: Entity<InputState>,
    session_input: Entity<InputState>,
    session_prompt: bool,
    cards: Vec<Card>,
    cards_open: bool,
    notice: Option<String>,
}

pub struct TerminalWindow {
    area: Entity<TerminalArea>,
    id: WindowId,
    focus: FocusHandle,
    drag: Option<Drag>,
    split_bounds: Rc<RefCell<HashMap<Vec<bool>, Bounds<Pixels>>>>,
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
        let mut this = Self {
            area,
            id,
            focus: cx.focus_handle(),
            drag: None,
            split_bounds: Rc::default(),
            _subs: subs,
        };
        this.record_bounds(window, cx);
        this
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
        for t in layout.terminal_ids() {
            if let Some(tab) = layout.tab(t) {
                labels.insert(t, a.tab_label(tab));
            }
            if let Some(v) = a.view(t) {
                views.insert(t, v.clone());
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
            cards: a.cards().to_vec(),
            cards_open: a.cards_open(),
            notice: a.notice().map(str::to_string),
            layout,
            labels,
            views,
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
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.new_tab(w, acx))),
            )
            .child(
                Button::new("term-new-session")
                    .small()
                    .label("New Session...")
                    .on_click(self.on::<ClickEvent>(|a, _, acx| a.toggle_session_prompt(acx))),
            )
            .child(
                Button::new("term-split-right")
                    .small()
                    .label("Split right")
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.split(w, Axis::Row, acx))),
            )
            .child(
                Button::new("term-split-down")
                    .small()
                    .label("Split down")
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.split(w, Axis::Column, acx))),
            )
            .child(
                Button::new("term-detach")
                    .small()
                    .label("Detach")
                    .on_click(self.on::<ClickEvent>(|a, w, acx| a.detach_active(w, acx))),
            );
        if !snap.cards.is_empty() {
            bar = bar.child(
                Button::new("term-cards")
                    .small()
                    .label(format!(
                        "{} card{}",
                        snap.cards.len(),
                        if snap.cards.len() == 1 { "" } else { "s" }
                    ))
                    .on_click(self.on::<ClickEvent>(|a, _, acx| a.toggle_cards(acx))),
            );
        }
        if snap.session_prompt {
            bar = bar
                .child(div().w(px(220.0)).child(Input::new(&snap.session_input)))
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
            let mut saved = div().flex().items_center().gap_1();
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
                .child(div().flex_1().min_w_0().child(saved))
                .child(div().w(px(150.0)).child(Input::new(&snap.name)))
                .child(
                    Button::new("term-save-layout")
                        .small()
                        .label("Save layout")
                        .on_click(self.on::<ClickEvent>(move |a, _, acx| {
                            let name = name_input.read(acx).value().to_string();
                            a.save_layout(&name, acx);
                        })),
                );
        }
        bar.into_any_element()
    }

    /// The open cards with one button per option (the full card UI comes later).
    fn render_cards(&self, snap: &Snap, cx: &mut Context<Self>) -> AnyElement {
        let mut col = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_2()
            .p_2()
            .max_h(px(260.0))
            .overflow_hidden()
            .border_b_1()
            .border_color(cx.theme().border);
        for card in &snap.cards {
            let mut row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().text_sm().child(card.title.clone()));
            for option in &card.options {
                let (id, key) = (card.id.clone(), option.key.clone());
                row = row.child(
                    Button::new(SharedString::from(format!(
                        "card-{}-{}",
                        card.id, option.key
                    )))
                    .small()
                    .label(option.label.clone())
                    .on_click(self.on::<ClickEvent>(move |a, _, acx| {
                        a.resolve_card_option(&id, &key, acx);
                    })),
                );
            }
            col = col.child(row);
        }
        col.into_any_element()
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
            let label = snap.labels.get(&terminal).cloned().unwrap_or_default();
            bar = bar.child(self.render_tab(terminal, label, active, &theme));
        }
        let body = match pane.active_tab().and_then(|t| snap.views.get(&t.terminal)) {
            Some(view) => div().size_full().child(view.clone()),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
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
            .border_color(if focused { theme.primary } else { theme.border })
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
            .gap_2()
            .px_2()
            .h_full()
            .max_w(px(260.0))
            .text_sm()
            .cursor_pointer()
            .border_r_1()
            .border_color(theme.border)
            .when(active, |d| d.bg(theme.background))
            .when(!active, |d| d.text_color(theme.muted_foreground))
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                select.update(cx, |a, acx| a.activate(terminal, acx));
            })
            .child(div().truncate().child(label))
            .child(
                div()
                    .id(SharedString::from(format!("tab-detach-{}", terminal.0)))
                    .px_1()
                    .rounded_sm()
                    .text_xs()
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
                div()
                    .id(SharedString::from(format!("tab-close-{}", terminal.0)))
                    .px_1()
                    .rounded_sm()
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(toolbar)
            .children(
                (snap.cards_open && !snap.cards.is_empty()).then(|| self.render_cards(&snap, cx)),
            )
            .child(div().flex_1().min_h_0().child(tree));
        if let Some(n) = &snap.notice {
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
