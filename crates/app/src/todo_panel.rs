//! The Todo panel: the user's own list (`todo.md`, `docs/FORMATS.md`, "Todo list"), ordered by
//! priority. Adding, ticking, editing, reordering by drag or Alt+Up/Down and deleting with undo.
//! An edit shows at once and is written off the UI thread through the write queue; the file is
//! looked at on a timer so that other programs' edits appear.

use std::path::Path;
use std::time::{Duration, SystemTime};

use gpui::accesskit::{Role, Toggled};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, IntoElement, KeyBinding, MouseButton, Render, SharedString, Subscription, Window,
    actions, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{
    Escape as InputEscape, Input, InputEvent, InputState, MoveDown, MoveUp,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, Sizable};
use kiln_core::Workspace;
use kiln_core::settings::Side;
use kiln_core::ticket::{Priority, create_ticket_with};
use kiln_core::todo::{self, Band, Item, ItemRef, Op, Outcome, Removed, TodoDoc};
use kiln_core::windows::MAIN_WINDOW;

use crate::motion::{pulse, wipe_in_from_side};
use crate::terminal_area::TerminalArea;
use crate::tokens::{
    HIT_TARGET, priority_high, priority_low, priority_medium, radius, space, text,
};
use crate::ui::{Pulses, hit_box, paint_probe};
use crate::writes::{QUIT_LIMIT, Writes};

actions!(
    kiln_todo,
    [
        TodoUp,
        TodoDown,
        TodoMoveUp,
        TodoMoveDown,
        TodoToggle,
        TodoEdit,
        TodoDelete,
        TodoUndo,
        TodoClose
    ]
);

/// Key bindings that only apply while the list has the focus.
pub fn bind_keys(cx: &mut App) {
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    let list = Some("TodoList");
    cx.bind_keys([
        KeyBinding::new("up", TodoUp, list),
        KeyBinding::new("down", TodoDown, list),
        KeyBinding::new("alt-up", TodoMoveUp, list),
        KeyBinding::new("alt-down", TodoMoveDown, list),
        KeyBinding::new("space", TodoToggle, list),
        KeyBinding::new("enter", TodoEdit, list),
        KeyBinding::new("delete", TodoDelete, list),
        KeyBinding::new("backspace", TodoDelete, list),
        KeyBinding::new(undo, TodoUndo, list),
        KeyBinding::new("escape", TodoClose, list),
    ]);
}

const PREVIEW_MAX: f32 = 280.0;
/// How often the file is looked at while the panel shows, and while it is closed (for the count).
const OPEN_EVERY: Duration = Duration::from_secs(1);
const CLOSED_EVERY: Duration = Duration::from_secs(3);

/// The panel asks to be closed.
pub struct CloseTodo;

/// An item being dragged.
#[derive(Clone)]
struct DragTodo {
    key: ItemRef,
}

impl Render for DragTodo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(PREVIEW_MAX))
            .px(space::SM)
            .py(space::XS)
            .rounded(radius::MD)
            .border_1()
            .border_color(cx.theme().primary)
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .text_size(text::SMALL)
            .truncate()
            .child(self.key.text.clone())
    }
}

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The priority a quick-add line asks for with `!high`, `!medium`, `!normal` or `!low` (none
/// when it has no such word), and the text without it.
pub fn parse_quick_add(line: &str) -> (Option<Band>, String) {
    let mut band = None;
    let words: Vec<&str> = line
        .split_whitespace()
        .filter(|w| match w.strip_prefix('!').and_then(Band::from_name) {
            Some(b) => {
                band = Some(b);
                false
            }
            None => true,
        })
        .collect();
    (band, words.join(" "))
}

/// The colour of a band, on its heading and on its segment of the quick-add selector.
fn band_colour(band: Band, dark: bool) -> Hsla {
    match band {
        Band::High => priority_high(dark),
        Band::Medium => priority_medium(dark),
        Band::Low => priority_low(dark),
    }
}

/// Width of the border round the priority selector.
const BANDS_BORDER: f32 = 1.0;

/// Where the selector last drew each segment.
#[cfg(test)]
pub(crate) mod segments {
    use std::cell::RefCell;

    use gpui::{Bounds, Pixels};

    thread_local! {
        pub(crate) static BOUNDS: RefCell<[Option<Bounds<Pixels>>; 3]> = RefCell::default();
        /// The box of the quick-add line.
        pub(crate) static LINE: RefCell<Option<Bounds<Pixels>>> = RefCell::default();
    }
}

fn pulse_key(key: &ItemRef) -> String {
    format!("{}\u{1}{}\u{1}{}", key.text, key.done, key.nth)
}

pub struct TodoPanel {
    ws: Workspace,
    area: Entity<TerminalArea>,
    /// What shows: the file, with the edits still being written already made.
    doc: TodoDoc,
    stamp: Stamp,
    loaded: bool,
    visible: bool,
    /// The side of the window it is on, which it is revealed from.
    on_right: bool,
    add: Entity<InputState>,
    /// The priority a quick-add line gets when it names none; Medium again once the panel closes.
    add_band: Band,
    edit: Entity<InputState>,
    editing: Option<ItemRef>,
    selected: Option<ItemRef>,
    show_done: bool,
    /// What the last deletion took out, and how to say so.
    undo: Option<(String, Vec<Removed>)>,
    notice: Option<String>,
    pulses: Pulses,
    writes: Writes,
    next_write: u64,
    list_focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<CloseTodo> for TodoPanel {}

impl TodoPanel {
    /// Waits for the writes still queued, before this view is let go.
    pub(crate) fn drain_writes(&self) {
        self.writes.drain(QUIT_LIMIT);
    }

    /// At `cx.on_app_quit(|this: &mut Self, _|`: Quitting waits for the writes still queued.
    pub fn new(
        ws: Workspace,
        area: Entity<TerminalArea>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let add = cx.new(|cx| InputState::new(window, cx).placeholder("Add a todo..."));
        let edit = cx.new(|cx| InputState::new(window, cx));
        let subs = vec![
            cx.subscribe_in(&add, window, |this: &mut Self, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let line = this.add.read(cx).value().to_string();
                    if this.quick_add(&line, cx) {
                        this.add.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                }
            }),
            cx.subscribe_in(
                &edit,
                window,
                |this: &mut Self, _, ev, window, cx| match ev {
                    InputEvent::PressEnter { .. } => {
                        this.commit_edit(cx);
                        window.focus(&this.list_focus, cx);
                    }
                    InputEvent::Blur => this.commit_edit(cx),
                    _ => {}
                },
            ),
            cx.on_app_quit(|this: &mut Self, _| {
                this.writes.drain(QUIT_LIMIT);
                std::future::ready(())
            }),
        ];
        let mut this = Self {
            ws,
            area,
            doc: TodoDoc::default(),
            stamp: None,
            loaded: false,
            visible: false,
            on_right: true,
            add,
            add_band: Band::Medium,
            edit,
            editing: None,
            selected: None,
            show_done: false,
            undo: None,
            notice: None,
            pulses: Pulses::default(),
            writes: Writes::default(),
            next_write: 0,
            list_focus: cx.focus_handle(),
            _subs: subs,
        };
        this.reload(cx);
        this.watch(cx);
        this
    }

    fn watch(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok((visible, path, seen)) = this.update(cx, |this, _| {
                    (this.visible, todo::path(&this.ws), this.stamp)
                }) else {
                    break;
                };
                let every = if visible { OPEN_EVERY } else { CLOSED_EVERY };
                cx.background_executor().timer(every).await;
                let now = cx
                    .background_executor()
                    .spawn(async move { stamp(&path) })
                    .await;
                if now != seen && this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Reads the file again, off the UI thread.
    ///
    /// At `let at = stamp(&todo::path(&ws));`: Taken first, so that a write during the read is read
    /// again.
    ///
    /// At `if this.writes.busy()`: Our own writes in flight report what they wrote.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        cx.spawn(async move |this, cx| {
            let (read, at) = cx
                .background_executor()
                .spawn(async move {
                    let at = stamp(&todo::path(&ws));
                    (todo::load(&ws).map_err(|e| e.to_string()), at)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.writes.busy() {
                    return;
                }
                this.loaded = true;
                this.stamp = at;
                match read {
                    Ok(doc) if doc != this.doc => this.doc = doc,
                    Ok(_) => {}
                    Err(e) => this.notice = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes `op` on the list shown and queues it for the file.
    ///
    /// At `self.next_write += 1;`: Every write is its own: two equal steps are two moves.
    fn run(&mut self, op: Op, cx: &mut Context<Self>) -> Option<Outcome> {
        cx.notify();
        let outcome = match self.doc.apply(&op) {
            Ok(o) => o,
            Err(e) => {
                self.notice = Some(e.to_string());
                return None;
            }
        };
        self.notice = None;
        self.next_write += 1;
        let turn = self.writes.begin("todo", &self.next_write.to_string())?;
        let (id, ws) = (turn.id, self.ws.clone());
        cx.spawn(async move |this, cx| {
            let (written, at) = cx
                .background_executor()
                .spawn(turn.run(move || {
                    let written = todo::change(&ws, &op).map_err(|e| e.to_string());
                    (written, stamp(&todo::path(&ws)))
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.writes.finish(id);
                match written {
                    Ok((doc, outcome)) => {
                        if !this.writes.busy() {
                            this.doc = doc;
                            this.stamp = at;
                        }
                        if let Some(item) = &outcome.item {
                            this.pulses.fire(pulse_key(item));
                        }
                    }
                    Err(e) => {
                        this.notice = Some(format!("Not saved: {e}"));
                        this.reload(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Some(outcome)
    }

    /// Adds what a quick-add line says; false when it holds no text.
    pub fn quick_add(&mut self, line: &str, cx: &mut Context<Self>) -> bool {
        let (typed, text) = parse_quick_add(line);
        let band = typed.unwrap_or(self.add_band);
        !text.is_empty() && self.run(Op::Add { text, band }, cx).is_some()
    }

    pub fn set_done(&mut self, item: ItemRef, done: bool, cx: &mut Context<Self>) {
        let selected = self.selected.as_ref() == Some(&item);
        if let Some(o) = self.run(Op::SetDone { item, done }, cx)
            && selected
        {
            self.selected = o.item;
        }
    }

    /// Alt+Up and Alt+Down on the selected item.
    pub fn step(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(item) = self.selected.clone().filter(|k| !k.done) else {
            return;
        };
        if let Some(o) = self.run(Op::Step { item, up }, cx) {
            self.selected = o.item;
        }
    }

    /// A dragged item let go on `target`: it takes that item's place and priority.
    pub fn drop_on(&mut self, dragged: &ItemRef, target: &ItemRef, cx: &mut Context<Self>) {
        let open = self.doc.open();
        let number = |key: &ItemRef| open.iter().position(|i| i.key == *key).map(|i| i + 1);
        let (Some(from), Some(to)) = (number(dragged), number(target)) else {
            return;
        };
        if from != to
            && let Ok(op) = self.doc.move_to_number(from, to)
            && let Some(o) = self.run(op, cx)
        {
            self.selected = o.item;
        }
    }

    /// Let go on a priority's heading (top of it) or on the strip below it (its end).
    pub fn drop_in(&mut self, dragged: ItemRef, band: Band, top: bool, cx: &mut Context<Self>) {
        let before = top
            .then(|| self.doc.open().into_iter().find(|i| i.band == band))
            .flatten()
            .map(|i| i.key);
        let op = Op::Move {
            item: dragged,
            band,
            before,
        };
        if let Some(o) = self.run(op, cx) {
            self.selected = o.item;
        }
    }

    pub fn delete(&mut self, item: ItemRef, cx: &mut Context<Self>) {
        let label = format!("Deleted \u{201c}{}\u{201d}", item.text);
        let next = self.neighbour(&item);
        let selected = self.selected.as_ref() == Some(&item);
        if let Some(o) = self.run(Op::Remove { item }, cx) {
            self.undo = Some((label, o.removed));
            if selected {
                self.selected = next;
            }
        }
    }

    pub fn clear_done(&mut self, cx: &mut Context<Self>) {
        if let Some(o) = self.run(Op::ClearDone, cx)
            && !o.removed.is_empty()
        {
            let n = o.removed.len();
            self.undo = Some((format!("Cleared {n} done"), o.removed));
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some((_, removed)) = self.undo.take()
            && let Some(o) = self.run(Op::Restore { removed }, cx)
        {
            self.selected = o.item;
        }
    }

    fn start_edit(&mut self, item: ItemRef, window: &mut Window, cx: &mut Context<Self>) {
        let value = item.text.clone();
        self.selected = Some(item.clone());
        self.editing = Some(item);
        self.edit.update(cx, |i, cx| {
            i.set_value(value, window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    /// At `if text.is_empty() || text == item.text`: An emptied line keeps the old text.
    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.editing.take() else {
            return;
        };
        let text = todo::clean_text(&self.edit.read(cx).value());
        cx.notify();
        if text.is_empty() || text == item.text {
            return;
        }
        if let Some(o) = self.run(Op::SetText { item, text }, cx) {
            self.selected = o.item;
        }
    }

    fn make_ticket(&mut self, item: &Item, cx: &mut Context<Self>) {
        let priority = match item.band {
            Band::High => Some(Priority::High),
            Band::Medium => None,
            Band::Low => Some(Priority::Low),
        };
        let (ws, title, key) = (self.ws.clone(), item.text().to_owned(), item.key.clone());
        self.next_write += 1;
        let Some(turn) = self.writes.begin("ticket", &self.next_write.to_string()) else {
            return;
        };
        let id = turn.id;
        cx.spawn(async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(turn.run(move || {
                    create_ticket_with(&ws, title, None, |t| t.priority = priority)
                        .map(|t| t.id.to_string())
                        .map_err(|e| e.to_string())
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.writes.finish(id);
                match made {
                    Ok(ticket) => {
                        this.notice = Some(format!("Created {ticket}; the todo stays."));
                        this.pulses.fire(pulse_key(&key));
                    }
                    Err(e) => this.notice = Some(format!("No Ticket made: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Types the item into the focused Claude terminal without submitting it.
    fn send_to_claude(&mut self, item: &ItemRef, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self
            .area
            .update(cx, |a, _| a.type_into_claude(MAIN_WINDOW, &item.text));
        match typed {
            Ok(terminal) => {
                self.notice = None;
                self.pulses.fire(pulse_key(item));
                if let Some(view) = self.area.read(cx).view(terminal).cloned() {
                    window.focus(&view.focus_handle(cx), cx);
                }
            }
            Err(why) => self.notice = Some(format!("Not typed: {why}.")),
        }
        cx.notify();
    }

    /// The items with a row on screen, top to bottom.
    fn rows(&self) -> Vec<ItemRef> {
        let mut rows: Vec<ItemRef> = self.doc.open().into_iter().map(|i| i.key).collect();
        if self.show_done {
            rows.extend(self.doc.done().into_iter().map(|i| i.key));
        }
        rows
    }

    fn neighbour(&self, item: &ItemRef) -> Option<ItemRef> {
        let rows = self.rows();
        let at = rows.iter().position(|k| k == item)?;
        rows.get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|i| rows.get(i)))
            .cloned()
    }

    fn select_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.rows();
        let at = self
            .selected
            .as_ref()
            .and_then(|s| rows.iter().position(|k| k == s));
        let next = match at {
            Some(i) => i
                .saturating_add_signed(delta)
                .min(rows.len().saturating_sub(1)),
            None => 0,
        };
        self.selected = rows.get(next).cloned();
        cx.notify();
    }

    fn selected_item(&self) -> Option<Item> {
        let key = self.selected.as_ref()?;
        self.doc.items().into_iter().find(|i| i.key == *key)
    }

    pub fn open_count(&self) -> usize {
        self.doc.open().len()
    }

    /// The list shown.
    #[cfg(test)]
    pub fn doc(&self) -> &TodoDoc {
        &self.doc
    }

    /// Whether the file was read and nothing waits to be written.
    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.loaded && !self.writes.busy()
    }

    pub fn set_side(&mut self, side: Side, cx: &mut Context<Self>) {
        self.on_right = side == Side::Right;
        cx.notify();
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.reload(cx);
        } else {
            self.commit_edit(cx);
            self.add_band = Band::Medium;
        }
    }

    #[cfg(test)]
    pub fn add_band(&self) -> Band {
        self.add_band
    }

    fn choose_band(&mut self, band: Band, cx: &mut Context<Self>) {
        if self.add_band != band {
            self.add_band = band;
            cx.notify();
        }
    }

    /// Up and Down in the quick-add line: one band higher or lower, stopping at the ends.
    fn step_add_band(&mut self, up: bool, cx: &mut Context<Self>) {
        let at = Band::ALL.iter().position(|b| *b == self.add_band);
        let at = at.unwrap_or_default();
        let to = if up {
            at.saturating_sub(1)
        } else {
            (at + 1).min(Band::ALL.len() - 1)
        };
        self.choose_band(Band::ALL[to], cx);
    }

    /// Puts the cursor in the quick-add line.
    pub fn focus_add(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.add.update(cx, |i, cx| i.focus(window, cx));
    }

    fn icon_button(
        id: impl Into<gpui::ElementId>,
        icon: &'static str,
        tip: &'static str,
    ) -> Button {
        Button::new(id)
            .ghost()
            .xsmall()
            .h(HIT_TARGET)
            .w(HIT_TARGET)
            .icon(Icon::empty().path(icon))
            .tooltip(tip)
    }

    /// At `let target = key.clone();`: Where the dragged item lands: this row's place.
    fn render_row(&self, ix: usize, item: Item, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (accent, muted, hover) = (theme.primary, theme.muted_foreground, theme.list_hover);
        let success = theme.success.opacity(0.25);
        let done = item.done();
        let selected = self.selected.as_ref() == Some(&item.key);
        let editing = self.editing.as_ref() == Some(&item.key);
        let group = SharedString::from(format!("todo-{ix}"));
        let tickets = self.area.read(cx).tickets_enabled();
        let key = item.key.clone();

        let body: AnyElement = if editing {
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&self.edit).small())
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .py(space::XS)
                .text_size(text::SMALL)
                .when(done, |d| d.text_color(muted).line_through())
                .child(item.key.text.clone())
                .into_any_element()
        };
        let check_key = key.clone();
        let click_key = key.clone();
        let mut row = div()
            .id(("todo-row", ix))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(space::XS)
            .min_h(HIT_TARGET)
            .px(space::SM)
            .rounded(radius::MD)
            .hover(move |s| s.bg(hover))
            .when(selected, |d| d.bg(theme.list_active))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if this.editing.as_ref() == Some(&click_key) {
                    return;
                }
                this.selected = Some(click_key.clone());
                if ev.click_count() >= 2 {
                    this.start_edit(click_key.clone(), window, cx);
                } else {
                    window.focus(&this.list_focus, cx);
                    cx.notify();
                }
            }))
            .child(
                hit_box().child(Checkbox::new(("todo-check", ix)).checked(done).on_click(
                    cx.listener(move |this, checked: &bool, _, cx| {
                        cx.stop_propagation();
                        this.set_done(check_key.clone(), *checked, cx);
                    }),
                )),
            )
            .child(body);

        if !editing {
            let mut actions = div()
                .flex()
                .flex_none()
                .items_center()
                .when(!selected, |d| d.invisible())
                .group_hover(group, |s| s.visible());
            if !done {
                let send = key.clone();
                actions = actions.child(
                    Self::icon_button(("todo-send", ix), "icons/send.svg", "Send to Claude")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.send_to_claude(&send, window, cx);
                        })),
                );
                if tickets {
                    let item = item.clone();
                    actions = actions.child(
                        Self::icon_button(("todo-ticket", ix), "icons/ticket.svg", "Make Ticket")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.make_ticket(&item, cx);
                            })),
                    );
                }
            }
            let gone = key.clone();
            row = row.child(actions.child(div().pl(space::SM).child(
                Self::icon_button(("todo-delete", ix), "icons/trash.svg", "Delete").on_click(
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.delete(gone.clone(), cx);
                    }),
                ),
            )));
        }
        if !done {
            let target = key.clone();
            let drag = DragTodo { key: key.clone() };
            row = row
                .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                .drag_over::<DragTodo>(move |style, _, _, _| style.bg(accent.opacity(0.2)))
                .on_drop(cx.listener(move |this, d: &DragTodo, _, cx| {
                    this.drop_on(&d.key, &target, cx);
                }));
        }
        row.children(pulse(
            "todo-pulse",
            self.pulses.count(&pulse_key(&key)),
            success,
        ))
        .into_any_element()
    }

    /// The priority of the next item: one control of three segments, H, M and L.
    ///
    /// At `.on_mouse_down(MouseButton::Left, |_, window, _| …`: A click leaves the cursor in the
    /// line.
    fn render_bands(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (dark, muted, hover) = (theme.is_dark(), theme.muted_foreground, theme.list_hover);
        let (sidebar, border) = (theme.sidebar, theme.border);
        let mut control = div()
            .id("todo-priority")
            .flex()
            .flex_none()
            .rounded(radius::MD)
            .border(px(BANDS_BORDER))
            .border_color(border)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        for band in Band::ALL {
            let name: SharedString = format!("{} priority", band.title()).into();
            let tip = name.clone();
            let chosen = band == self.add_band;
            let segment = hit_box()
                .id(("todo-priority", band as usize))
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_toggled(if chosen {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .rounded(radius::SM)
                .text_size(text::SMALL)
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .map(|s| {
                    if chosen {
                        s.bg(band_colour(band, dark)).text_color(sidebar)
                    } else {
                        s.text_color(muted).hover(move |s| s.bg(hover))
                    }
                })
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_band(band, cx)))
                .child(band.title()[..1].to_owned());
            #[cfg(test)]
            let segment = segment.relative().child(
                gpui::canvas(
                    move |bounds, _, _| {
                        segments::BOUNDS.with_borrow_mut(|b| b[band as usize] = Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
            control = control.child(segment);
        }
        control.into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, accent) = (theme.muted_foreground, theme.primary);
        let dark = theme.is_dark();
        let open = self.doc.open();
        let done = self.doc.done();
        let mut list = div().flex().flex_col().px(space::XS).pb(space::MD);
        let mut ix = 0;
        for band in Band::ALL {
            list = list.child(
                div()
                    .id(("todo-band", band as usize))
                    .flex()
                    .items_center()
                    .h(HIT_TARGET)
                    .px(space::SM)
                    .rounded(radius::MD)
                    .text_size(text::CAPTION)
                    .font_weight(FontWeight::BOLD)
                    .text_color(band_colour(band, dark))
                    .drag_over::<DragTodo>(move |s, _, _, _| s.bg(accent.opacity(0.2)))
                    .on_drop(cx.listener(move |this, d: &DragTodo, _, cx| {
                        this.drop_in(d.key.clone(), band, true, cx);
                    }))
                    .child(band.title().to_uppercase()),
            );
            for item in open.iter().filter(|i| i.band == band) {
                list = list.child(self.render_row(ix, item.clone(), cx));
                ix += 1;
            }
            list = list.child(
                div()
                    .id(("todo-end", band as usize))
                    .h(space::SM)
                    .mx(space::SM)
                    .rounded(radius::SM)
                    .drag_over::<DragTodo>(move |s, _, _, _| s.bg(accent))
                    .on_drop(cx.listener(move |this, d: &DragTodo, _, cx| {
                        this.drop_in(d.key.clone(), band, false, cx);
                    })),
            );
        }
        if !done.is_empty() {
            let mark = if self.show_done {
                "icons/chevron-down.svg"
            } else {
                "icons/chevron-right.svg"
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt(space::SM)
                    .child(
                        div()
                            .id("todo-done")
                            .flex()
                            .flex_1()
                            .items_center()
                            .gap(space::XS)
                            .h(HIT_TARGET)
                            .px(space::SM)
                            .text_size(text::CAPTION)
                            .font_weight(FontWeight::BOLD)
                            .text_color(muted)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_done = !this.show_done;
                                cx.notify();
                            }))
                            .child(Icon::empty().path(mark).size(px(12.0)))
                            .child(format!("DONE ({})", done.len())),
                    )
                    .when(self.show_done, |d| {
                        d.child(
                            Button::new("todo-clear-done")
                                .ghost()
                                .xsmall()
                                .h(HIT_TARGET)
                                .label("Clear done")
                                .on_click(cx.listener(|this, _, _, cx| this.clear_done(cx))),
                        )
                    }),
            );
            if self.show_done {
                for item in done {
                    list = list.child(self.render_row(ix, item, cx));
                    ix += 1;
                }
            }
        }
        list.into_any_element()
    }
}

impl Focusable for TodoPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

impl Render for TodoPanel {
    /// At `.on_action(cx.listener(|this, _: &MoveUp, _, cx| …`: A one-line input leaves Up and Down
    /// to whatever is around it.
    ///
    /// At `let input = gpui::Styled::h`: As tall as the selector: its segments and its border.
    /// `Input::h` is for multi-line inputs only, so the style is set.
    ///
    /// At `.key_context(if self.editing.is_some()`: Not while editing: the list's keys would take
    /// Enter, Space and Backspace from the input inside it.
    ///
    /// At `.on_action(cx.listener(|this, _: &InputEscape, …`: Escape in the quick-add line goes to
    /// the list; in an edit it drops the edit.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self.render_list(cx);
        let bands = self.render_bands(cx);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (sidebar, foreground, border) = (theme.sidebar, theme.foreground, theme.border);
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(space::MD)
            .pt(space::SM)
            .child(
                div()
                    .text_size(text::BODY)
                    .font_weight(FontWeight::BOLD)
                    .child("Todo"),
            )
            .child(
                Self::icon_button("todo-close", "icons/window-close.svg", "Close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseTodo))),
            );
        let body = div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .px(space::SM)
                    .py(space::XS)
                    .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.step_add_band(true, cx)))
                    .on_action(
                        cx.listener(|this, _: &MoveDown, _, cx| this.step_add_band(false, cx)),
                    )
                    .child({
                        let input = gpui::Styled::h(
                            Input::new(&self.add).small(),
                            HIT_TARGET + px(2.0 * BANDS_BORDER),
                        );
                        let line = div().flex_1().min_w_0().child(input);
                        #[cfg(test)]
                        let line = line.relative().child(
                            gpui::canvas(
                                |bounds, _, _| {
                                    segments::LINE.with_borrow_mut(|b| *b = Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        );
                        line
                    })
                    .child(bands),
            )
            .child(
                div()
                    .id("todo-list")
                    .key_context(if self.editing.is_some() {
                        "TodoEditing"
                    } else {
                        "TodoList"
                    })
                    .track_focus(&self.list_focus)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_action(cx.listener(|this, _: &TodoUp, _, cx| this.select_by(-1, cx)))
                    .on_action(cx.listener(|this, _: &TodoDown, _, cx| this.select_by(1, cx)))
                    .on_action(cx.listener(|this, _: &TodoMoveUp, _, cx| this.step(true, cx)))
                    .on_action(cx.listener(|this, _: &TodoMoveDown, _, cx| this.step(false, cx)))
                    .on_action(cx.listener(|this, _: &TodoUndo, _, cx| this.undo(cx)))
                    .on_action(cx.listener(|this, _: &TodoToggle, _, cx| {
                        if let Some(item) = this.selected_item() {
                            this.set_done(item.key.clone(), !item.done(), cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &TodoEdit, window, cx| {
                        if let Some(item) = this.selected_item() {
                            this.start_edit(item.key, window, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &TodoDelete, _, cx| {
                        if let Some(item) = this.selected_item() {
                            this.delete(item.key, cx);
                        }
                    }))
                    .child(list),
            )
            .children(self.notice.clone().map(|n| {
                div()
                    .px(space::MD)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child(n)
            }))
            .children(self.undo.as_ref().map(|(label, _)| {
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .px(space::MD)
                    .py(space::XS)
                    .border_t_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(text::SMALL)
                            .child(label.clone()),
                    )
                    .child(
                        Button::new("todo-undo")
                            .xsmall()
                            .h(HIT_TARGET)
                            .label("Undo")
                            .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                    )
            }));
        div()
            .id("todo-panel")
            .key_context("TodoPanel")
            .size_full()
            .bg(sidebar)
            .text_color(foreground)
            .on_action(cx.listener(|this, _: &InputEscape, window, cx| {
                this.editing = None;
                window.focus(&this.list_focus, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|_, _: &TodoClose, _, cx| cx.emit(CloseTodo)))
            .child(wipe_in_from_side("todo-reveal", self.on_right, body))
            .child(paint_probe("todo"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quick_add_line_names_its_priority() {
        assert_eq!(
            parse_quick_add(" fix  it !HIGH "),
            (Some(Band::High), "fix it".into())
        );
        assert_eq!(
            parse_quick_add("!low later"),
            (Some(Band::Low), "later".into())
        );
        assert_eq!(parse_quick_add("wow! !soon"), (None, "wow! !soon".into()));
        assert_eq!(parse_quick_add("!high"), (Some(Band::High), String::new()));
    }
}
